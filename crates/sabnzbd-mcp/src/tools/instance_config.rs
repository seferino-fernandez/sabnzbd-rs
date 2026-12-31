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
    /// A setting name, or a server, category, RSS feed, sorter or indexer name in the selected section. Reading that section with `sabnzbd_get_instance_config` lists its names. Omitted, the whole section is returned. A blank name is refused.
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
    use sabnzbd_core::{Config, InstanceConfig};
    use serde_json::json;
    use wiremock::MockServer;

    use crate::tools::schema::close_object_schemas;
    use crate::tools::test_support::{
        assert_no_requests, call_error, run_tool, structured, tools_at, tools_for,
    };

    const CONFIG: &str = "sabnzbd_get_instance_config";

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
        assert_eq!(sections.len(), 15);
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
        let reply = r#"{"config":{
            "misc":{"api_key":"the-key","nzb_key":"the-nzb-key","email_pwd":"****"},
            "logging":{},"ncenter":{},"acenter":{},"ntfosd":{},"prowl":{},"pushover":{},
            "pushbullet":{},"apprise":{},"nscript":{},"servers":[],"categories":[],"sorters":[],
            "rss":[],"indexers":[]
        }}"#;
        let (form, result) = run_tool(CONFIG, json!({}), reply).await;
        assert_eq!(form, "mode=get_config&output=json&apikey=test-key");
        let config = structured(result);
        assert_eq!(config.as_object().unwrap().len(), 15);
        assert_eq!(
            config["misc"],
            json!({"api_key": "the-key", "nzb_key": "the-nzb-key", "email_pwd": "****"})
        );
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
