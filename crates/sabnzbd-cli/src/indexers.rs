//! Search and test the indexers set up on the instance.

use std::time::Duration;

use clap::{Args, Subcommand};
#[cfg(test)]
use sabnzbd_core::Call;
use sabnzbd_core::{
    IndexerCategories, IndexerSearchQuery, IndexerSearchResult, IndexerTest, SabnzbdClient, input,
};

use crate::{
    commands::CommandOutcome,
    diagnostic::CliError,
    inputs::{self, LocalFilePath},
    io::Io,
    listing::{age, size},
    output::{CsvColumn, CsvSpec, OutputFormat, Reply, TableColumn, TableSpec},
};

/// `SABnzbd` gives an indexer 15 seconds per request, and tries each of its addresses in turn.
const TIMEOUT_FLOOR: Duration = Duration::from_mins(1);

/// `SABnzbd` gives the same empty reply for all of these.
const NO_RESULTS: &str = "sabnzbd: no results; nothing matched, no indexer is enabled, or every indexer failed; sabnzbd instance warnings lists failures";

#[derive(Subcommand)]
pub(crate) enum IndexersCommand {
    #[command(
        about = "Search the indexers set up on the instance.",
        long_about = "Search every enabled indexer and list the results, newest first. Needs SABnzbd 5.2 or later. Each indexer returns at most 100 results, and every search counts against its limits. An indexer that fails is left out, and only sabnzbd instance warnings shows it. The table has no links. JSON and CSV give each result's nzb_url, which usually holds the indexer's API key.",
        after_help = "Examples:\n  sabnzbd indexers search \"big buck bunny\"\n  sabnzbd indexers search --category 5000 --category 2040\n  sabnzbd indexers search \"big buck bunny\" --output json | jq -r '.results[0].nzb_url'"
    )]
    Search(SearchArgs),
    #[command(
        about = "List the categories a search can be limited to.",
        long_about = "List the categories a search can be limited to. Needs SABnzbd 5.2 or later. The main categories are always the same. Subcategories come from the enabled indexers, and an indexer that fails adds none.",
        after_help = "Examples:\n  sabnzbd indexers categories"
    )]
    Categories,
    #[command(
        about = "Test an indexer.",
        long_about = "Test an indexer. Needs SABnzbd 5.2 or later. The instance reads the indexer's capabilities and runs a search for one result. If the instance cannot reach the indexer, its message can include the indexer's API key.",
        after_help = "Examples:\n  sabnzbd indexers test --url https://api.example.com --indexer-key-file ./indexer-key\n  sabnzbd indexers test --url https://api.example.com --indexer my-indexer"
    )]
    Test(IndexerTestArgs),
}

#[derive(Args)]
pub(crate) struct SearchArgs {
    /// Text to search for. Without it, the indexers return their newest NZBs in --category.
    #[arg(required_unless_present = "category")]
    text: Option<input::NonBlank>,
    /// Category ID as shown by indexers categories. Repeat it to search several.
    #[arg(long, value_name = "ID")]
    category: Vec<u32>,
}

impl SearchArgs {
    fn query(self) -> Result<IndexerSearchQuery, CliError> {
        let mut query = IndexerSearchQuery::new();
        if let Some(text) = self.text {
            query = query.text(text);
        }
        if !self.category.is_empty() {
            query = query.categories(input::NonEmpty::new(self.category)?);
        }
        Ok(query)
    }
}

#[derive(Args)]
pub(crate) struct IndexerTestArgs {
    /// Indexer URL to test.
    #[arg(long)]
    url: input::NonBlank,
    /// Use the API path stored under this indexer name in the instance config, and its API key unless --indexer-key-file is given.
    #[arg(long, value_name = "NAME")]
    indexer: Option<input::NonBlank>,
    /// Read the indexer's API key from a local file, trimming trailing whitespace.
    #[arg(long, value_name = "FILE")]
    indexer_key_file: Option<LocalFilePath>,
}

impl IndexerTestArgs {
    fn prepare(self, io: &Io) -> Result<IndexerTest, CliError> {
        let mut test = IndexerTest::new(self.url);
        if let Some(name) = self.indexer {
            test = test.saved_indexer(name);
        }
        if let Some(path) = self.indexer_key_file {
            test = test.api_key(inputs::read_indexer_key_file(path.as_path(), io)?);
        }
        Ok(test)
    }
}

pub(crate) enum PreparedIndexers {
    Search(IndexerSearchQuery),
    Categories,
    Test(IndexerTest),
}

impl IndexersCommand {
    #[cfg(test)]
    pub(crate) const fn calls(&self) -> &'static [Call] {
        match self {
            Self::Search(_) => &[Call::IndexersSearch],
            Self::Categories => &[Call::IndexersCategories],
            Self::Test(_) => &[Call::IndexersTest],
        }
    }

    pub(crate) const fn returns_rows(&self) -> bool {
        matches!(self, Self::Search(_) | Self::Categories)
    }

    pub(crate) const fn min_request_timeout() -> Duration {
        TIMEOUT_FLOOR
    }

    pub(crate) fn prepare(self, io: &Io) -> Result<PreparedIndexers, CliError> {
        match self {
            Self::Search(args) => Ok(PreparedIndexers::Search(args.query()?)),
            Self::Categories => Ok(PreparedIndexers::Categories),
            Self::Test(args) => Ok(PreparedIndexers::Test(args.prepare(io)?)),
        }
    }
}

impl PreparedIndexers {
    pub(crate) async fn run(
        self,
        client: &SabnzbdClient,
        format: OutputFormat,
    ) -> Result<CommandOutcome, CliError> {
        match self {
            Self::Search(query) => {
                let found = client.indexers().search(&query).await?;
                let notice = found.results.is_empty().then(|| NO_RESULTS.into());
                let listing = SEARCH_RESULTS.listing(&found, &found.results, &(), format)?;
                Ok(CommandOutcome::ok(Reply::listing(listing)).with_notice(notice))
            }
            Self::Categories => {
                let categories = client.indexers().categories().await?;
                let rows = category_rows(&categories);
                let listing = CATEGORIES.listing(&categories, &rows, &(), format)?;
                Ok(CommandOutcome::ok(Reply::listing(listing)))
            }
            Self::Test(options) => {
                CommandOutcome::from_outcome(&client.indexers().test(&options).await?)
            }
        }
    }
}

const SEARCH_RESULTS: TableSpec<IndexerSearchResult> = TableSpec {
    table: &[
        TableColumn::shortened_to_fit("title", "Title", |result, ()| Ok(result.title.clone())),
        TableColumn::new("age_seconds", "Age", |result, ()| {
            Ok(result.age.map_or_default(age))
        }),
        TableColumn::new("size_bytes", "Size", |result, ()| {
            Ok(result.size_bytes.map_or_default(size))
        }),
        TableColumn::new("category", "Category", |result, ()| {
            Ok(result.category.clone().unwrap_or_default())
        }),
        TableColumn::new("password_protected", "Password", |result, ()| {
            Ok(if result.password_protected { "yes" } else { "" }.into())
        }),
        TableColumn::new("indexer_domain", "Indexer", |result, ()| {
            Ok(result.indexer_domain.clone().unwrap_or_default())
        }),
    ],
    csv: CsvSpec::model_fields(&[
        "title",
        "nzb_url",
        "details_url",
        "indexer_domain",
        "category",
        "size_bytes",
        "age_seconds",
        "password_protected",
    ]),
};

/// A category, or one of its subcategories.
struct CategoryRow {
    id: u32,
    category: String,
    subcategory: String,
}

const CATEGORIES: TableSpec<CategoryRow> = TableSpec {
    table: &[
        TableColumn::new("id", "ID", |row, ()| Ok(row.id.to_string())),
        TableColumn::new("category", "Category", |row, ()| Ok(row.category.clone())),
        TableColumn::new("subcategory", "Subcategory", |row, ()| {
            Ok(row.subcategory.clone())
        }),
    ],
    csv: CsvSpec::Columns(&[
        CsvColumn::new("id", |row, ()| Ok(row.id.to_string())),
        CsvColumn::new("category", |row, ()| Ok(row.category.clone())),
        CsvColumn::new("subcategory", |row, ()| Ok(row.subcategory.clone())),
    ]),
};

fn category_rows(categories: &IndexerCategories) -> Vec<CategoryRow> {
    let mut rows = Vec::new();
    for main in &categories.categories {
        let row = |id, subcategory: &str| CategoryRow {
            id,
            category: main.name.clone(),
            subcategory: subcategory.to_owned(),
        };
        rows.push(row(main.id, ""));
        rows.extend(main.subcategories.iter().map(|sub| row(sub.id, &sub.name)));
    }
    rows
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        Status, output,
        test_run::{printed, run},
    };
    use serde_json::Value;

    #[tokio::test]
    async fn only_the_table_leaves_out_the_links_of_results() {
        let reply = r#"{"nzbsearch": {"query": "show", "total": 2, "total_available": 9, "results": [
            {"title": "Show", "url": "https://indexer.test/get?apikey=k", "baselink": "indexer.test",
             "size_str": "1.5 GB", "age": "400d", "category": "TV > HD",
             "details_url": "https://indexer.test/1", "password": true},
            {"title": "Other", "url": "https://indexer.test/2", "baselink": "", "size_str": "0 B",
             "age": "", "category": "", "details_url": "", "password": false}
        ]}}"#;
        let table = printed(&["indexers", "search", "show"], "table", reply).await;
        assert_eq!(
            table,
            "\
+-------+------+---------+----------+----------+--------------+
| Title | Age  | Size    | Category | Password | Indexer      |
+=============================================================+
| Show  | 400d | 1.5 GiB | TV > HD  | yes      | indexer.test |
|-------+------+---------+----------+----------+--------------|
| Other |      |         |          |          |              |
+-------+------+---------+----------+----------+--------------+
"
        );
        let csv = printed(&["indexers", "search", "show"], "csv", reply).await;
        assert_eq!(csv, "\
title,nzb_url,details_url,indexer_domain,category,size_bytes,age_seconds,password_protected
Show,https://indexer.test/get?apikey=k,https://indexer.test/1,indexer.test,TV > HD,1610612736,34560000,true
Other,https://indexer.test/2,,,,,,false
");
        let json = printed(&["indexers", "search", "show"], "json", reply).await;
        output::assert_model_coverage(
            "SEARCH_RESULTS",
            &SEARCH_RESULTS,
            &serde_json::from_str::<Value>(&json).unwrap()["results"][0],
            &[],
            &[],
        )
        .unwrap();
    }

    #[tokio::test]
    async fn a_search_without_results_lists_the_possible_causes() {
        let reply =
            r#"{"nzbsearch": {"query": "a", "results": [], "total": 0, "total_available": 0}}"#;
        let empty = run(&["indexers", "search", "a", "--output", "json"], reply).await;
        assert_eq!(empty.status, Status::Success);
        assert_eq!(empty.stderr, format!("{NO_RESULTS}\n"));
        let found: Value = serde_json::from_str(&empty.stdout).unwrap();
        assert_eq!(
            found,
            serde_json::json!({"results": [], "total_available": 0})
        );
    }

    #[tokio::test]
    async fn categories_print_with_their_subcategories() {
        let reply = r#"{"nzbsearch": {"indexers": [], "categories": [
            {"id": 1000, "name": "Console", "subcats": []},
            {"id": 5000, "name": "TV", "subcats": [{"id": 5040, "name": "HD"}]}
        ]}}"#;
        let table = printed(&["indexers", "categories"], "table", reply).await;
        assert_eq!(
            table,
            "\
+------+----------+-------------+
| ID   | Category | Subcategory |
+===============================+
| 1000 | Console  |             |
|------+----------+-------------|
| 5000 | TV       |             |
|------+----------+-------------|
| 5040 | TV       | HD          |
+------+----------+-------------+
"
        );
        let csv = printed(&["indexers", "categories"], "csv", reply).await;
        assert_eq!(
            csv,
            "id,category,subcategory\n1000,Console,\n5000,TV,\n5040,TV,HD\n"
        );
        output::assert_table_spec_layout("CATEGORIES", &CATEGORIES).unwrap();
    }
}
