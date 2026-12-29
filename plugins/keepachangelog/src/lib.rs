//! Cutver `changelog.v1` plugin emitting Keep a Changelog 1.1.0 format.
//!
//! Pure and forge-agnostic: no network, filesystem, or environment access.

pub mod render;

use cutver_pdk::{
    Capability, ChangelogRenderRequest, ChangelogRenderResponse, PROTOCOL_VERSION,
    PluginInvocation, PluginOperation,
};
#[cfg(target_arch = "wasm32")]
use extism_pdk::{FnResult, plugin_fn};
use thiserror::Error;

/// Errors surfaced while handling a `keepachangelog` invocation.
#[derive(Debug, Error)]
pub enum PluginError {
    #[error("invalid invocation envelope: {0}")]
    Envelope(#[source] serde_json::Error),
    #[error("unsupported protocol `{received}`: expected `{expected}`")]
    UnsupportedProtocol { received: String, expected: String },
    #[error("unsupported capability `{capability}`")]
    UnsupportedCapability { capability: String },
    #[error("unsupported operation `{operation}`")]
    UnsupportedOperation { operation: String },
    #[error("invalid payload for operation `{operation}`: {source}")]
    Payload {
        operation: String,
        #[source]
        source: serde_json::Error,
    },
    #[error("failed to encode response: {0}")]
    Response(#[source] serde_json::Error),
}

/// Target-independent invocation entrypoint for host unit and integration tests.
pub fn invoke_with(input: &str) -> Result<String, PluginError> {
    let invocation: PluginInvocation =
        serde_json::from_str(input).map_err(PluginError::Envelope)?;

    if invocation.protocol != PROTOCOL_VERSION {
        return Err(PluginError::UnsupportedProtocol {
            received: invocation.protocol,
            expected: PROTOCOL_VERSION.to_string(),
        });
    }

    if invocation.capability != Capability::ChangelogV1 {
        return Err(PluginError::UnsupportedCapability {
            capability: invocation.capability.as_str().to_string(),
        });
    }

    if invocation.operation != PluginOperation::Render {
        return Err(PluginError::UnsupportedOperation {
            operation: invocation.operation.as_str().to_string(),
        });
    }

    let req: ChangelogRenderRequest =
        serde_json::from_value(invocation.payload).map_err(|source| PluginError::Payload {
            operation: "render".to_string(),
            source,
        })?;

    let body = render::render_body(&req);
    encode_protocol_response(&ChangelogRenderResponse { body })
}

fn encode_protocol_response<T: serde::Serialize>(value: &T) -> Result<String, PluginError> {
    let mut encoded = serde_json::to_value(value).map_err(PluginError::Response)?;
    if let Some(map) = encoded.as_object_mut() {
        map.insert(
            "protocol".to_string(),
            serde_json::Value::String(PROTOCOL_VERSION.to_string()),
        );
    }
    serde_json::to_string(&encoded).map_err(PluginError::Response)
}

/// Exported Extism entrypoint for `wasm32-wasip1`.
#[cfg(target_arch = "wasm32")]
#[plugin_fn]
pub fn invoke(input: String) -> FnResult<String> {
    invoke_with(&input).map_err(Into::into)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn commit(
        sha: &str,
        message: &str,
        kind: Option<&str>,
        scope: Option<&str>,
        pr: Option<&str>,
        is_breaking: bool,
    ) -> serde_json::Value {
        serde_json::json!({
            "sha": sha,
            "message": message,
            "type": kind,
            "scope": scope,
            "pr_number": pr,
            "is_breaking": is_breaking,
        })
    }

    #[test]
    fn renders_all_six_sections_in_canonical_order_and_filters_maintenance() {
        let input = serde_json::json!({
            "protocol": "1",
            "capability": "changelog.v1",
            "operation": "render",
            "payload": {
                "root_dir": ".",
                "version": "1.2.0",
                "tag_name": "v1.2.0",
                "release_date": "2026-12-29",
                "compare_url": "https://gitlab.com/org/repo/-/compare/v1.1.0...v1.2.0",
                "commits": [
                    commit("1111111abc", "fix(security): harden token check", Some("fix"), Some("security"), Some("!9"), false),
                    commit("2222222abc", "feat(api)!: drop v1 route", Some("feat"), Some("api"), Some("#42"), true),
                    commit("3333333abc", "perf: speed up parser", Some("perf"), None, None, false),
                    commit("4444444abc", "deprecate: old flag", Some("deprecate"), None, None, false),
                    commit("5555555abc", "revert: remove broken cache", Some("revert"), None, None, false),
                    commit("6666666abc", "fix: handle empty file", Some("fix"), None, None, false),
                    commit("7777777abc", "chore: bump dev dep", Some("chore"), None, None, false)
                ]
            }
        })
        .to_string();

        let out = invoke_with(&input).unwrap();
        let val: serde_json::Value = serde_json::from_str(&out).unwrap();
        assert_eq!(val["protocol"], "1");
        let body = val["body"].as_str().unwrap();

        let expected = "\
### Added

- **BREAKING**: **api**: drop v1 route (2222222) (#42)

### Changed

- speed up parser (3333333)

### Deprecated

- old flag (4444444)

### Removed

- remove broken cache (5555555)

### Fixed

- handle empty file (6666666)

### Security

- **security**: harden token check (1111111) (!9)

[Compare changes](https://gitlab.com/org/repo/-/compare/v1.1.0...v1.2.0)";

        assert_eq!(body, expected);
        assert!(!body.contains("bump dev dep"));
    }

    #[test]
    fn falls_back_to_changed_when_all_commits_are_untyped_and_handles_empty() {
        let untyped = serde_json::json!({
            "protocol": "1",
            "capability": "changelog.v1",
            "operation": "render",
            "payload": {
                "root_dir": ".",
                "version": "1.0.1",
                "tag_name": "v1.0.1",
                "release_date": "2026-12-29",
                "commits": [
                    commit("aaaaaaa1", "Update README wording", None, None, None, false)
                ]
            }
        })
        .to_string();
        let out = invoke_with(&untyped).unwrap();
        let val: serde_json::Value = serde_json::from_str(&out).unwrap();
        assert_eq!(
            val["body"],
            "### Changed\n\n- Update README wording (aaaaaaa)"
        );

        let empty = serde_json::json!({
            "protocol": "1",
            "capability": "changelog.v1",
            "operation": "render",
            "payload": {
                "root_dir": ".",
                "version": "1.0.2",
                "tag_name": "v1.0.2",
                "release_date": "2026-12-29",
                "commits": []
            }
        })
        .to_string();
        let out2 = invoke_with(&empty).unwrap();
        let val2: serde_json::Value = serde_json::from_str(&out2).unwrap();
        assert_eq!(val2["body"], "");
    }

    #[test]
    fn rejects_wrong_protocol_capability_and_operation() {
        let bad_proto = serde_json::json!({
            "protocol": "9",
            "capability": "changelog.v1",
            "operation": "render",
            "payload": {}
        })
        .to_string();
        assert!(matches!(
            invoke_with(&bad_proto).unwrap_err(),
            PluginError::UnsupportedProtocol { .. }
        ));
        let bad_cap = serde_json::json!({
            "protocol": "1",
            "capability": "manifest.v1",
            "operation": "render",
            "payload": {}
        })
        .to_string();
        assert!(matches!(
            invoke_with(&bad_cap).unwrap_err(),
            PluginError::UnsupportedCapability { .. }
        ));
        let bad_op = serde_json::json!({
            "protocol": "1",
            "capability": "changelog.v1",
            "operation": "read",
            "payload": {}
        })
        .to_string();
        assert!(matches!(
            invoke_with(&bad_op).unwrap_err(),
            PluginError::UnsupportedOperation { .. }
        ));
    }
}
