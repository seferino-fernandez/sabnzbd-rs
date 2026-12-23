//! Server statistics and unblocking.

use std::collections::BTreeMap;
use std::num::NonZeroU32;

use sabnzbd_core::{Call, SabnzbdClient, ServerStatistic, ServerStatistics, input};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::budget::Narrowing;
use super::error::ToolError;
use super::registry::{ToolRegistry, ToolSpec};

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct GetServerStatistics {
    /// Calendar days to include, ending on the newest day in any server's figures. Omitted, the per-day maps are left out.
    #[serde(default)]
    days: Option<NonZeroU32>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct UnblockServer {
    /// Configuration name, given as name by `sabnzbd_get_instance_config` with section servers. The instance status shows the display name, which can differ.
    server: input::NonBlank,
}

#[derive(Serialize, JsonSchema)]
#[schemars(rename = "ServerStatistics", deny_unknown_fields)]
struct ProjectedServerStatistics {
    /// All-time traffic, exact to the byte.
    total_bytes: u64,
    /// Traffic this month, exact to the byte.
    month_bytes: u64,
    /// Traffic this week, exact to the byte.
    week_bytes: u64,
    /// Traffic today, exact to the byte.
    day_bytes: u64,
    /// Statistics keyed by server configuration name, in name order.
    servers: BTreeMap<String, ProjectedServerStatistic>,
}

/// Traffic and article counts for one configured server.
#[derive(Serialize, JsonSchema)]
#[schemars(rename = "ServerStatistic", deny_unknown_fields)]
struct ProjectedServerStatistic {
    /// All-time traffic, exact to the byte.
    total_bytes: u64,
    /// Traffic this month, exact to the byte.
    month_bytes: u64,
    /// Traffic this week, exact to the byte.
    week_bytes: u64,
    /// Traffic today, exact to the byte.
    day_bytes: u64,
    /// Traffic by day, exact to the byte.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(with = "BTreeMap<String, u64>")]
    daily_bytes: Option<BTreeMap<String, u64>>,
    /// Article attempts by day.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(with = "BTreeMap<String, u32>")]
    articles_tried: Option<BTreeMap<String, u32>>,
    /// Failed articles by day, reported as `articles_success` by `SABnzbd` 5.1.3.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(with = "BTreeMap<String, u32>")]
    articles_failed: Option<BTreeMap<String, u32>>,
}

impl ProjectedServerStatistics {
    fn from_core(mut statistics: ServerStatistics, days: Option<NonZeroU32>) -> Self {
        let include_daily = days.is_some();
        if let Some(days) = days {
            statistics.retain_recent_days(days);
        }
        let servers = statistics
            .servers
            .into_iter()
            .map(|(name, stat)| {
                (
                    name,
                    ProjectedServerStatistic::from_core(stat, include_daily),
                )
            })
            .collect();
        Self {
            total_bytes: statistics.total_bytes,
            month_bytes: statistics.month_bytes,
            week_bytes: statistics.week_bytes,
            day_bytes: statistics.day_bytes,
            servers,
        }
    }
}

fn stringify_dates<K: ToString, V>(map: BTreeMap<K, V>) -> BTreeMap<String, V> {
    map.into_iter()
        .map(|(date, value)| (date.to_string(), value))
        .collect()
}

impl ProjectedServerStatistic {
    fn from_core(stat: ServerStatistic, include_daily: bool) -> Self {
        let (daily_bytes, articles_tried, articles_failed) = if include_daily {
            (
                Some(stringify_dates(stat.daily_bytes)),
                Some(stringify_dates(stat.articles_tried)),
                Some(stringify_dates(stat.articles_failed)),
            )
        } else {
            (None, None, None)
        };
        Self {
            total_bytes: stat.total_bytes,
            month_bytes: stat.month_bytes,
            week_bytes: stat.week_bytes,
            day_bytes: stat.day_bytes,
            daily_bytes,
            articles_tried,
            articles_failed,
        }
    }
}

pub(super) fn register(registry: &mut ToolRegistry) {
    registry.register(
        ToolSpec::new(
            Call::ServersStatistics,
            "sabnzbd_get_server_statistics",
            "Get server statistics",
            "Gets server statistics and returns transfer totals for the instance and each server. Per-day figures are omitted unless days is given. The window ends on the newest day any server has figures for. On an instance idle for a week, days: 7 returns the week before it went idle.",
        )
        .narrowing(Narrowing::new(&["days"])),
        get_server_statistics,
    );
    registry.register(
        ToolSpec::new(
            Call::ServersUnblock,
            "sabnzbd_unblock_server",
            "Unblock server",
            "Unblocks a blocked server and returns an empty object on acceptance or a tool error if the instance refuses the call. The server's configuration name is the name field from sabnzbd_get_instance_config with section servers. The instance status shows the display name, which can differ and may be ignored even when the instance reports success.",
        ),
        unblock_server,
    );
}

async fn get_server_statistics(
    client: &SabnzbdClient,
    params: GetServerStatistics,
) -> Result<ProjectedServerStatistics, ToolError> {
    let statistics = client.servers().statistics().await?;
    Ok(ProjectedServerStatistics::from_core(
        statistics,
        params.days,
    ))
}

async fn unblock_server(client: &SabnzbdClient, params: UnblockServer) -> Result<(), ToolError> {
    client.servers().unblock(&params.server).await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use rmcp::ServerHandler as _;
    use rmcp::handler::server::common::schema_for_output;
    use sabnzbd_core::{Config, Credential, ServerStatistics};
    use sabnzbd_test_support::{core_call, mock_for};
    use serde_json::json;
    use wiremock::{MockServer, ResponseTemplate};

    use crate::tools::schema::close_object_schemas;
    use crate::tools::test_support::{
        TEST_API_KEY, assert_no_requests, call_error, call_tool, mount_capture, structured,
        tools_at, tools_for,
    };

    const STATS: &str = "sabnzbd_get_server_statistics";
    const UNBLOCK: &str = "sabnzbd_unblock_server";
    const STATS_CAPTURE: &str = "50-status/08-server-stats.json";

    #[test]
    fn statistics_schema_only_relaxes_core_daily_map_requirements() {
        let tools = tools_at(Config::default().base_url, 65_536);
        let tool = tools.get_tool(STATS).unwrap();
        assert!(tool.output_schema.is_none());
        let mut core = json!(schema_for_output::<ServerStatistics>());
        close_object_schemas(&mut core);
        let required = core["$defs"]["ServerStatistic"]["required"]
            .as_array_mut()
            .unwrap();
        let original_count = required.len();
        required.retain(|field| {
            !["daily_bytes", "articles_tried", "articles_failed"]
                .iter()
                .any(|key| field == *key)
        });
        assert_eq!(original_count - required.len(), 3);
        let mut mcp_output = json!(schema_for_output::<super::ProjectedServerStatistics>());
        close_object_schemas(&mut mcp_output);
        assert_eq!(mcp_output, core);
        assert_eq!(tool.input_schema["properties"]["days"]["minimum"], 1);
    }

    #[tokio::test]
    async fn captured_statistics_omit_daily_maps_by_default_and_keep_the_last_recorded_day() {
        let server = MockServer::start().await;
        mount_capture(
            &server,
            core_call!(c, c.servers().statistics()),
            STATS_CAPTURE,
            2,
        )
        .await;
        let tools = tools_for(&server);

        let summary = structured(call_tool(&tools, STATS, json!({})).await);
        let mut daily = structured(call_tool(&tools, STATS, json!({"days":1})).await);
        for (name, bytes, tried, failed) in
            [("fakenews", 3_725_147, 106, 22), ("deadnews", 0, 0, 0)]
        {
            let stats = daily["servers"][name].as_object_mut().unwrap();
            for (key, expected) in [
                ("daily_bytes", json!(bytes)),
                ("articles_tried", json!(tried)),
                ("articles_failed", json!(failed)),
            ] {
                assert_eq!(stats.remove(key), Some(json!({"2026-11-22":expected})));
            }
        }
        assert_eq!(summary, daily);
    }

    #[tokio::test]
    async fn statistics_keep_periods_distinct_and_share_one_calendar_window() {
        // Hand-written in the shape of 50-status/08-server-stats.json. The capture
        // repeats period totals and has only one day, so it cannot detect a swap or a cutoff error.
        let reply = json!({
            "total": 100, "month": 80, "week": 50, "day": 20,
            "servers": {
                "older": {
                    "total": 40, "month": 30, "week": 20, "day": 10,
                    "daily": {"2025-01-30": 6, "2025-01-31": 12},
                    "articles_tried": {"2025-01-30": 2, "2025-01-31": 5},
                    "articles_success": {"2025-01-30": 1, "2025-01-31": 3}
                },
                "newer": {
                    "total": 60, "month": 45, "week": 25, "day": 15,
                    "daily": {"2025-01-30": 8, "2025-02-01": 16},
                    "articles_tried": {"2025-01-30": 4, "2025-02-01": 8},
                    "articles_success": {"2025-01-30": 3, "2025-02-02": 5}
                }
            }
        });
        let server = MockServer::start().await;
        mock_for(
            &server,
            Credential::api_key(TEST_API_KEY),
            ResponseTemplate::new(200).set_body_json(reply),
            core_call!(c, c.servers().statistics()),
        )
        .await
        .unwrap()
        .expect(1)
        .mount(&server)
        .await;
        let result = structured(call_tool(&tools_for(&server), STATS, json!({"days":3})).await);
        assert_eq!(
            result,
            json!({
                "total_bytes": 100, "month_bytes": 80, "week_bytes": 50, "day_bytes": 20,
                "servers": {
                    "older": {
                        "total_bytes": 40, "month_bytes": 30, "week_bytes": 20, "day_bytes": 10,
                        "daily_bytes": {"2025-01-31": 12},
                        "articles_tried": {"2025-01-31": 5},
                        "articles_failed": {"2025-01-31": 3}
                    },
                    "newer": {
                        "total_bytes": 60, "month_bytes": 45, "week_bytes": 25, "day_bytes": 15,
                        "daily_bytes": {"2025-02-01": 16},
                        "articles_tried": {"2025-02-01": 8},
                        "articles_failed": {"2025-02-02": 5}
                    }
                }
            })
        );
    }

    #[tokio::test]
    async fn server_tools_reject_invalid_arguments_locally() {
        let server = MockServer::start().await;
        let tools = tools_for(&server);
        for (tool, arguments, expected) in [
            (
                UNBLOCK,
                json!({"server":" \t "}),
                "server: expected nonblank text",
            ),
            (STATS, json!({"days":0}), "nonzero"),
        ] {
            let message = call_error(&tools, tool, arguments).await;
            assert!(message.contains(expected), "{tool}: {message}");
        }
        assert_no_requests(&server).await;
    }
}
