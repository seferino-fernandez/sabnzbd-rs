//! Read the configuration stored by the instance.

use sabnzbd_core::{Call, InstanceConfig, InstanceConfigQuery, SabnzbdClient, Section};
use schemars::JsonSchema;
use serde::Deserialize;

use super::budget::Narrowing;
use super::error::ToolError;
use super::registry::{ToolRegistry, ToolSpec};

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct GetInstanceConfig {
    /// Section to read. Omitted, every section is returned.
    #[serde(default)]
    section: Option<Section>,
    /// A setting name, or a server, category, RSS feed or sorter name in the selected section. Reading that section with `sabnzbd_get_instance_config` lists its names. Omitted, the whole section is returned. A blank name is refused.
    #[serde(default)]
    name: Option<String>,
}

pub(super) fn register(registry: &mut ToolRegistry) {
    registry.register(
        ToolSpec::new(
            Call::InstanceConfigGet,
            "sabnzbd_get_instance_config",
            "Get instance config",
            "Gets the instance config and returns the selected section or named entry, or everything without a section. This MCP server cannot change the instance config. This read gives the settings behind the folders shown by sabnzbd_get_instance_status. Reading section categories rebuilds the built-in categories if the default category was removed outside this toolkit.",
        )
        .narrowing(Narrowing::new(&["section", "name"])),
        get_instance_config,
    );
}

async fn get_instance_config(
    client: &SabnzbdClient,
    params: GetInstanceConfig,
) -> Result<InstanceConfig, ToolError> {
    let mut query = InstanceConfigQuery::new();
    if let Some(section) = params.section {
        query = query.section(section);
    }
    if let Some(name) = params.name {
        query = query.name(name);
    }
    Ok(client.instance_config().get(&query).await?)
}

#[cfg(test)]
mod tests {
    use rmcp::ServerHandler as _;
    use rmcp::handler::server::common::schema_for_output;
    use sabnzbd_core::{Config, InstanceConfig, InstanceConfigQuery};
    use sabnzbd_test_support::{capture, core_call};
    use serde_json::{Value, json};
    use wiremock::MockServer;

    use crate::tools::schema::close_object_schemas;
    use crate::tools::test_support::{
        assert_no_requests, call_error, call_tool, first_text, mount_capture, structured, tools_at,
        tools_for,
    };

    const CONFIG: &str = "sabnzbd_get_instance_config";
    const CONFIG_CAPTURE: &str = "60-config/32-get-config-after-creates.json";

    #[test]
    fn instance_config_schema_exposes_sections_and_typed_servers() {
        let tools = tools_at(Config::default().base_url, 65_536);
        let tool = tools.get_tool(CONFIG).unwrap();
        assert!(tool.output_schema.is_none());
        let mut core = json!(schema_for_output::<InstanceConfig>());
        close_object_schemas(&mut core);
        assert_eq!(core["required"], json!([]));
        let sections = core["properties"].as_object().unwrap();
        let choices = tool.input_schema["$defs"]["Section"]["enum"]
            .as_array()
            .unwrap();
        assert_eq!(sections.len(), 14);
        assert_eq!(sections.len(), choices.len());
        for choice in choices {
            assert!(sections.contains_key(choice.as_str().unwrap()));
        }

        let settings = &core["$defs"]["Settings"];
        assert_eq!(settings["type"], "object");
        assert!(settings.get("properties").is_none());
        assert!(settings["additionalProperties"].is_object());

        let server = &core["$defs"]["Server"];
        assert_eq!(
            server["properties"]["password"]["anyOf"],
            json!([{"$ref":"#/$defs/Secret"},{"type":"null"}])
        );
        assert_eq!(core["$defs"]["Secret"]["type"], "string");
        for key in ["quota", "quota_bytes", "quota_counted_from_bytes"] {
            assert!(server["properties"].get(key).is_some(), "{key}");
            assert!(!server["required"].as_array().unwrap().contains(&json!(key)));
        }
    }

    #[tokio::test]
    async fn whole_instance_config_returns_all_sections_with_secrets_as_sent() {
        let server = MockServer::start().await;
        mount_capture(
            &server,
            core_call!(c, c.instance_config().get(&InstanceConfigQuery::new())),
            CONFIG_CAPTURE,
            1,
        )
        .await;
        let result = call_tool(&tools_for(&server), CONFIG, json!({})).await;
        assert_eq!(result.content.len(), 1);
        let text: Value = serde_json::from_str(first_text(&result)).unwrap();
        let config = structured(result);
        assert_eq!(text, config);
        assert_eq!(config.as_object().unwrap().len(), 14);
        let backup = config["servers"]
            .as_array()
            .unwrap()
            .iter()
            .find(|entry| entry["name"] == "backup")
            .unwrap();
        assert_eq!(backup["password"], "**********");
        let sent: Value = serde_json::from_slice(&capture(CONFIG_CAPTURE).unwrap()).unwrap();
        for key in ["api_key", "nzb_key"] {
            assert_eq!(config["misc"][key], sent["config"]["misc"][key]);
        }
        assert_eq!(backup["quota"], "100G");
        assert_eq!(backup["quota_bytes"], 107_374_182_400_u64);
        assert_eq!(backup["quota_counted_from_bytes"], 0);
    }

    #[tokio::test]
    async fn instance_config_rejects_invalid_arguments_locally() {
        let server = MockServer::start().await;
        let tools = tools_for(&server);
        for (arguments, expected) in [
            (json!({"section":"bogus"}), "unknown variant"),
            (json!({"name":"port"}), "a name requires a section"),
        ] {
            let message = call_error(&tools, CONFIG, arguments).await;
            assert!(message.contains(expected), "{message}");
        }
        assert_no_requests(&server).await;
    }
}
