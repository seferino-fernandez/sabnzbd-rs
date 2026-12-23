//! Restricted catalogues through the real stdio binary.

use super::{Startup, exchange};

#[tokio::test]
async fn read_only_api_key_lists_the_read_tools() -> anyhow::Result<()> {
    exchange("2025-11-25", Startup::ReadOnly).await
}

#[tokio::test]
async fn read_only_nzb_key_starts_with_only_the_two_checks() -> anyhow::Result<()> {
    exchange("2025-11-25", Startup::ReadOnlyNzbKey).await
}

#[tokio::test]
async fn nzb_key_lists_the_three_adds_and_two_checks() -> anyhow::Result<()> {
    exchange("2026-07-28", Startup::NzbKey).await
}
