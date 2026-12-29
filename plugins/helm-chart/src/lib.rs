//! Cutver `manifest.v1` plugin for Helm `Chart.yaml`.
//!
//! Reads and surgically updates top-level `version` and optionally synchronizes
//! `appVersion` according to `HELM_CHART_SYNC_APP_VERSION` (`match`, `always`,
//! or `never`).

pub mod chart;

use chart::SyncAppVersion;
use cutver_pdk::{
    Capability, ManifestReadRequest, ManifestReadResponse, ManifestWriteRequest,
    ManifestWriteResponse, PROTOCOL_VERSION, PluginInvocation, PluginOperation,
};
#[cfg(target_arch = "wasm32")]
use extism_pdk::{FnResult, plugin_fn};
use thiserror::Error;

/// Errors surfaced while handling a `helm-chart` invocation.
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
    #[error("invalid configuration for `{key}` (`{value}`): expected {expected}")]
    InvalidConfig {
        key: &'static str,
        value: String,
        expected: &'static str,
    },
    #[error("invalid Chart.yaml manifest: {0}")]
    InvalidManifest(String),
}

/// Target-independent invocation entrypoint for host unit and integration tests.
pub fn invoke_with<E>(input: &str, env_lookup: E) -> Result<String, PluginError>
where
    E: Fn(&str) -> Option<String>,
{
    let invocation: PluginInvocation =
        serde_json::from_str(input).map_err(PluginError::Envelope)?;

    if invocation.protocol != PROTOCOL_VERSION {
        return Err(PluginError::UnsupportedProtocol {
            received: invocation.protocol,
            expected: PROTOCOL_VERSION.to_string(),
        });
    }

    if invocation.capability != Capability::ManifestV1 {
        return Err(PluginError::UnsupportedCapability {
            capability: invocation.capability.as_str().to_string(),
        });
    }

    match invocation.operation {
        PluginOperation::Read => {
            let req: ManifestReadRequest =
                serde_json::from_value(invocation.payload).map_err(|source| {
                    PluginError::Payload {
                        operation: "read".to_string(),
                        source,
                    }
                })?;
            let version = chart::read_version(&req.content)?;
            encode_protocol_response(&ManifestReadResponse { version })
        }
        PluginOperation::Write => {
            let req: ManifestWriteRequest =
                serde_json::from_value(invocation.payload).map_err(|source| {
                    PluginError::Payload {
                        operation: "write".to_string(),
                        source,
                    }
                })?;
            let sync_mode =
                SyncAppVersion::parse(env_lookup("HELM_CHART_SYNC_APP_VERSION").as_deref())?;
            let content = chart::write_version(
                &req.content,
                &req.current_version,
                &req.next_version,
                sync_mode,
            )?;
            encode_protocol_response(&ManifestWriteResponse { content })
        }
        other => Err(PluginError::UnsupportedOperation {
            operation: other.as_str().to_string(),
        }),
    }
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
    let env_lookup = |key: &str| extism_pdk::config::get(key).ok().flatten();
    invoke_with(&input, env_lookup).map_err(Into::into)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn envelope(op: &str, payload: serde_json::Value) -> String {
        serde_json::json!({
            "protocol": "1",
            "capability": "manifest.v1",
            "operation": op,
            "payload": payload,
        })
        .to_string()
    }

    #[test]
    fn reads_bare_quoted_and_commented_version_ignoring_dependencies() {
        let chart = "apiVersion: v2\nname: demo\n# version: 9.9.9\ndependencies:\n  - name: sub\n    version: \"0.0.1\"\nversion: \"1.2.3\" # chart version\nappVersion: \"1.2.3\"\n";
        let out = invoke_with(
            &envelope(
                "read",
                serde_json::json!({ "path": "Chart.yaml", "content": chart }),
            ),
            |_| None,
        )
        .unwrap();
        let val: serde_json::Value = serde_json::from_str(&out).unwrap();
        assert_eq!(val["protocol"], "1");
        assert_eq!(val["version"], "1.2.3");

        let bare = "apiVersion: v2\nversion: 0.4.0\n";
        assert_eq!(chart::read_version(bare).unwrap(), "0.4.0");

        let single = "apiVersion: v2\nversion: '2.0.0-rc.1' # rc\n";
        assert_eq!(chart::read_version(single).unwrap(), "2.0.0-rc.1");
    }

    #[test]
    fn write_updates_version_and_syncs_matching_app_version_with_v_prefix() {
        let chart = "apiVersion: v2\r\nname: demo\r\ndependencies:\r\n  - name: dep\r\n    version: 0.1.0\r\nversion: '1.2.3' # helm\r\nappVersion: \"v1.2.3\" # app\r\n";
        let out = invoke_with(
            &envelope(
                "write",
                serde_json::json!({
                    "path": "Chart.yaml",
                    "content": chart,
                    "current_version": "1.2.3",
                    "next_version": "1.3.0"
                }),
            ),
            |_| None,
        )
        .unwrap();
        let val: serde_json::Value = serde_json::from_str(&out).unwrap();
        let updated = val["content"].as_str().unwrap();
        assert_eq!(
            updated,
            "apiVersion: v2\r\nname: demo\r\ndependencies:\r\n  - name: dep\r\n    version: 0.1.0\r\nversion: '1.3.0' # helm\r\nappVersion: \"v1.3.0\" # app\r\n"
        );
    }

    #[test]
    fn app_version_modes_match_always_and_never() {
        let chart = "apiVersion: v2\nversion: 1.0.0\nappVersion: \"2.5.0\"\n";

        let matched = chart::write_version(chart, "1.0.0", "1.1.0", SyncAppVersion::Match).unwrap();
        assert_eq!(
            matched,
            "apiVersion: v2\nversion: 1.1.0\nappVersion: \"2.5.0\"\n"
        );

        let always = chart::write_version(chart, "1.0.0", "1.1.0", SyncAppVersion::Always).unwrap();
        assert_eq!(
            always,
            "apiVersion: v2\nversion: 1.1.0\nappVersion: \"1.1.0\"\n"
        );

        let same = "apiVersion: v2\nversion: 1.0.0\nappVersion: 1.0.0\n";
        let never = chart::write_version(same, "1.0.0", "1.1.0", SyncAppVersion::Never).unwrap();
        assert_eq!(never, "apiVersion: v2\nversion: 1.1.0\nappVersion: 1.0.0\n");
    }

    #[test]
    fn fails_closed_on_missing_version_and_bad_protocol_capability_or_operation() {
        assert!(chart::read_version("apiVersion: v2\nname: empty\n").is_err());

        let bad_proto = serde_json::json!({
            "protocol": "2",
            "capability": "manifest.v1",
            "operation": "read",
            "payload": {}
        })
        .to_string();
        assert!(matches!(
            invoke_with(&bad_proto, |_| None).unwrap_err(),
            PluginError::UnsupportedProtocol { .. }
        ));

        let bad_cap = serde_json::json!({
            "protocol": "1",
            "capability": "changelog.v1",
            "operation": "render",
            "payload": {}
        })
        .to_string();
        assert!(matches!(
            invoke_with(&bad_cap, |_| None).unwrap_err(),
            PluginError::UnsupportedCapability { .. }
        ));

        let bad_op = envelope("compute", serde_json::json!({}));
        assert!(matches!(
            invoke_with(&bad_op, |_| None).unwrap_err(),
            PluginError::UnsupportedOperation { .. }
        ));

        let bad_env = envelope(
            "write",
            serde_json::json!({
                "path": "Chart.yaml",
                "content": "version: 1.0.0\n",
                "current_version": "1.0.0",
                "next_version": "1.0.1"
            }),
        );
        assert!(matches!(
            invoke_with(&bad_env, |_| Some("bogus".to_string())).unwrap_err(),
            PluginError::InvalidConfig { .. }
        ));
    }
}
