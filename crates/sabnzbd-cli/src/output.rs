//! Output formatting helpers for the `sabnzbd` CLI.

mod table;

pub(crate) use table::{CsvColumn, CsvSpec, Listing, TableColumn, TableSpec};
#[cfg(test)]
pub(crate) use table::{assert_model_coverage, assert_table_spec_layout};

use std::fmt::{self, Display};
use std::io::{self, BufWriter, ErrorKind, Write};

use comfy_table::{ColumnConstraint, ContentArrangement, Table, Width};
use serde::Serialize;
use serde_json::Value;

use crate::{diagnostic::CliError, io::Io};

pub(crate) const ACCEPTANCE: &str = "SABnzbd reports only whether it accepted the request.";
pub(crate) const CSV_UNSUPPORTED: &str =
    "this command has no rows for --output csv\nhint: use --output json";

/// Pretty-printed JSON serialized directly from a [`Serialize`] type so struct
/// field declaration order is preserved without enabling `serde_json/preserve_order`.
#[derive(Debug)]
pub(crate) struct JsonPayload(String);

impl JsonPayload {
    pub(crate) fn from_serialize(value: &impl Serialize) -> Result<Self, CliError> {
        Ok(Self(serde_json::to_string_pretty(value)?))
    }

    fn as_str(&self) -> &str {
        &self.0
    }
}

/// Semantic stdout payload rendered uniformly by [`render`].
pub(crate) enum Reply {
    /// An acceptance-only write whose JSON payload is `{}` and table output is one sentence.
    Accepted(String),
    /// Plain text, usually one sentence, paired with a structured JSON payload.
    Sentence { sentence: String, json: JsonPayload },
    /// A single labelled scalar value paired with a structured JSON payload.
    Scalar {
        name: &'static str,
        value: String,
        json: JsonPayload,
    },
    /// A two-column key/value table paired with a structured JSON payload.
    KeyValue {
        headers: [&'static str; 2],
        rows: Vec<[String; 2]>,
        json: JsonPayload,
    },
    /// A tabular listing, already built for the output format. Any format is supported.
    Listing(Listing),
    /// A raw regenerated secret line in table mode and a single-key JSON object in JSON mode.
    RawSecret { field: &'static str, value: String },
}

impl fmt::Debug for Reply {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Accepted(sentence) => formatter.debug_tuple("Accepted").field(sentence).finish(),
            Self::Sentence { sentence, json } => formatter
                .debug_struct("Sentence")
                .field("sentence", sentence)
                .field("json", json)
                .finish(),
            Self::Scalar { name, value, json } => formatter
                .debug_struct("Scalar")
                .field("name", name)
                .field("value", value)
                .field("json", json)
                .finish(),
            Self::KeyValue {
                headers,
                rows,
                json,
            } => formatter
                .debug_struct("KeyValue")
                .field("headers", headers)
                .field("rows", rows)
                .field("json", json)
                .finish(),
            Self::Listing(listing) => formatter.debug_tuple("Listing").field(listing).finish(),
            Self::RawSecret { field, .. } => formatter
                .debug_struct("RawSecret")
                .field("field", field)
                .field("value", &"********")
                .finish(),
        }
    }
}

impl Reply {
    /// Creates an [`Reply::Accepted`] payload.
    pub(crate) fn accepted(sentence: impl Into<String>) -> Self {
        Self::Accepted(sentence.into())
    }

    /// Creates a [`Reply::Sentence`] payload from a `Serialize` model and table sentence.
    pub(crate) fn sentence(
        model: &impl Serialize,
        sentence: impl Into<String>,
    ) -> Result<Self, CliError> {
        Ok(Self::Sentence {
            sentence: sentence.into(),
            json: JsonPayload::from_serialize(model)?,
        })
    }

    /// Creates a [`Reply::Sentence`] payload from a log, whose lines can end with CRLF.
    pub(crate) fn log(model: &impl Serialize, log: &str) -> Result<Self, CliError> {
        let text = log.replace("\r\n", "\n");
        // Printing adds the final newline back.
        Self::sentence(model, text.strip_suffix('\n').unwrap_or(&text))
    }

    /// Creates a [`Reply::Scalar`] payload with `Setting`/`Value` table headers.
    pub(crate) fn scalar(
        name: &'static str,
        value: &impl Display,
        model: &impl Serialize,
    ) -> Result<Self, CliError> {
        Ok(Self::Scalar {
            name,
            value: value.to_string(),
            json: JsonPayload::from_serialize(model)?,
        })
    }

    /// Creates a [`Reply::KeyValue`] payload with default `["Setting", "Value"]` headers.
    pub(crate) fn key_value(
        model: &impl Serialize,
        rows: Vec<[String; 2]>,
    ) -> Result<Self, CliError> {
        Self::key_value_with_headers(model, ["Setting", "Value"], rows)
    }

    /// Creates a [`Reply::KeyValue`] payload with explicit two-column table headers.
    pub(crate) fn key_value_with_headers(
        model: &impl Serialize,
        headers: [&'static str; 2],
        rows: Vec<[String; 2]>,
    ) -> Result<Self, CliError> {
        Ok(Self::KeyValue {
            headers,
            rows,
            json: JsonPayload::from_serialize(model)?,
        })
    }

    /// Creates a [`Reply::Listing`] payload.
    pub(crate) const fn listing(listing: Listing) -> Self {
        Self::Listing(listing)
    }

    /// Creates a [`Reply::RawSecret`] payload.
    pub(crate) fn raw_secret(field: &'static str, value: impl Into<String>) -> Self {
        Self::RawSecret {
            field,
            value: value.into(),
        }
    }

    /// Reports whether this reply supports `--output csv`.
    #[cfg(any(test, debug_assertions))]
    pub(crate) const fn supports_csv(&self) -> bool {
        matches!(self, Self::Listing(_))
    }
}

/// Renders a semantic [`Reply`] to `io`'s stdout in the requested [`OutputFormat`].
pub(crate) fn render(reply: Reply, format: OutputFormat, io: &mut Io) -> Result<(), CliError> {
    match format {
        OutputFormat::Json => render_json(reply, io),
        OutputFormat::Csv => render_csv(reply, io),
        OutputFormat::Table => render_table(reply, io),
    }
}

fn render_json(reply: Reply, io: &mut Io) -> Result<(), CliError> {
    match reply {
        Reply::Accepted(_) => write_line(io, "{}")?,
        Reply::Sentence { json, .. }
        | Reply::Scalar { json, .. }
        | Reply::KeyValue { json, .. } => write_line(io, json.as_str())?,
        Reply::Listing(listing) => render_listing(listing, io)?,
        Reply::RawSecret { field, value } => {
            let json =
                serde_json::to_string_pretty(&std::collections::BTreeMap::from([(field, value)]))?;
            write_line(io, &json)?;
        }
    }
    Ok(())
}

fn render_csv(reply: Reply, io: &mut Io) -> Result<(), CliError> {
    match reply {
        Reply::Listing(listing) => Ok(render_listing(listing, io)?),
        Reply::Accepted(_)
        | Reply::Sentence { .. }
        | Reply::Scalar { .. }
        | Reply::KeyValue { .. }
        | Reply::RawSecret { .. } => Err(CliError::usage(CSV_UNSUPPORTED)),
    }
}

fn render_table(reply: Reply, io: &mut Io) -> Result<(), CliError> {
    match reply {
        Reply::Accepted(sentence) | Reply::Sentence { sentence, .. } => {
            write_line(io, &escape_table_text(&sentence))?;
        }
        Reply::Scalar { name, value, .. } => {
            print_table(io, &["Setting", "Value"], &[vec![name.into(), value]], None)?;
        }
        Reply::KeyValue { headers, rows, .. } => {
            let table_rows: Vec<Vec<String>> = rows
                .into_iter()
                .map(|[key, value]| vec![key, value])
                .collect();
            print_table(io, &headers, &table_rows, None)?;
        }
        Reply::Listing(listing) => render_listing(listing, io)?,
        Reply::RawSecret { value, .. } => {
            write_line(io, &escape_table_text(&value))?;
        }
    }
    Ok(())
}

/// Prints a [`Listing`] in the format it was built for.
fn render_listing(listing: Listing, io: &mut Io) -> io::Result<()> {
    match listing {
        Listing::Json(json) => write_line(io, json.as_str()),
        Listing::Table {
            banner,
            headers,
            shortened,
            rows,
        } => {
            if let Some(banner) = banner {
                write_line(io, &escape_table_text(&banner))?;
            }
            print_table(io, &headers, &rows, shortened)
        }
        Listing::Csv { headers, rows } => print_csv(io, &headers, &rows),
    }
}

/// Output format for CLI commands.
#[derive(Debug, Clone, Copy, clap::ValueEnum)]
pub(crate) enum OutputFormat {
    /// Human-readable table (default).
    Table,
    /// JSON (pretty-printed).
    Json,
    /// CSV with a header row.
    /// CSV cells are written as data, but because a spreadsheet may evaluate cells
    /// starting with `=`, `+`, `-` or `@` as formulas, open the file as text or import
    /// it with text columns.
    Csv,
}

pub(crate) fn stdout_result(result: io::Result<()>) -> io::Result<()> {
    match result {
        Err(error) if error.kind() == ErrorKind::BrokenPipe => Ok(()),
        result => result,
    }
}

fn write_line(io: &mut Io, line: &str) -> io::Result<()> {
    let stdout = io.stdout();
    stdout_result(writeln!(stdout, "{line}").and_then(|()| stdout.flush()))
}

/// Renders terminal controls visibly while preserving multiline table text and tabs.
fn escape_table_text(text: &str) -> String {
    let mut escaped = String::with_capacity(text.len());
    for character in text.chars() {
        if character.is_control() && !matches!(character, '\n' | '\t') {
            escaped.extend(character.escape_unicode());
        } else {
            escaped.push(character);
        }
    }
    escaped
}

/// Renders `rows` as a [`comfy_table`] table with `headers` and writes it to stdout. Cells of the
/// `shortened` column are cut when the table is wider than the terminal.
fn print_table(
    io: &mut Io,
    headers: &[&str],
    rows: &[Vec<String>],
    shortened: Option<usize>,
) -> io::Result<()> {
    let mut table = Table::new();
    table.force_no_tty();
    table.set_content_arrangement(ContentArrangement::Disabled);
    table.set_header(headers.iter().map(|header| escape_table_text(header)));
    for row in rows {
        table.add_row(row.iter().map(|cell| escape_table_text(cell)));
    }
    if let (Some(column), Some(width)) = (shortened, io.stdout_width()) {
        shorten_column(&mut table, column, width);
    }
    write_line(io, &table.to_string())
}

/// Cuts the cells of one column with `…` until `table` is at most `terminal_width` wide, but leaves
/// the column at least `MIN_WIDTH` wide.
fn shorten_column(table: &mut Table, index: usize, terminal_width: u16) {
    const MIN_WIDTH: u16 = 20;

    let content_widths = table.column_max_content_widths();
    // Every column has a border on its left, and the last one also on its right.
    let table_width =
        table
            .column_iter()
            .zip(&content_widths)
            .fold(1_u16, |total, (column, content)| {
                total
                    .saturating_add(*content)
                    .saturating_add(column.padding_width())
                    .saturating_add(1)
            });
    let excess = table_width.saturating_sub(terminal_width);
    let (Some(&content), Some(column)) = (content_widths.get(index), table.column_mut(index))
    else {
        return;
    };
    if excess == 0 || content <= MIN_WIDTH {
        return;
    }
    let fitted = content.saturating_sub(excess).max(MIN_WIDTH);
    column.set_constraint(ColumnConstraint::Absolute(Width::Fixed(
        fitted.saturating_add(column.padding_width()),
    )));
    // Fill the column instead of breaking the text at its last space.
    column.set_delimiter('\n');
    for row in table.row_iter_mut() {
        row.max_height(1);
    }
}

/// Escapes a single CSV field, quoting it when necessary.
fn escape_csv_field(field: &str) -> String {
    if field.contains([',', '"', '\n', '\r']) {
        format!("\"{}\"", field.replace('"', "\"\""))
    } else {
        field.to_string()
    }
}

/// Renders `rows` as CSV with a `headers` row and writes it to stdout.
fn print_csv(io: &mut Io, headers: &[&str], rows: &[Vec<String>]) -> io::Result<()> {
    let mut stdout = BufWriter::new(io.stdout());
    let result = write_csv(&mut stdout, headers, rows);
    // Discard any buffered bytes after a write failure instead of retrying on drop.
    drop(stdout.into_parts());
    stdout_result(result)
}

fn write_csv(out: &mut impl Write, headers: &[&str], rows: &[Vec<String>]) -> io::Result<()> {
    let escaped_headers: Vec<String> = headers
        .iter()
        .map(|header| escape_csv_field(header))
        .collect();
    writeln!(out, "{}", escaped_headers.join(","))?;
    for row in rows {
        let escaped: Vec<String> = row.iter().map(|field| escape_csv_field(field)).collect();
        writeln!(out, "{}", escaped.join(","))?;
    }
    out.flush()
}

pub(crate) fn scalar_text(value: &Value) -> Result<String, CliError> {
    match value {
        Value::Null => Ok(String::new()),
        Value::String(text) => Ok(text.clone()),
        Value::Number(_) | Value::Bool(_) => Ok(value.to_string()),
        Value::Object(_) | Value::Array(_) => {
            Err(anyhow::anyhow!("expected a scalar model field").into())
        }
    }
}

/// Formats a scalar JSON value or a comma-joined list of scalars.
pub(crate) fn scalar_or_list_text(value: &Value) -> Result<String, CliError> {
    if let Value::Array(items) = value {
        let text = items
            .iter()
            .map(scalar_text)
            .collect::<Result<Vec<_>, CliError>>()?;
        return Ok(text.join(","));
    }
    scalar_text(value)
}

/// Formats any JSON value as display text, falling back to compact JSON for containers.
pub(crate) fn value_text_compact(value: &Value) -> String {
    match value {
        Value::Null => String::new(),
        Value::String(text) => text.clone(),
        Value::Bool(_) | Value::Number(_) | Value::Array(_) | Value::Object(_) => value.to_string(),
    }
}

/// Formats any JSON value as display text, falling back to pretty JSON for containers.
pub(crate) fn value_text_pretty(value: &Value) -> Result<String, CliError> {
    match value {
        Value::Null => Ok(String::new()),
        Value::String(text) => Ok(text.clone()),
        Value::Bool(_) | Value::Number(_) => Ok(value.to_string()),
        Value::Array(_) | Value::Object(_) => Ok(serde_json::to_string_pretty(value)?),
    }
}

/// Show the public spelling of a model value (including unrecognized enum values).
pub(crate) fn model_text(value: &impl Serialize) -> Result<String, CliError> {
    scalar_text(&serde_json::to_value(value)?)
}

pub(crate) fn display_category(name: &str) -> &str {
    if name == "*" { "Default" } else { name }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::diagnostic::Status;

    #[derive(Serialize)]
    struct OrderedPayload {
        zebra: &'static str,
        alpha: u32,
        middle: bool,
    }

    #[derive(Serialize)]
    struct CsvRow {
        formula: &'static str,
        quoted: &'static str,
        header_ctrl: &'static str,
    }

    const CTRL_LISTING_SPEC: TableSpec<CsvRow> = TableSpec {
        table: &[
            TableColumn::new("formula", "Head\x1b[31m", |row, ()| {
                Ok(row.formula.to_owned())
            }),
            TableColumn::new("quoted", "Quoted", |row, ()| Ok(row.quoted.to_owned())),
        ],
        csv: CsvSpec::model_fields(&["formula", "quoted", "header_ctrl"]),
    };

    fn render_to_string(reply: Reply, format: OutputFormat) -> String {
        let mut io = Io::in_memory();
        render(reply, format, &mut io).unwrap();
        io.stdout_text()
    }

    #[test]
    fn render_escapes_control_bytes_in_line_scalar_and_secret_replies() {
        let payload = OrderedPayload {
            zebra: "z",
            alpha: 1,
            middle: true,
        };

        assert_eq!(
            render_to_string(Reply::accepted("ok\x1b[31m\x07"), OutputFormat::Table),
            "ok\\u{1b}[31m\\u{7}\n"
        );
        assert_eq!(
            render_to_string(
                Reply::sentence(&payload, "line\r\x1b[2J").unwrap(),
                OutputFormat::Table,
            ),
            "line\\u{d}\\u{1b}[2J\n"
        );
        let scalar = render_to_string(
            Reply::scalar("k\x07", &"v\x1b[1m", &payload).unwrap(),
            OutputFormat::Table,
        );
        assert!(scalar.contains("k\\u{7}") && scalar.contains("v\\u{1b}[1m"));
        assert!(!scalar.contains('\x1b') && !scalar.contains('\x07'));

        assert_eq!(
            render_to_string(
                Reply::raw_secret("api_key", "abc\x1b[31m123"),
                OutputFormat::Table,
            ),
            "abc\\u{1b}[31m123\n"
        );
    }

    #[test]
    fn render_escapes_control_bytes_in_key_value_and_listing_replies() {
        let payload = OrderedPayload {
            zebra: "z",
            alpha: 1,
            middle: true,
        };

        let kv = render_to_string(
            Reply::key_value_with_headers(
                &payload,
                ["h\x07", "v\x1b"],
                vec![["row\rkey".into(), "row\x1bval".into()]],
            )
            .unwrap(),
            OutputFormat::Table,
        );
        assert!(kv.contains("h\\u{7}") && kv.contains("v\\u{1b}"));
        assert!(kv.contains("row\\u{d}key") && kv.contains("row\\u{1b}val"));
        assert!(!kv.contains('\x1b') && !kv.contains('\x07'));

        let rows = [CsvRow {
            formula: "cell\x1b[32m",
            quoted: "plain\x07",
            header_ctrl: "x",
        }];
        let listing = CTRL_LISTING_SPEC
            .listing(&payload, &rows, &(), OutputFormat::Table)
            .unwrap()
            .with_banner("Banner:\x1b[33m!");
        let rendered_listing = render_to_string(Reply::listing(listing), OutputFormat::Table);
        assert!(rendered_listing.starts_with("Banner:\\u{1b}[33m!\n"));
        assert!(rendered_listing.contains("Head\\u{1b}[31m"));
        assert!(rendered_listing.contains("cell\\u{1b}[32m"));
        assert!(rendered_listing.contains("plain\\u{7}"));
        assert!(!rendered_listing.contains('\x1b') && !rendered_listing.contains('\x07'));
    }

    #[test]
    fn table_cuts_only_the_shortened_column_to_the_terminal_width() {
        const SPEC: TableSpec<(&str, &str)> = TableSpec {
            table: &[
                TableColumn::shortened_to_fit("name", "Name", |row, ()| Ok(row.0.to_owned())),
                TableColumn::new("id", "ID", |row, ()| Ok(row.1.to_owned())),
            ],
            csv: CsvSpec::Columns(&[]),
        };
        let rows = [
            ("A.Release.Name.Without.Any.Spaces.2026.2160p", "id-1"),
            ("a name made of several short words and so on", "id-2"),
            ("東京東京東京東京東京東京東京東京東京東京東京", "id-3"),
            ("short", "id-4"),
        ];
        let table = |width: Option<u16>| {
            let listing = SPEC.listing(&(), &rows, &(), OutputFormat::Table).unwrap();
            let mut io = Io::in_memory();
            if let Some(width) = width {
                io = io.with_stdout_width(width);
            }
            render(Reply::listing(listing), OutputFormat::Table, &mut io).unwrap();
            io.stdout_text()
        };

        let full = table(None);
        for (name, id) in rows {
            assert!(full.contains(name) && full.contains(id), "{full}");
        }
        assert_eq!(table(Some(55)), full);
        assert_eq!(
            table(Some(40)),
            concat!(
                "+-------------------------------+------+\n",
                "| Name                          | ID   |\n",
                "+======================================+\n",
                "| A.Release.Name.Without.Any.S… | id-1 |\n",
                "|-------------------------------+------|\n",
                "| a name made of several short… | id-2 |\n",
                "|-------------------------------+------|\n",
                "| 東京東京東京東京東京東京東京… | id-3 |\n",
                "|-------------------------------+------|\n",
                "| short                         | id-4 |\n",
                "+-------------------------------+------+\n",
            )
        );
        // The column stays 20 wide in a terminal too narrow for the table.
        assert_eq!(table(Some(1)), table(Some(31)));
    }

    #[test]
    fn render_json_preserves_struct_field_declaration_order() {
        let payload = OrderedPayload {
            zebra: "first",
            alpha: 2,
            middle: false,
        };
        let expected = "{\n  \"zebra\": \"first\",\n  \"alpha\": 2,\n  \"middle\": false\n}\n";

        assert_eq!(
            render_to_string(Reply::sentence(&payload, "s").unwrap(), OutputFormat::Json),
            expected
        );
        assert_eq!(
            render_to_string(
                Reply::scalar("k", &"v", &payload).unwrap(),
                OutputFormat::Json
            ),
            expected
        );
        assert_eq!(
            render_to_string(
                Reply::key_value(&payload, vec![["k".into(), "v".into()]]).unwrap(),
                OutputFormat::Json
            ),
            expected
        );
        let listing = CTRL_LISTING_SPEC
            .listing(&payload, &[], &(), OutputFormat::Json)
            .unwrap()
            .with_banner("ignored in json");
        assert_eq!(
            render_to_string(Reply::listing(listing), OutputFormat::Json),
            expected
        );
        assert_eq!(
            render_to_string(Reply::accepted("ok"), OutputFormat::Json),
            "{}\n"
        );
        assert_eq!(
            render_to_string(Reply::raw_secret("api_key", "secret"), OutputFormat::Json),
            "{\n  \"api_key\": \"secret\"\n}\n"
        );
    }

    #[test]
    fn render_csv_preserves_exact_unmutated_values_with_rfc4180_quoting() {
        let rows = [
            CsvRow {
                formula: "=CMD|'/C calc'!A0",
                quoted: "+1+1",
                header_ctrl: "-2+3",
            },
            CsvRow {
                formula: "@SUM(A1:A2)",
                quoted: "a, \"b\"\nc\rd",
                header_ctrl: "plain",
            },
        ];
        let listing = CTRL_LISTING_SPEC
            .listing(&serde_json::json!({}), &rows, &(), OutputFormat::Csv)
            .unwrap()
            .with_banner("Banner omitted in CSV");
        let csv = render_to_string(Reply::listing(listing), OutputFormat::Csv);

        assert_eq!(
            csv,
            concat!(
                "formula,quoted,header_ctrl\n",
                "=CMD|'/C calc'!A0,+1+1,-2+3\n",
                "@SUM(A1:A2),\"a, \"\"b\"\"\nc\rd\",plain\n",
            )
        );
    }

    #[test]
    fn render_rejects_csv_on_non_listing_variants_and_matches_supports_csv() {
        let payload = OrderedPayload {
            zebra: "z",
            alpha: 1,
            middle: true,
        };
        let non_csv = [
            Reply::accepted("ok"),
            Reply::sentence(&payload, "ok").unwrap(),
            Reply::scalar("k", &"v", &payload).unwrap(),
            Reply::key_value(&payload, vec![["k".into(), "v".into()]]).unwrap(),
            Reply::raw_secret("api_key", "secret"),
        ];
        for reply in non_csv {
            assert!(!reply.supports_csv());
            let mut io = Io::in_memory();
            let err = render(reply, OutputFormat::Csv, &mut io).unwrap_err();
            assert_eq!(err.status_and_hint().0, Status::Usage);
            assert_eq!(io.stdout_bytes(), b"");
        }

        let listing = Reply::listing(
            CTRL_LISTING_SPEC
                .listing(&payload, &[], &(), OutputFormat::Csv)
                .unwrap(),
        );
        assert!(listing.supports_csv());
        let mut io = Io::in_memory();
        render(listing, OutputFormat::Csv, &mut io).unwrap();
        assert_eq!(io.stdout_text(), "formula,quoted,header_ctrl\n");
    }

    #[test]
    fn render_treats_broken_pipe_as_success() {
        struct BrokenPipeWriter;
        impl Write for BrokenPipeWriter {
            fn write(&mut self, _buf: &[u8]) -> io::Result<usize> {
                Err(io::Error::new(ErrorKind::BrokenPipe, "broken pipe"))
            }
            fn flush(&mut self) -> io::Result<()> {
                Err(io::Error::new(ErrorKind::BrokenPipe, "broken pipe"))
            }
        }

        for format in [OutputFormat::Table, OutputFormat::Json, OutputFormat::Csv] {
            let listing = CTRL_LISTING_SPEC
                .listing(&serde_json::json!({}), &[], &(), format)
                .unwrap()
                .with_banner("banner");
            let mut io = Io::in_memory().with_stdout_writer(BrokenPipeWriter);
            render(Reply::listing(listing), format, &mut io).unwrap();
        }
    }

    #[test]
    fn json_value_text_helpers_handle_scalars_lists_and_containers() {
        assert_eq!(scalar_text(&Value::Null).unwrap(), "");
        assert_eq!(scalar_text(&serde_json::json!("hi")).unwrap(), "hi");
        assert_eq!(scalar_text(&serde_json::json!(42)).unwrap(), "42");
        assert_eq!(scalar_text(&serde_json::json!(true)).unwrap(), "true");
        scalar_text(&serde_json::json!([1])).unwrap_err();

        assert_eq!(
            scalar_or_list_text(&serde_json::json!(["a", 2, true])).unwrap(),
            "a,2,true"
        );
        assert_eq!(
            value_text_compact(&serde_json::json!({"a": 1})),
            "{\"a\":1}"
        );
        assert_eq!(
            value_text_pretty(&serde_json::json!({"a": 1})).unwrap(),
            "{\n  \"a\": 1\n}"
        );
        assert_eq!(value_text_pretty(&Value::Null).unwrap(), "");
    }

    #[test]
    fn write_csv_flushes_once_after_all_rows() {
        #[derive(Default)]
        struct RecordingWriter {
            bytes: Vec<u8>,
            flushes: usize,
        }

        impl Write for RecordingWriter {
            fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
                self.bytes.write(bytes)
            }

            fn flush(&mut self) -> io::Result<()> {
                self.flushes += 1;
                Ok(())
            }
        }

        let mut out = RecordingWriter::default();
        let headers = ["name", "note"];
        let rows = [
            vec!["alpha".into(), "plain".into()],
            vec!["beta".into(), "with,comma".into()],
            vec!["gamma".into(), "say \"hi\"".into()],
        ];
        write_csv(&mut out, &headers, &rows).unwrap();

        assert_eq!(
            out.bytes,
            b"name,note\nalpha,plain\nbeta,\"with,comma\"\ngamma,\"say \"\"hi\"\"\"\n"
        );
        assert_eq!(out.flushes, 1);
    }

    #[test]
    fn escape_table_text_preserves_printable_text_and_layout() {
        assert_eq!(
            escape_table_text("café\t東京\n\x1b\r\x07\x7f\u{80}"),
            "café\t東京\n\\u{1b}\\u{d}\\u{7}\\u{7f}\\u{80}"
        );
    }

    #[test]
    fn escape_csv_plain() {
        assert_eq!(escape_csv_field("hello"), "hello");
    }

    #[test]
    fn escape_csv_with_comma() {
        assert_eq!(escape_csv_field("hello,world"), "\"hello,world\"");
    }

    #[test]
    fn escape_csv_with_quotes() {
        assert_eq!(escape_csv_field(r#"say "hi""#), r#""say ""hi""""#);
    }

    #[test]
    fn escape_csv_with_newline() {
        assert_eq!(escape_csv_field("line1\nline2"), "\"line1\nline2\"");
    }

    #[test]
    fn escape_csv_with_carriage_return() {
        assert_eq!(escape_csv_field("line1\rline2"), "\"line1\rline2\"");
    }

    #[test]
    fn escape_csv_with_comma_and_quotes() {
        assert_eq!(escape_csv_field(r#"a,"b""#), r#""a,""b""""#);
    }
}
