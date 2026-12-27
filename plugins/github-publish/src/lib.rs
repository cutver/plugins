//! Cutver plugin that publishes releases and assets to GitHub.
//!
//! Implements `lifecycle.v1` for `on_pre_bump` (fail-safe preflight verification)
//! and `on_post_release` (release creation and asset upload engine).

pub mod assets;
pub mod checksum;
pub mod client;
pub mod config;
pub mod error;
pub mod http_contract;
pub mod post_release;
pub mod pre_bump;
pub mod types;

use cutver_pdk::{
    Capability, PROTOCOL_VERSION, PluginInvocation, PluginOperation, PostReleasePayload,
    PreBumpPayload,
};
use error::PluginError;
use std::path::Path;

#[cfg(target_arch = "wasm32")]
use extism_pdk::{FnResult, plugin_fn};

/// Core invocation dispatcher decoupled from runtime host memory and sandbox.
pub fn invoke_with<C, E, R>(
    input: &str,
    token: Option<&str>,
    client: &C,
    env_lookup: E,
    read_file: R,
) -> Result<String, PluginError>
where
    C: client::GitHubClient + ?Sized,
    E: Fn(&str) -> Option<String>,
    R: Fn(&Path) -> Result<Vec<u8>, std::io::Error>,
{
    invoke_with_fs(
        input,
        token,
        client,
        env_lookup,
        read_file,
        assets::list_directory_entries,
    )
}

/// Core invocation dispatcher with injectable file-read and directory-listing ports.
pub fn invoke_with_fs<C, E, R, L>(
    input: &str,
    token: Option<&str>,
    client: &C,
    env_lookup: E,
    read_file: R,
    list_dir: L,
) -> Result<String, PluginError>
where
    C: client::GitHubClient + ?Sized,
    E: Fn(&str) -> Option<String>,
    R: Fn(&Path) -> Result<Vec<u8>, std::io::Error>,
    L: Fn(&Path) -> Result<Vec<assets::AssetEntry>, std::io::Error>,
{
    let invocation: PluginInvocation =
        serde_json::from_str(input).map_err(PluginError::Envelope)?;

    if invocation.protocol != PROTOCOL_VERSION {
        return Err(PluginError::UnsupportedProtocol {
            received: invocation.protocol,
            expected: PROTOCOL_VERSION.to_string(),
        });
    }

    if invocation.capability != Capability::LifecycleV1 {
        return Err(PluginError::UnsupportedCapability {
            capability: invocation.capability.as_str().to_string(),
        });
    }

    match invocation.operation {
        PluginOperation::OnPreBump => {
            let payload: PreBumpPayload =
                serde_json::from_value(invocation.payload).map_err(|source| {
                    PluginError::Payload {
                        operation: "on_pre_bump".to_string(),
                        source,
                    }
                })?;

            let cfg = config::load_config(&payload.root_dir, &env_lookup, &read_file)?;
            let response = pre_bump::handle_pre_bump(&payload, &cfg, token, client)?;
            encode_protocol_response(&response)
        }
        PluginOperation::OnPostRelease => {
            let payload: PostReleasePayload =
                serde_json::from_value(invocation.payload).map_err(|source| {
                    PluginError::Payload {
                        operation: "on_post_release".to_string(),
                        source,
                    }
                })?;

            let cfg = config::load_config(&payload.root_dir, &env_lookup, &read_file)?;
            handle_post_release_and_format(&payload, &cfg, token, client, read_file, list_dir)
        }
        other => Err(PluginError::UnsupportedOperation {
            operation: other.as_str().to_string(),
        }),
    }
}

fn handle_post_release_and_format<C, R, L>(
    payload: &PostReleasePayload,
    cfg: &types::PublishConfig,
    token: Option<&str>,
    client: &C,
    read_file: R,
    list_dir: L,
) -> Result<String, PluginError>
where
    C: client::GitHubClient + ?Sized,
    R: Fn(&Path) -> Result<Vec<u8>, std::io::Error>,
    L: Fn(&Path) -> Result<Vec<assets::AssetEntry>, std::io::Error>,
{
    match post_release::handle_post_release_with_fs(
        payload, cfg, token, client, read_file, list_dir,
    )? {
        Some(release) => encode_protocol_response(&release),
        None => encode_protocol_response(&serde_json::json!({})),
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

/// The plugin's single exported Extism entry point for `wasm32-wasip1`.
#[cfg(target_arch = "wasm32")]
#[plugin_fn]
pub fn invoke(input: String) -> FnResult<String> {
    let token = extism_pdk::config::get("GITHUB_TOKEN")
        .ok()
        .flatten()
        .or_else(|| extism_pdk::config::get("GH_TOKEN").ok().flatten());

    let api_url = extism_pdk::config::get("GITHUB_API_URL").ok().flatten();
    let client = client::ExtismGitHubClient::new(token.clone().unwrap_or_default(), api_url);

    let env_lookup = |key: &str| -> Option<String> { extism_pdk::config::get(key).ok().flatten() };

    invoke_with_fs(
        &input,
        token.as_deref(),
        &client,
        env_lookup,
        |p| std::fs::read(p),
        assets::list_directory_entries,
    )
    .map_err(Into::into)
}

#[cfg(test)]
mod tests {
    use super::*;
    use client::MockGitHubClient;

    #[test]
    fn rejects_missing_protocol_field() {
        let envelope = r#"{
            "capability": "lifecycle.v1",
            "operation": "on_pre_bump",
            "payload": {}
        }"#;

        let mock = MockGitHubClient::new();
        let err = invoke_with(
            envelope,
            Some("token"),
            &mock,
            |_| None,
            |_| Err(std::io::Error::new(std::io::ErrorKind::NotFound, "err")),
        )
        .unwrap_err();

        assert!(matches!(err, PluginError::Envelope(_)));
    }

    #[test]
    fn rejects_unsupported_protocol_version() {
        let envelope = r#"{
            "protocol": "2",
            "capability": "lifecycle.v1",
            "operation": "on_pre_bump",
            "payload": {}
        }"#;

        let mock = MockGitHubClient::new();
        let err = invoke_with(
            envelope,
            Some("token"),
            &mock,
            |_| None,
            |_| Err(std::io::Error::new(std::io::ErrorKind::NotFound, "err")),
        )
        .unwrap_err();

        assert!(matches!(
            err,
            PluginError::UnsupportedProtocol { ref received, ref expected }
                if received == "2" && expected == "1"
        ));
    }

    #[test]
    fn rejects_unsupported_capability() {
        let envelope = r#"{
            "protocol": "1",
            "capability": "manifest.v1",
            "operation": "read",
            "payload": {}
        }"#;

        let mock = MockGitHubClient::new();
        let err = invoke_with(
            envelope,
            Some("token"),
            &mock,
            |_| None,
            |_| Err(std::io::Error::new(std::io::ErrorKind::NotFound, "err")),
        )
        .unwrap_err();

        assert!(matches!(err, PluginError::UnsupportedCapability { .. }));
    }

    #[test]
    fn rejects_unsupported_operation() {
        let envelope = r#"{
            "protocol": "1",
            "capability": "lifecycle.v1",
            "operation": "read",
            "payload": {}
        }"#;

        let mock = MockGitHubClient::new();
        let err = invoke_with(
            envelope,
            Some("token"),
            &mock,
            |_| None,
            |_| Err(std::io::Error::new(std::io::ErrorKind::NotFound, "err")),
        )
        .unwrap_err();

        assert!(matches!(err, PluginError::UnsupportedOperation { .. }));
    }

    #[test]
    fn dispatches_pre_bump_successfully() {
        let envelope = r#"{
            "protocol": "1",
            "capability": "lifecycle.v1",
            "operation": "on_pre_bump",
            "payload": {
                "root_dir": ".",
                "current_version": "0.1.0",
                "next_version": "0.2.0",
                "bump_level": "minor",
                "tag_name": "v0.2.0",
                "dry_run": false
            }
        }"#;

        let mock = MockGitHubClient::new();
        let envs = [("GITHUB_REPOSITORY", "cutver/plugins")];
        let env_lookup = |key: &str| {
            envs.iter()
                .find(|(k, _)| *k == key)
                .map(|(_, v)| v.to_string())
        };

        let response_json = invoke_with(envelope, Some("token_123"), &mock, env_lookup, |_| {
            Err(std::io::Error::new(std::io::ErrorKind::NotFound, "err"))
        })
        .unwrap();

        let raw: serde_json::Value = serde_json::from_str(&response_json).unwrap();
        assert_eq!(raw["protocol"], "1");
        let resp: cutver_pdk::PreBumpResponse = serde_json::from_value(raw).unwrap();
        assert!(resp.allow);
        assert_eq!(resp.reason, None);
    }

    #[test]
    fn dispatches_post_release_successfully() {
        let envelope = r#"{
            "protocol": "1",
            "capability": "lifecycle.v1",
            "operation": "on_post_release",
            "payload": {
                "root_dir": ".",
                "version": "0.2.0",
                "tag_name": "v0.2.0",
                "commit_sha": "abcdef1234567890",
                "dry_run": false,
                "notes": "Rendered entry from the host"
            }
        }"#;

        let mock = MockGitHubClient::new();
        let envs = [("GITHUB_REPOSITORY", "cutver/plugins")];
        let env_lookup = |key: &str| {
            envs.iter()
                .find(|(k, _)| *k == key)
                .map(|(_, v)| v.to_string())
        };

        let response_json = invoke_with(envelope, Some("token_123"), &mock, env_lookup, |_| {
            Err(std::io::Error::new(std::io::ErrorKind::NotFound, "err"))
        })
        .unwrap();

        let raw: serde_json::Value = serde_json::from_str(&response_json).unwrap();
        assert_eq!(raw["protocol"], "1");
        let resp: types::ReleaseResponse = serde_json::from_value(raw).unwrap();
        assert_eq!(resp.tag_name, "v0.2.0");
        assert_eq!(mock.created_releases.lock().unwrap().len(), 1);
    }
}
