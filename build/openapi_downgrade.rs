//! OpenAPI 3.1 → 3.0 downgrade for the vendored immich spec.
//!
//! Immich v4 publishes its OpenAPI spec as 3.1, which the `openapiv3` crate
//! (and therefore progenitor, used by `build.rs`) cannot parse. This module
//! down-converts the 3.1 constructs the immich spec actually uses.
//!
//! It is compiled into two crates via `#[path]`: the build script
//! (`build.rs`) and an integration test (`tests/openapi_downgrade.rs`), so
//! the transformation stays covered by `cargo test` — unit tests inside
//! `build.rs` itself would never run.

/// Down-convert an OpenAPI 3.1 document to 3.0, in place.
///
/// Immich v4 moved its spec to OpenAPI 3.1, which `openapiv3` (and therefore
/// progenitor) cannot parse. The immich spec only uses a few 3.1 constructs
/// that lack a direct 3.0 counterpart, all handled here:
///
/// * the root `"openapi"` version string,
/// * `"type": [T, "null"]` unions, rewritten to `"type": T` plus
///   `"nullable": true`,
/// * `{"type": "null"}` members inside `anyOf`/`oneOf`, collapsed into the
///   `"nullable": true` flag (a single remaining member becomes `allOf`,
///   the shape immich's 3.0 spec used for nullable `$ref`s),
/// * numeric `exclusiveMinimum`/`exclusiveMaximum`, rewritten to the 3.0
///   boolean modifiers (`"minimum": N` plus `"exclusiveMinimum": true`).
///
/// Anything without a lossless 3.0 equivalent (e.g. genuine multi-type
/// unions, bare null-typed schemas) is a hard error rather than a silent
/// lossy conversion, so a spec update can never quietly change the generated
/// client's semantics.
pub fn downgrade_3_1_to_3_0(spec: &mut serde_json::Value) -> Result<(), String> {
    // Only the root document carries the version.
    if let Some(serde_json::Value::String(version)) = spec.get_mut("openapi")
        && version.starts_with("3.1.")
    {
        *version = "3.0.3".to_string();
    }
    downgrade_node(spec)
}

fn downgrade_node(value: &mut serde_json::Value) -> Result<(), String> {
    match value {
        serde_json::Value::Object(map) => {
            downgrade_object(map)?;
            for child in map.values_mut() {
                downgrade_node(child)?;
            }
            Ok(())
        }
        serde_json::Value::Array(items) => {
            for child in items.iter_mut() {
                downgrade_node(child)?;
            }
            Ok(())
        }
        _ => Ok(()),
    }
}

fn downgrade_object(map: &mut serde_json::Map<String, serde_json::Value>) -> Result<(), String> {
    // 3.1's second nullable idiom: a `{"type": "null"}` member inside
    // anyOf/oneOf. Drop it and set the 3.0 `nullable` flag; a single
    // remaining member moves into `allOf` (the shape immich's 3.0 spec used
    // for nullable `$ref`s), multiple members stay an `anyOf` union.
    for key in ["anyOf", "oneOf"] {
        let Some(members) = map.get(key).and_then(|v| v.as_array()).cloned() else {
            continue;
        };
        let mut kept: Vec<serde_json::Value> = Vec::new();
        let mut dropped_null = false;
        for member in &members {
            if is_null_schema(member) {
                dropped_null = true;
            } else {
                kept.push(member.clone());
            }
        }
        if !dropped_null {
            continue;
        }
        map.insert("nullable".to_string(), serde_json::Value::Bool(true));
        match kept.as_slice() {
            [] => {
                map.remove(key);
            }
            [single] => {
                map.remove(key);
                let all_of = map
                    .entry("allOf".to_string())
                    .or_insert_with(|| serde_json::Value::Array(Vec::new()));
                match all_of {
                    serde_json::Value::Array(items) => items.push(single.clone()),
                    _ => *all_of = serde_json::Value::Array(vec![single.clone()]),
                }
            }
            _ => {
                map.insert(key.to_string(), serde_json::Value::Array(kept));
            }
        }
    }

    // 3.1 replaces `nullable` with union types: `"type": [T, "null"]`.
    if let Some(types) = map.get("type").and_then(|t| t.as_array()).cloned() {
        let mut non_null: Vec<String> = Vec::new();
        let mut has_null = false;
        for entry in &types {
            match entry.as_str() {
                Some("null") => has_null = true,
                Some(t) if !non_null.iter().any(|x| x == t) => non_null.push(t.to_string()),
                Some(_) => {}
                None => return Err(format!("unsupported `type` array entry: {entry}")),
            }
        }
        match non_null.as_slice() {
            [single] => {
                map.insert(
                    "type".to_string(),
                    serde_json::Value::String(single.clone()),
                );
                if has_null {
                    map.insert("nullable".to_string(), serde_json::Value::Bool(true));
                }
            }
            [] => {
                if types.iter().all(|t| t.as_str() == Some("null")) {
                    return Err(NULL_ONLY_SCHEMA.to_string());
                }
                return Err("empty `type` array has no OpenAPI 3.0 equivalent".to_string());
            }
            many => {
                return Err(format!(
                    "multi-type union `type: {many:?}` has no OpenAPI 3.0 equivalent"
                ));
            }
        }
    }

    // 3.1 allows numeric exclusive bounds; 3.0 only the boolean modifiers
    // on minimum/maximum.
    for (exclusive_key, base_key) in [
        ("exclusiveMinimum", "minimum"),
        ("exclusiveMaximum", "maximum"),
    ] {
        if let Some(n) = map.get(exclusive_key).and_then(|v| v.as_number()) {
            if map.contains_key(base_key) {
                return Err(format!(
                    "`{exclusive_key}` is numeric while `{base_key}` is also set; \
                     OpenAPI 3.0 cannot express both"
                ));
            }
            map.insert(base_key.to_string(), serde_json::Value::Number(n.clone()));
            map.insert(exclusive_key.to_string(), serde_json::Value::Bool(true));
        }
    }

    // A null-typed schema outside any anyOf/oneOf has no 3.0 form.
    if map.get("type").and_then(|t| t.as_str()) == Some("null") {
        return Err(NULL_ONLY_SCHEMA.to_string());
    }
    Ok(())
}

const NULL_ONLY_SCHEMA: &str =
    "null-only schema (\"type\": \"null\") has no OpenAPI 3.0 equivalent";

/// A 3.1 schema that permits only `null`: `{"type": "null"}` or
/// `{"type": ["null"]}`.
fn is_null_schema(value: &serde_json::Value) -> bool {
    match value.get("type") {
        Some(serde_json::Value::String(t)) => t == "null",
        Some(serde_json::Value::Array(types)) => {
            !types.is_empty() && types.iter().all(|t| t.as_str() == Some("null"))
        }
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::downgrade_3_1_to_3_0;
    use serde_json::json;

    #[test]
    fn bumps_3_1_version_to_3_0() {
        let mut spec = json!({"openapi": "3.1.1", "info": {"title": "t"}});
        downgrade_3_1_to_3_0(&mut spec).unwrap();
        assert_eq!(spec["openapi"], json!("3.0.3"));
    }

    #[test]
    fn leaves_3_0_version_alone() {
        let mut spec = json!({"openapi": "3.0.3"});
        downgrade_3_1_to_3_0(&mut spec).unwrap();
        assert_eq!(spec["openapi"], json!("3.0.3"));
    }

    #[test]
    fn rewrites_null_unions_to_nullable() {
        let mut spec = json!({
            "components": {"schemas": {"A": {"type": ["string", "null"]}}}
        });
        downgrade_3_1_to_3_0(&mut spec).unwrap();
        assert_eq!(
            spec["components"]["schemas"]["A"],
            json!({"type": "string", "nullable": true})
        );
    }

    #[test]
    fn single_type_array_without_null_becomes_scalar() {
        let mut spec = json!({"type": ["integer"]});
        downgrade_3_1_to_3_0(&mut spec).unwrap();
        assert_eq!(spec, json!({"type": "integer"}));
    }

    #[test]
    fn converts_numeric_exclusive_bounds() {
        let mut spec = json!({"exclusiveMinimum": 0, "exclusiveMaximum": 10});
        downgrade_3_1_to_3_0(&mut spec).unwrap();
        assert_eq!(
            spec,
            json!({
                "minimum": 0,
                "exclusiveMinimum": true,
                "maximum": 10,
                "exclusiveMaximum": true
            })
        );
    }

    #[test]
    fn rejects_multi_type_unions() {
        let mut spec = json!({"type": ["string", "integer"]});
        let err = downgrade_3_1_to_3_0(&mut spec).unwrap_err();
        assert!(err.contains("multi-type"), "unexpected error: {err}");
    }

    #[test]
    fn rejects_numeric_bound_alongside_base_bound() {
        let mut spec = json!({"minimum": 1, "exclusiveMinimum": 5});
        assert!(downgrade_3_1_to_3_0(&mut spec).is_err());
    }

    #[test]
    fn collapses_anyof_null_member_into_nullable_all_of() {
        // The 3.1 idiom immich v4 uses for nullable `$ref`s.
        let mut spec = json!({
            "components": {"schemas": {"A": {
                "description": "d",
                "anyOf": [{"$ref": "#/components/schemas/B"}, {"type": "null"}]
            }}}
        });
        downgrade_3_1_to_3_0(&mut spec).unwrap();
        assert_eq!(
            spec["components"]["schemas"]["A"],
            json!({
                "description": "d",
                "allOf": [{"$ref": "#/components/schemas/B"}],
                "nullable": true
            })
        );
    }

    #[test]
    fn collapses_multi_member_anyof_into_nullable_union() {
        let mut spec = json!({
            "anyOf": [{"type": "string"}, {"type": "integer"}, {"type": "null"}]
        });
        downgrade_3_1_to_3_0(&mut spec).unwrap();
        assert_eq!(
            spec,
            json!({
                "anyOf": [{"type": "string"}, {"type": "integer"}],
                "nullable": true
            })
        );
    }

    #[test]
    fn rejects_bare_null_schema() {
        let mut spec = json!({"type": "null"});
        let err = downgrade_3_1_to_3_0(&mut spec).unwrap_err();
        assert!(err.contains("null-only"), "unexpected error: {err}");
    }

    #[test]
    fn rejects_null_only_type_array() {
        let mut spec = json!({"type": ["null"]});
        let err = downgrade_3_1_to_3_0(&mut spec).unwrap_err();
        assert!(err.contains("null-only"), "unexpected error: {err}");
    }

    #[test]
    fn downgraded_output_parses_as_openapi_3_0() {
        // A 3.1 document exercising every converted construct must parse
        // with the 3.0-only `openapiv3` model after downgrading.
        let mut spec = json!({
            "openapi": "3.1.0",
            "info": {"title": "test", "version": "1"},
            "paths": {},
            "components": {"schemas": {
                "Nullable": {
                    "type": "object",
                    "properties": {
                        "name": {"type": ["string", "null"]},
                        "count": {"type": ["integer", "null"], "exclusiveMinimum": 0},
                        "stack": {"anyOf": [{"type": "string"}, {"type": "null"}]}
                    }
                }
            }}
        });
        downgrade_3_1_to_3_0(&mut spec).unwrap();
        let parsed: openapiv3::OpenAPI =
            serde_json::from_value(spec).expect("downgraded spec must parse as OpenAPI 3.0");
        assert_eq!(parsed.openapi, "3.0.3");
    }
}
