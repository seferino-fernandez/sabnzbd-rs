//! Schema post-processing: close every object schema so MCP tool inputs reject
//! unexpected properties.

use serde_json::{Map, Value};

/// Compact generated scalar input schemas for the tool catalogue. The argument
/// descriptions already explain the IDs and choices in the caller's vocabulary.
pub(super) fn compact_input_definitions(root: &mut Map<String, Value>) {
    if let Some(properties) = root.get_mut("properties").and_then(Value::as_object_mut) {
        for property in properties.values_mut().filter_map(Value::as_object_mut) {
            if property.get("default") == Some(&Value::Null) {
                property.remove("default");
            }
        }
    }
    let Some(Value::Object(mut definitions)) = root.remove("$defs") else {
        return;
    };
    let mut string_refs = Vec::new();
    definitions.retain(|name, definition| {
        if definition.get("type").and_then(Value::as_str) == Some("string")
            && definition.as_object().is_some_and(|object| {
                object
                    .keys()
                    .all(|key| matches!(key.as_str(), "description" | "type"))
            })
        {
            string_refs.push(format!("#/$defs/{name}"));
            return false;
        }
        if let Some(variants) = definition.get("oneOf").and_then(Value::as_array)
            && definition.as_object().is_some_and(|object| {
                object
                    .keys()
                    .all(|key| matches!(key.as_str(), "description" | "oneOf"))
            })
            && let Some(values) = variants
                .iter()
                .map(string_constant)
                .collect::<Option<Vec<_>>>()
        {
            *definition = serde_json::json!({"enum": values});
        }
        true
    });
    if !definitions.is_empty() {
        root.insert("$defs".into(), Value::Object(definitions));
    }
    for reference in string_refs {
        inline_string_refs(root, &reference);
    }
}

fn string_constant(schema: &Value) -> Option<&str> {
    let object = schema.as_object()?;
    if !object
        .keys()
        .all(|key| matches!(key.as_str(), "const" | "type" | "description"))
        || object.get("type")?.as_str()? != "string"
    {
        return None;
    }
    object.get("const")?.as_str()
}

fn inline_string_refs(object: &mut Map<String, Value>, reference: &str) {
    if object.get("$ref").and_then(Value::as_str) == Some(reference) {
        object.remove("$ref");
        object.insert("type".into(), Value::String("string".into()));
    }
    for value in object.values_mut() {
        match value {
            Value::Object(child) => inline_string_refs(child, reference),
            Value::Array(items) => {
                for child in items.iter_mut().filter_map(Value::as_object_mut) {
                    inline_string_refs(child, reference);
                }
            }
            Value::Null | Value::Bool(_) | Value::Number(_) | Value::String(_) => {}
        }
    }
}

/// Recursively sets `additionalProperties: false` on every object schema node
/// within a JSON Schema value: the root, nested `properties`, `items`, and any
/// `$defs`/`definitions`. Idempotent.
pub(super) fn close_object_schemas(schema: &mut Value) {
    match schema {
        Value::Object(map) => {
            close_object_map(map);
        }
        Value::Array(items) => {
            for item in items {
                close_object_schemas(item);
            }
        }
        Value::Null | Value::Bool(_) | Value::Number(_) | Value::String(_) => {}
    }
}

/// Closes a single object schema map in place: for every object schema node it
/// sets `additionalProperties: false` and `required: []` when those keys are
/// absent, then recurses into nested values. Idempotent.
///
/// The empty `required: []` truthfully declares "no fields are required" for
/// parameterless/all-optional tools (schemars omits the key entirely when a
/// struct has no mandatory fields), satisfying scanners that require an explicit
/// `required` declaration. An existing `required` array is preserved verbatim.
pub(super) fn close_object_map(map: &mut Map<String, Value>) {
    let is_object_schema =
        map.get("type").and_then(Value::as_str) == Some("object") || map.contains_key("properties");
    if is_object_schema {
        if !map.contains_key("additionalProperties") {
            map.insert("additionalProperties".to_string(), Value::Bool(false));
        }
        if !map.contains_key("required") {
            map.insert("required".to_string(), Value::Array(Vec::new()));
        }
    }
    for (_key, value) in map.iter_mut() {
        close_object_schemas(value);
    }
}

#[cfg(test)]
mod tests {
    use super::{close_object_schemas, compact_input_definitions};
    use serde_json::json;

    #[test]
    fn closes_top_level_object() {
        let mut schema = json!({"type": "object", "properties": {"a": {"type": "string"}}});
        close_object_schemas(&mut schema);
        assert_eq!(schema["additionalProperties"], json!(false));
        assert_eq!(schema["required"], json!([]));
    }

    #[test]
    fn closes_nested_object_and_defs() {
        let mut schema = json!({
            "type": "object",
            "properties": {
                "items": {
                    "type": "array",
                    "items": {"type": "object", "properties": {"x": {"type": "number"}}}
                }
            },
            "$defs": {"Inner": {"type": "object", "properties": {"y": {"type": "string"}}}}
        });
        close_object_schemas(&mut schema);
        assert_eq!(schema["additionalProperties"], json!(false));
        assert_eq!(schema["required"], json!([]));
        assert_eq!(
            schema["properties"]["items"]["items"]["additionalProperties"],
            json!(false)
        );
        assert_eq!(
            schema["properties"]["items"]["items"]["required"],
            json!([])
        );
        assert_eq!(
            schema["$defs"]["Inner"]["additionalProperties"],
            json!(false)
        );
        assert_eq!(schema["$defs"]["Inner"]["required"], json!([]));
    }

    #[test]
    fn closes_empty_no_arg_object() {
        let mut schema = json!({"type": "object", "properties": {}});
        close_object_schemas(&mut schema);
        assert_eq!(schema["additionalProperties"], json!(false));
        assert_eq!(schema["required"], json!([]));
    }

    #[test]
    fn inserts_empty_required_when_absent() {
        // An object schema with no `required` key gets an explicit `required: []`.
        let mut schema = json!({"type": "object", "properties": {"a": {"type": "string"}}});
        assert!(schema.get("required").is_none());
        close_object_schemas(&mut schema);
        assert_eq!(schema["required"], json!([]));
    }

    #[test]
    fn preserves_existing_non_empty_required() {
        // A populated `required` (e.g. from schemars for a mandatory field) must
        // be preserved verbatim, never overwritten or emptied.
        let mut schema = json!({
            "type": "object",
            "properties": {"id": {"type": "string"}},
            "required": ["id"]
        });
        close_object_schemas(&mut schema);
        assert_eq!(schema["required"], json!(["id"]));
        assert_eq!(schema["additionalProperties"], json!(false));
    }

    #[test]
    fn preserves_existing_additional_properties() {
        let mut schema = json!({"type": "object", "additionalProperties": true});
        close_object_schemas(&mut schema);
        assert_eq!(schema["additionalProperties"], json!(true));
    }

    #[test]
    fn compacts_null_defaults_string_refs_and_string_enums() {
        let mut root = json!({
            "type": "object",
            "properties": {
                "job_id": {
                    "description": "Queue job ID.",
                    "default": null,
                    "anyOf": [{"$ref": "#/$defs/JobId"}, {"type": "null"}]
                },
                "priority": {
                    "description": "Priority.",
                    "$ref": "#/$defs/Priority"
                },
                "constrained": {
                    "$ref": "#/$defs/NonBlank"
                }
            },
            "$defs": {
                "JobId": {"type": "string", "description": "Opaque ID."},
                "NonBlank": {"type": "string", "minLength": 1},
                "Priority": {
                    "description": "Job priority.",
                    "oneOf": [
                        {"type": "string", "const": "low", "description": "Low."},
                        {"type": "string", "const": "high", "description": "High."}
                    ]
                }
            }
        })
        .as_object()
        .unwrap()
        .clone();

        compact_input_definitions(&mut root);

        assert!(root["properties"]["job_id"].get("default").is_none());
        assert_eq!(
            root["properties"]["job_id"]["anyOf"],
            json!([{"type": "string"}, {"type": "null"}])
        );
        assert!(root["$defs"].get("JobId").is_none());
        assert_eq!(
            root["$defs"]["NonBlank"],
            json!({"type": "string", "minLength": 1})
        );
        assert_eq!(root["$defs"]["Priority"], json!({"enum": ["low", "high"]}));
    }
}
