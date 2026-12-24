//! Model-agnostic table and CSV column specifications paired with typed row extractors.

use serde::Serialize;

use crate::diagnostic::CliError;

use super::{JsonPayload, OutputFormat, scalar_text};

/// One column in a human-readable table, pairing its model field key (for coverage checks),
/// display header, and typed cell extractor.
pub(crate) struct TableColumn<T, C = ()> {
    #[cfg(test)]
    pub(crate) field: &'static str,
    pub(crate) header: &'static str,
    /// Whether the cells may be cut to fit the table in the terminal.
    shortened: bool,
    pub(crate) extract: fn(&T, &C) -> Result<String, CliError>,
}

impl<T, C> TableColumn<T, C> {
    /// Pairs a model field key, display header, and row cell extractor.
    pub(crate) const fn new(
        field: &'static str,
        header: &'static str,
        extract: fn(&T, &C) -> Result<String, CliError>,
    ) -> Self {
        #[cfg(not(test))]
        let _ = field;
        Self {
            #[cfg(test)]
            field,
            header,
            shortened: false,
            extract,
        }
    }

    /// Like [`TableColumn::new`], for the one column whose cells may be cut to fit the terminal.
    pub(crate) const fn shortened_to_fit(
        field: &'static str,
        header: &'static str,
        extract: fn(&T, &C) -> Result<String, CliError>,
    ) -> Self {
        let mut column = Self::new(field, header, extract);
        column.shortened = true;
        column
    }
}

/// One column in an explicit CSV projection, pairing its CSV header with its cell extractor.
pub(crate) struct CsvColumn<T, C = ()> {
    pub(crate) header: &'static str,
    pub(crate) extract: fn(&T, &C) -> Result<String, CliError>,
}

impl<T, C> CsvColumn<T, C> {
    /// Pairs a CSV header with its row cell extractor.
    pub(crate) const fn new(
        header: &'static str,
        extract: fn(&T, &C) -> Result<String, CliError>,
    ) -> Self {
        Self { header, extract }
    }
}

/// How CSV headers and cell values are derived for a [`TableSpec`].
pub(crate) enum CsvSpec<T: 'static, C: 'static = ()> {
    /// Project scalar JSON fields from each serialized item in declared header order.
    ModelFields {
        headers: &'static [&'static str],
        extract: fn(&T, &[&str]) -> Result<Vec<String>, CliError>,
    },
    /// Extract each CSV column explicitly from each item and context.
    Columns(&'static [CsvColumn<T, C>]),
}

impl<T: 'static, C: 'static> CsvSpec<T, C> {
    /// Declares a CSV projection that serializes each `T` and reads the named scalar fields.
    pub(crate) const fn model_fields(headers: &'static [&'static str]) -> Self
    where
        T: Serialize,
    {
        Self::ModelFields {
            headers,
            extract: extract_model_csv_row::<T>,
        }
    }

    pub(crate) fn headers(&self) -> Vec<&'static str> {
        match self {
            Self::ModelFields { headers, .. } => headers.to_vec(),
            Self::Columns(columns) => columns.iter().map(|column| column.header).collect(),
        }
    }

    fn extract_row(&self, item: &T, context: &C) -> Result<Vec<String>, CliError> {
        match self {
            Self::ModelFields { headers, extract } => extract(item, headers),
            Self::Columns(columns) => columns
                .iter()
                .map(|column| (column.extract)(item, context))
                .collect(),
        }
    }
}

fn extract_model_csv_row<T: Serialize>(
    item: &T,
    headers: &[&str],
) -> Result<Vec<String>, CliError> {
    let row = serde_json::to_value(item)?;
    headers
        .iter()
        .map(|key| {
            let value = row
                .get(key)
                .ok_or_else(|| anyhow::anyhow!("missing CSV field {key}"))?;
            scalar_text(value)
        })
        .collect()
}

/// Paired table and CSV column definitions for a listing of `T`.
pub(crate) struct TableSpec<T: 'static, C: 'static = ()> {
    pub(crate) table: &'static [TableColumn<T, C>],
    pub(crate) csv: CsvSpec<T, C>,
}

/// A listing built for the one output format it will be printed in.
#[derive(Debug)]
pub(crate) enum Listing {
    Json(JsonPayload),
    Table {
        banner: Option<String>,
        headers: Vec<&'static str>,
        /// The index of the column that may be cut to fit the terminal.
        shortened: Option<usize>,
        rows: Vec<Vec<String>>,
    },
    Csv {
        headers: Vec<&'static str>,
        rows: Vec<Vec<String>>,
    },
}

impl Listing {
    pub(crate) fn json(model: &impl Serialize) -> Result<Self, CliError> {
        Ok(Self::Json(JsonPayload::from_serialize(model)?))
    }

    /// Attaches a summary banner shown above a table. JSON and CSV have none.
    pub(crate) fn with_banner(mut self, text: impl Into<String>) -> Self {
        if let Self::Table { banner, .. } = &mut self {
            *banner = Some(text.into());
        }
        self
    }
}

impl<T: 'static, C: 'static> TableSpec<T, C> {
    /// Builds a [`Listing`] in `format`: JSON from the envelope `model`, and table or CSV rows
    /// from `items` and the formatting `context`.
    pub(crate) fn listing<M: Serialize>(
        &self,
        model: &M,
        items: &[T],
        context: &C,
        format: OutputFormat,
    ) -> Result<Listing, CliError> {
        Ok(match format {
            OutputFormat::Json => Listing::json(model)?,
            OutputFormat::Table => Listing::Table {
                banner: None,
                headers: self.table.iter().map(|column| column.header).collect(),
                shortened: self.table.iter().position(|column| column.shortened),
                rows: items
                    .iter()
                    .map(|item| {
                        self.table
                            .iter()
                            .map(|column| (column.extract)(item, context))
                            .collect()
                    })
                    .collect::<Result<_, CliError>>()?,
            },
            OutputFormat::Csv => Listing::Csv {
                headers: self.csv.headers(),
                rows: items
                    .iter()
                    .map(|item| self.csv.extract_row(item, context))
                    .collect::<Result<_, CliError>>()?,
            },
        })
    }
}

/// Verifies that a [`TableSpec`] has non-empty, non-blank, duplicate-free table and CSV headers.
#[cfg(test)]
pub(crate) fn assert_table_spec_layout<T: 'static, C: 'static>(
    listing: &str,
    spec: &TableSpec<T, C>,
) -> anyhow::Result<()> {
    use anyhow::ensure;

    let table_headers: Vec<&str> = spec.table.iter().map(|column| column.header).collect();
    let csv_headers = spec.csv.headers();
    ensure!(!table_headers.is_empty(), "{listing}: no table columns");
    ensure!(!csv_headers.is_empty(), "{listing}: no CSV columns");
    for headers in [table_headers.as_slice(), csv_headers.as_slice()] {
        let mut seen = std::collections::BTreeSet::new();
        for header in headers {
            ensure!(!header.trim().is_empty(), "{listing}: blank header");
            ensure!(
                seen.insert(*header),
                "{listing}: duplicate header {header:?}"
            );
        }
    }
    Ok(())
}

/// Verifies that a model-backed [`TableSpec`] covers every scalar JSON field of `example`,
/// documents every excluded non-scalar field, and maps every table column to a real field.
#[cfg(test)]
pub(crate) fn assert_model_coverage<T: 'static, C: 'static, M: Serialize>(
    listing: &str,
    spec: &TableSpec<T, C>,
    example: &M,
    non_scalar: &[(&str, &str)],
    extra_keys: &[&str],
) -> anyhow::Result<()> {
    use anyhow::{Context as _, ensure};

    assert_table_spec_layout(listing, spec)?;
    let csv_headers = spec.csv.headers();
    let serialized = serde_json::to_value(example)?;
    let fields = serialized.as_object().context("expected a model object")?;
    let has_field = |key: &str| fields.contains_key(key) || extra_keys.contains(&key);

    for key in extra_keys {
        ensure!(
            csv_headers.contains(key),
            "{listing}: declared extra key {key} is not in CSV headers"
        );
    }
    for key in &csv_headers {
        ensure!(has_field(key), "{listing}: missing CSV field {key}");
    }
    for (key, reason) in non_scalar {
        ensure!(
            !reason.trim().is_empty(),
            "{listing}: non-scalar field {key} needs a non-empty reason"
        );
        ensure!(
            fields.contains_key(*key),
            "{listing}: non-scalar field {key} ({reason}) is missing from the model"
        );
        ensure!(
            !csv_headers.contains(key),
            "{listing}: non-scalar field {key} ({reason}) has a CSV column"
        );
    }
    for key in fields.keys() {
        ensure!(
            csv_headers.contains(&key.as_str()) || non_scalar.iter().any(|(field, _)| field == key),
            "{listing}: model field {key} needs a CSV column at the end or a non-scalar reason"
        );
    }
    for column in spec.table {
        ensure!(
            has_field(column.field),
            "{listing}: table header {:?} refers to missing model field {}",
            column.header,
            column.field
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Serialize)]
    struct SampleRow {
        id: &'static str,
        count: u32,
        tags: Vec<&'static str>,
    }

    #[derive(Serialize)]
    struct SampleEnvelope {
        z_total: u32,
        a_rows: Vec<SampleRow>,
    }

    const SAMPLE_SPEC: TableSpec<SampleRow> = TableSpec {
        table: &[
            TableColumn::new("id", "ID", |row, ()| Ok(row.id.to_owned())),
            TableColumn::new("count", "Count", |row, ()| {
                Ok(format!("{} items", row.count))
            }),
        ],
        csv: CsvSpec::model_fields(&["id", "count"]),
    };

    fn sample_listing(format: OutputFormat) -> Listing {
        let envelope = SampleEnvelope {
            z_total: 1,
            a_rows: vec![SampleRow {
                id: "row-1",
                count: 3,
                tags: vec!["a"],
            }],
        };
        SAMPLE_SPEC
            .listing(&envelope, &envelope.a_rows, &(), format)
            .unwrap()
            .with_banner("Summary")
    }

    #[test]
    fn table_spec_builds_table_and_csv_rows() {
        let Listing::Table {
            banner,
            headers: table_headers,
            shortened,
            rows: table_rows,
        } = sample_listing(OutputFormat::Table)
        else {
            panic!("expected a table");
        };
        assert_eq!(banner.as_deref(), Some("Summary"));
        assert_eq!(table_headers, vec!["ID", "Count"]);
        assert_eq!(shortened, None);
        assert_eq!(table_rows, vec![vec!["row-1", "3 items"]]);

        let Listing::Csv { headers, rows } = sample_listing(OutputFormat::Csv) else {
            panic!("expected CSV");
        };
        assert_eq!(headers, vec!["id", "count"]);
        assert_eq!(rows, vec![vec!["row-1", "3"]]);
    }

    #[test]
    fn listing_builds_only_the_requested_format() {
        const BROKEN: fn(&(), &()) -> Result<String, CliError> =
            |(), ()| Err(anyhow::anyhow!("this format was not requested").into());
        const SPEC: TableSpec<()> = TableSpec {
            table: &[TableColumn::new("id", "ID", BROKEN)],
            csv: CsvSpec::Columns(&[CsvColumn::new("id", BROKEN)]),
        };

        SPEC.listing(&(), &[()], &(), OutputFormat::Json).unwrap();
        for format in [OutputFormat::Table, OutputFormat::Csv] {
            SPEC.listing(&(), &[()], &(), format).unwrap_err();
        }
    }

    #[test]
    fn model_coverage_accepts_complete_spec_and_rejects_gaps() {
        const BAD_TABLE: TableSpec<SampleRow> = TableSpec {
            table: &[TableColumn::new("nonexistent", "Bad", |_, ()| {
                Ok(String::new())
            })],
            csv: CsvSpec::model_fields(&["id", "count"]),
        };

        let row = SampleRow {
            id: "row-1",
            count: 3,
            tags: vec!["a"],
        };
        assert_model_coverage(
            "SAMPLE_SPEC",
            &SAMPLE_SPEC,
            &row,
            &[("tags", "an array of tags")],
            &[],
        )
        .unwrap();

        // Omitting the non-scalar explanation must fail.
        assert_model_coverage("SAMPLE_SPEC", &SAMPLE_SPEC, &row, &[], &[]).unwrap_err();

        // A table column referencing an unknown field must fail.
        assert_model_coverage(
            "BAD_TABLE",
            &BAD_TABLE,
            &row,
            &[("tags", "an array of tags")],
            &[],
        )
        .unwrap_err();
    }

    #[test]
    fn custom_csv_columns_support_extra_keys() {
        struct KeyedRow {
            key: String,
            id: &'static str,
            count: u32,
        }

        const KEYED_SPEC: TableSpec<KeyedRow> = TableSpec {
            table: &[
                TableColumn::new("key", "Key", |item, ()| Ok(item.key.clone())),
                TableColumn::new("id", "ID", |item, ()| Ok(item.id.to_owned())),
            ],
            csv: CsvSpec::Columns(&[
                CsvColumn::new("key", |item, ()| Ok(item.key.clone())),
                CsvColumn::new("id", |item, ()| Ok(item.id.to_owned())),
                CsvColumn::new("count", |item, ()| Ok(item.count.to_string())),
            ]),
        };

        let sample = SampleRow {
            id: "row-1",
            count: 7,
            tags: vec![],
        };
        assert_model_coverage(
            "KEYED_SPEC",
            &KEYED_SPEC,
            &sample,
            &[("tags", "an array of tags")],
            &["key"],
        )
        .unwrap();
    }
}
