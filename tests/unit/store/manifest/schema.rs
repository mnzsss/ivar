//! Unit tests for `crate::store::manifest::schema`.
//!
//! Physically located here but compiled inside the library crate via `#[path]`
//! so `use super::*` reaches private parent items.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use serde_json::{Value, json};

use super::generate;

fn schema() -> Value {
    generate()
}

/// Navigate to the MCP `oneOf` array inside `properties.mcp.items`.
fn mcp_one_of(s: &Value) -> &[Value] {
    s.get("properties")
        .expect("schema must have properties")
        .get("mcp")
        .expect("mcp property must exist")
        .get("items")
        .expect("mcp must be an array with items")
        .get("oneOf")
        .expect("mcp items must use oneOf")
        .as_array()
        .expect("oneOf must be an array")
}

/// Find the branch in `mcp_one_of` whose `type.const` equals `transport`.
fn find_mcp_branch<'a>(s: &'a Value, transport: &str) -> &'a Value {
    mcp_one_of(s)
        .iter()
        .find(|b| {
            b.get("properties")
                .and_then(|p| p.get("type"))
                .and_then(|t| t.get("const"))
                .and_then(|c| c.as_str())
                == Some(transport)
        })
        .unwrap_or_else(|| panic!("must have a `{transport}` branch"))
}

/// Follow a `$ref` from the root schema, returning the referenced definition.
fn follow_ref<'a>(root: &'a Value, val: &'a Value) -> &'a Value {
    match val.get("$ref").and_then(Value::as_str) {
        Some(ref_path) if ref_path.starts_with("#/") => root
            .pointer(&ref_path[1..])
            .unwrap_or_else(|| panic!("unresolved $ref: {ref_path}")),
        _ => val,
    }
}

// -- draft and metadata ---------------------------------------------------

#[test]
fn schema_is_draft_2020_12() {
    let s = schema();
    assert_eq!(
        s.get("$schema").and_then(Value::as_str),
        Some("https://json-schema.org/draft/2020-12/schema"),
        "must declare JSON Schema draft 2020-12"
    );
}

#[test]
fn schema_has_id_and_title() {
    let s = schema();
    assert_eq!(
        s.get("$id").and_then(Value::as_str),
        Some("https://ivar.run/schema/6.json"),
        "$id must match the canonical URL for the version this document pins"
    );
    assert_eq!(
        s.get("title").and_then(Value::as_str),
        Some("ivar.json"),
        "title must be the file name"
    );
    // An editor resolves the document by `$id` and validates the file's
    // `$schema` line against the `const`. When those two disagree, a correct
    // manifest is reported as wrong on the line that points at this document.
    assert_eq!(
        s.get("$id"),
        s.pointer("/properties/$schema/const"),
        "the document must be served under the name it tells files to use"
    );
    assert_eq!(
        s.pointer("/properties/version/const")
            .and_then(Value::as_u64),
        Some(6),
        "the URL's version segment and the pinned version must be the same version"
    );
}

// -- top-level properties -------------------------------------------------

#[test]
fn schema_describes_all_top_level_properties() {
    let s = schema();
    let props = s.get("properties").expect("must have properties");
    for key in [
        "$schema",
        "version",
        "name",
        "providers",
        "repos",
        "integration",
        "mcp",
    ] {
        assert!(
            props.get(key).is_some(),
            "top-level property `{key}` must be described"
        );
    }
}

#[test]
fn required_top_level_fields_are_declared() {
    let s = schema();
    let required = s
        .get("required")
        .and_then(Value::as_array)
        .expect("must have required array");
    let required: Vec<&str> = required.iter().filter_map(Value::as_str).collect();
    for key in ["version", "name", "providers", "repos", "integration"] {
        assert!(
            required.contains(&key),
            "`{key}` must be in the top-level required list, got: {required:?}"
        );
    }
}

#[test]
fn skills_and_mcp_are_optional() {
    let s = schema();
    let required = s
        .get("required")
        .and_then(Value::as_array)
        .expect("must have required array");
    let required: Vec<&str> = required.iter().filter_map(Value::as_str).collect();
    assert!(!required.contains(&"skills"), "skills must not be required");
    assert!(!required.contains(&"mcp"), "mcp must not be required");
}

// -- closed objects -------------------------------------------------------

#[test]
fn root_object_is_closed() {
    let s = schema();
    assert_eq!(
        s.get("additionalProperties"),
        Some(&json!(false)),
        "root must be closed"
    );
}

#[test]
fn all_object_types_in_defs_are_closed() {
    let s = schema();
    let defs = s
        .get("$defs")
        .expect("schema must have $defs from schemars derivation");
    for (name, def) in defs.as_object().expect("$defs must be an object") {
        if def.get("type").and_then(Value::as_str) == Some("object") {
            assert_eq!(
                def.get("additionalProperties"),
                Some(&json!(false)),
                "$defs.{name} must be a closed object (additionalProperties: false)"
            );
        }
    }
}

// -- provider and integration enums --------------------------------------

/// The published enum is every variant `Provider::SELECTABLE` carries, not a subset.
/// Asserting membership of a few literals is what let `omp` ship missing:
/// the schema rejected a provider `Provider::from_str` accepts.
#[test]
fn provider_enum_is_exactly_every_supported_provider() {
    let s = schema();
    let defs = s.get("$defs").expect("must have $defs");
    let provider = defs.get("Provider").expect("must have Provider in $defs");

    let published: Vec<&str> = provider
        .get("enum")
        .and_then(Value::as_array)
        .map(|arr| arr.iter().filter_map(Value::as_str).collect())
        .unwrap_or_default();

    let supported: Vec<&str> = crate::domain::provider::Provider::SELECTABLE
        .iter()
        .map(|provider| provider.id())
        .collect();

    assert_eq!(
        published, supported,
        "the published enum must be every provider the binary accepts"
    );
}

#[test]
fn integration_via_enum_values() {
    let s = schema();
    let defs = s.get("$defs").expect("must have $defs");
    let via = defs
        .get("IntegrationVia")
        .expect("must have IntegrationVia in $defs");

    let variants: Vec<&str> = via
        .get("oneOf")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(|v| v.get("const").and_then(Value::as_str))
                .collect()
        })
        .unwrap_or_default();

    assert!(variants.contains(&"pr"), "must include pr");
    assert!(variants.contains(&"local"), "must include local");
}

#[test]
fn integration_strategy_enum_values() {
    let s = schema();
    let defs = s.get("$defs").expect("must have $defs");
    let strategy = defs
        .get("IntegrationStrategy")
        .expect("must have IntegrationStrategy in $defs");

    let variants: Vec<&str> = strategy
        .get("oneOf")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(|v| v.get("const").and_then(Value::as_str))
                .collect()
        })
        .unwrap_or_default();

    assert!(variants.contains(&"squash"), "must include squash");
    assert!(variants.contains(&"merge"), "must include merge");
    assert!(variants.contains(&"rebase"), "must include rebase");
}

// -- name and branch constraints ------------------------------------------

#[test]
fn hall_name_is_a_string() {
    let s = schema();
    let props = s.get("properties").unwrap();
    let name = props.get("name").unwrap();
    assert_eq!(
        name.get("type").and_then(Value::as_str),
        Some("string"),
        "name must be a string"
    );
}

#[test]
fn repo_default_branch_is_a_string() {
    let s = schema();
    let defs = s.get("$defs").expect("must have $defs");
    let repo = defs.get("Repo").expect("must have Repo in $defs");
    let default_branch = repo.get("properties").unwrap().get("default_branch");
    assert!(
        default_branch.is_some(),
        "repo items must have default_branch"
    );
    let resolved = follow_ref(&s, default_branch.unwrap());
    assert_eq!(
        resolved.get("type").and_then(Value::as_str),
        Some("string"),
        "default_branch must be a string"
    );
}

// -- repo checks ----------------------------------------------------------

#[test]
fn repo_has_checks_array() {
    let s = schema();
    let defs = s.get("$defs").expect("must have $defs");
    let repo = defs.get("Repo").expect("must have Repo in $defs");
    let checks = repo.get("properties").unwrap().get("checks");
    assert!(checks.is_some(), "repo items must have checks");
    let resolved = follow_ref(&s, checks.unwrap());
    assert_eq!(
        resolved.get("type").and_then(Value::as_str),
        Some("array"),
        "checks must be an array"
    );
}

// -- OAuth reference fields -----------------------------------------------

#[test]
fn mcp_oauth_has_reference_fields() {
    let s = schema();

    for branch in mcp_one_of(&s) {
        if let Some(props) = branch.get("properties")
            && let Some(oauth) = props.get("oauth")
        {
            let resolved = follow_ref(&s, oauth);
            let oauth_props = resolved.get("properties").unwrap();
            assert!(
                oauth_props.get("client_id").is_some(),
                "oauth must have client_id"
            );
            assert!(
                oauth_props.get("client_secret_env").is_some(),
                "oauth must have client_secret_env"
            );
        }
    }
}

// -- descriptions and examples --------------------------------------------

#[test]
fn schema_has_description() {
    let s = schema();
    assert!(
        s.get("description").and_then(Value::as_str).is_some(),
        "root schema must have a description"
    );
}

/// Walk every `properties` map in the whole document — root and every
/// `$defs` entry — and assert each property has a non-empty `description`.
/// Pure `$ref` nodes (properties that are only `{ "$ref": "..." }`) are
/// skipped because their description lives on the target definition.
#[test]
fn all_properties_have_descriptions() {
    let s = schema();
    let mut checked = Vec::new();

    // Collect all properties maps: root + each $defs entry.
    let mut prop_maps: Vec<(&str, &Value)> = Vec::new();
    prop_maps.push((
        "root",
        s.get("properties").expect("root must have properties"),
    ));
    if let Some(defs) = s.get("$defs").and_then(Value::as_object) {
        for (name, def) in defs {
            if let Some(props) = def.get("properties") {
                prop_maps.push((name, props));
            }
        }
    }

    for (scope, props) in prop_maps {
        if let Some(obj) = props.as_object() {
            for (key, val) in obj {
                // Pure $ref nodes are skipped — their description lives on
                // the target definition, not the referencing property.
                if val.get("$ref").is_some() && val.as_object().is_some_and(|o| o.len() == 1) {
                    continue;
                }
                let has_desc = val
                    .get("description")
                    .and_then(Value::as_str)
                    .is_some_and(|d| !d.is_empty());
                assert!(
                    has_desc,
                    "{scope}.properties.{key} must have a non-empty description"
                );
                checked.push(format!("{scope}.{key}"));
            }
        }
    }
    assert!(
        !checked.is_empty(),
        "must have checked at least one property for description"
    );
}

// -- MCP oneOf: http and local branches -----------------------------------

#[test]
fn mcp_is_one_of_two_branches() {
    let s = schema();
    let branches = mcp_one_of(&s);
    assert_eq!(branches.len(), 2, "mcp oneOf must have exactly 2 branches");
}

#[test]
fn mcp_http_branch_requires_url() {
    let s = schema();
    let http_branch = find_mcp_branch(&s, "http");

    let required: Vec<&str> = http_branch
        .get("required")
        .and_then(Value::as_array)
        .map(|arr| arr.iter().filter_map(Value::as_str).collect())
        .unwrap_or_default();
    assert!(required.contains(&"name"), "http branch must require name");
    assert!(required.contains(&"type"), "http branch must require type");
    assert!(required.contains(&"url"), "http branch must require url");
}

#[test]
fn mcp_http_branch_forbids_command_args_env_by_absence() {
    let s = schema();
    let http_branch = find_mcp_branch(&s, "http");

    // The http branch must not define command, args, or env as properties,
    // and must be a closed object (additionalProperties: false).
    let props = http_branch
        .get("properties")
        .expect("http branch must have properties");
    assert!(
        props.get("command").is_none(),
        "http branch must not have command in properties"
    );
    assert!(
        props.get("args").is_none(),
        "http branch must not have args in properties"
    );
    assert!(
        props.get("env").is_none(),
        "http branch must not have env in properties"
    );
    assert_eq!(
        http_branch.get("additionalProperties"),
        Some(&json!(false)),
        "http branch must be closed"
    );
}

#[test]
fn mcp_local_branch_requires_command() {
    let s = schema();
    let local_branch = find_mcp_branch(&s, "local");

    let required: Vec<&str> = local_branch
        .get("required")
        .and_then(Value::as_array)
        .map(|arr| arr.iter().filter_map(Value::as_str).collect())
        .unwrap_or_default();
    assert!(required.contains(&"name"), "local branch must require name");
    assert!(required.contains(&"type"), "local branch must require type");
    assert!(
        required.contains(&"command"),
        "local branch must require command"
    );
}

#[test]
fn mcp_local_branch_forbids_url_by_absence() {
    let s = schema();
    let local_branch = find_mcp_branch(&s, "local");

    // The local branch must not define url as a property,
    // and must be a closed object (additionalProperties: false).
    let props = local_branch
        .get("properties")
        .expect("local branch must have properties");
    assert!(
        props.get("url").is_none(),
        "local branch must not have url in properties"
    );
    assert_eq!(
        local_branch.get("additionalProperties"),
        Some(&json!(false)),
        "local branch must be closed"
    );
}

// -- MCP branches are closed objects --------------------------------------

#[test]
fn mcp_branches_are_closed_objects() {
    let s = schema();
    for branch in mcp_one_of(&s) {
        assert_eq!(
            branch.get("additionalProperties"),
            Some(&json!(false)),
            "MCP branch must be a closed object"
        );
    }
}

// -- MCP type-schema binding -----------------------------------------------

/// Fails if a field is added to or removed from `McpServerDef` without
/// the oneOf branches being updated. Obtains the derived property key set
/// directly from `schemars::schema_for!(McpServerDef)` (before the
/// override) and asserts it equals the union of the http and local branch
/// property keys.
#[test]
fn mcp_branches_cover_derived_mcp_server_def_fields() {
    let derived = schemars::schema_for!(crate::domain::mcp::McpServerDef);
    let derived_schema =
        serde_json::to_value(&derived).expect("McpServerDef schema must serialize");
    let derived_props = derived_schema
        .get("properties")
        .expect("McpServerDef must have properties");
    let mut derived_keys: Vec<String> =
        derived_props.as_object().unwrap().keys().cloned().collect();
    derived_keys.sort();

    let s = schema();
    let branches = mcp_one_of(&s);
    let mut branch_keys: Vec<String> = Vec::new();
    for branch in branches {
        if let Some(props) = branch.get("properties") {
            for key in props.as_object().unwrap().keys() {
                if !branch_keys.contains(key) {
                    branch_keys.push(key.clone());
                }
            }
        }
    }
    branch_keys.sort();

    assert_eq!(
        derived_keys, branch_keys,
        "MCP oneOf branches must cover exactly the fields of McpServerDef \
         (including the serde rename of type_ to type). \
         Derived keys: {derived_keys:?}, branch keys: {branch_keys:?}. \
         If a field was added to or removed from McpServerDef in \
         src/domain/mcp.rs, update the oneOf branches in \
         src/store/manifest/schema.rs"
    );
}

// -- Structural validation of representative values -----------------------

#[test]
fn accepted_http_mcp_value_structurally() {
    let s = schema();
    let http_branch = find_mcp_branch(&s, "http");

    let props = http_branch.get("properties").unwrap();
    assert!(props.get("name").is_some(), "http must have name");
    assert!(props.get("type").is_some(), "http must have type");
    assert!(props.get("url").is_some(), "http must have url");
    assert!(props.get("oauth").is_some(), "http must have oauth");
}

#[test]
fn the_http_branch_declares_auth_as_an_oauth_enum() {
    let s = schema();
    let http_branch = find_mcp_branch(&s, "http");

    let auth = http_branch.pointer("/properties/auth").unwrap();
    assert_eq!(auth.get("enum"), Some(&json!(["oauth"])));
    assert!(
        s.pointer("/$defs/McpAuth").is_none(),
        "the inlined `auth` must not leave a dead McpAuth definition"
    );
}

#[test]
fn accepted_local_mcp_value_structurally() {
    let s = schema();
    let local_branch = find_mcp_branch(&s, "local");

    let props = local_branch.get("properties").unwrap();
    assert!(props.get("name").is_some(), "local must have name");
    assert!(props.get("type").is_some(), "local must have type");
    assert!(props.get("command").is_some(), "local must have command");
    assert!(props.get("args").is_some(), "local must have args");
    assert!(props.get("oauth").is_some(), "local must have oauth");
}

#[test]
fn rejected_stdio_is_not_in_mcp_one_of() {
    let s = schema();
    let has_stdio = mcp_one_of(&s).iter().any(|b| {
        b.get("properties")
            .and_then(|p| p.get("type"))
            .and_then(|t| t.get("const"))
            .and_then(|c| c.as_str())
            == Some("stdio")
    });
    assert!(!has_stdio, "stdio must not appear as a valid MCP transport");
}

#[test]
fn rejected_sse_is_not_in_mcp_one_of() {
    let s = schema();
    let has_sse = mcp_one_of(&s).iter().any(|b| {
        b.get("properties")
            .and_then(|p| p.get("type"))
            .and_then(|t| t.get("const"))
            .and_then(|c| c.as_str())
            == Some("sse")
    });
    assert!(!has_sse, "sse must not appear as a valid MCP transport");
}

// -- Version constraint ---------------------------------------------------

#[test]
fn version_is_const_current_version() {
    let s = schema();
    let version = s.get("properties").unwrap().get("version").unwrap();
    assert_eq!(
        version.get("const").and_then(Value::as_i64),
        Some(super::super::model::CURRENT_VERSION as i64),
        "version must be const CURRENT_VERSION"
    );
}

// -- Type-schema binding (schemars derivation) ----------------------------

/// Proves the binding between Rust types and the schema.
/// If a field is added to Manifest or any reachable type, schemars will
/// include it in the schema_for!(Manifest) output, which changes generate(),
/// which changes the artifact. The drift gate test will fail if the artifact
/// isn't regenerated.
///
/// Note: `McpServerDef` is deliberately excluded — it is removed from
/// `$defs` in `generate()` because the MCP override replaces it with
/// hand-built oneOf branches. The MCP binding test below covers that
/// relationship instead.
#[test]
fn schema_defs_cover_manifest_reachable_types() {
    let s = schema();
    let defs = s
        .get("$defs")
        .expect("schema must have $defs from schemars derivation");
    for type_name in [
        "Providers",
        "Provider",
        "Repo",
        "IntegrationPolicy",
        "IntegrationVia",
        "IntegrationStrategy",
        "McpOauth",
    ] {
        assert!(
            defs.get(type_name).is_some(),
            "$defs must contain {type_name} — if this fails, the type was \
             removed from the reachable set or schemars changed its $defs key"
        );
    }
}

// -- Task 5: drift gate and package inclusion ------------------------------

/// The version the generated document pins — the same number its filename
/// and its `$id` carry. Read out of the document rather than imported from
/// `CURRENT_VERSION`, which is `pub(super)` and should stay that way.
fn schema_artifact_version() -> u64 {
    generate()
        .pointer("/properties/version/const")
        .and_then(Value::as_u64)
        .expect("generated schema must pin a version")
}

fn schema_artifact_relative_path() -> String {
    format!("schema/{}.json", schema_artifact_version())
}

fn schema_artifact_path() -> std::path::PathBuf {
    let manifest_dir = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    manifest_dir.join(schema_artifact_relative_path())
}

#[test]
fn schema_artifact_matches_model() {
    let mut generated = serde_json::to_string_pretty(&generate())
        .expect("generate() must produce serializable JSON");
    generated.push('\n');
    let path = schema_artifact_path();
    let expected = std::fs::read_to_string(&path)
        .unwrap_or_else(|e| panic!("cannot read {}: {e}", path.display()));
    assert_eq!(
        generated,
        expected,
        "generated schema must exactly match the checked-in {} \
         (run `cargo run --example generate-manifest-schema` to update)",
        schema_artifact_relative_path()
    );
}

#[test]
fn schema_artifact_is_package_included() {
    let output = std::process::Command::new("cargo")
        .args(["package", "--allow-dirty", "--list"])
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .output()
        .expect("cargo package --list must run");
    let stdout = String::from_utf8_lossy(&output.stdout);
    let expected = schema_artifact_relative_path();
    assert!(
        stdout.contains(&expected),
        "{expected} must be included in cargo package output, got:\n{stdout}"
    );
}

#[test]
fn the_schema_declares_graph_paths_as_an_optional_array_of_strings() {
    let s = schema();
    let property = &s["properties"]["graph"];
    let referenced = property["anyOf"]
        .as_array()
        .and_then(|branches| branches.iter().find(|b| b.get("$ref").is_some()))
        .unwrap_or(property);
    let graph = follow_ref(&s, referenced);
    let paths = &graph["properties"]["paths"];
    assert_eq!(paths["type"], json!("array"), "{s}");
    assert_eq!(paths["items"]["type"], json!("string"), "{s}");
    let required = s["required"].as_array().cloned().unwrap_or_default();
    assert!(!required.iter().any(|r| r == "graph"), "{required:?}");
}

#[test]
fn the_schema_describes_profiles_and_the_per_server_tool_filter() {
    let s = schema();
    let profile = &s["$defs"]["ProfileDef"]["properties"];
    for key in ["extends", "skills", "sources", "mcp", "ivar_tools"] {
        assert!(profile.get(key).is_some(), "ProfileDef lacks `{key}`");
    }
    let selection = &s["$defs"]["Selection"]["oneOf"];
    assert_eq!(selection.as_array().map(Vec::len), Some(2));
    for branch in [
        "/properties/mcp/items/oneOf/0",
        "/properties/mcp/items/oneOf/1",
    ] {
        assert_eq!(
            s.pointer(&format!("{branch}/properties/tools/$ref")),
            Some(&json!("#/$defs/Selection")),
            "{branch}"
        );
    }
    assert!(
        s.pointer("/$defs/ContextSettings/properties/profiles")
            .is_some()
    );
    assert!(
        s.pointer("/$defs/ContextSettings/properties/default_profile")
            .is_some()
    );
}
