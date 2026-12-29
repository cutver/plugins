//! Cutver plugin that publishes releases and assets to GitHub.
//!
//! Implements `lifecycle.v1` for `on_pre_bump`, `on_pre_publish`, `on_pre_promote`,
//! and `on_post_release`, plus `forge.v1` for `upsert_release`, `sync_notes`, and `upload_asset`.

pub mod assets;
pub mod checksum;
pub mod client;
pub mod config;
pub mod error;
pub mod forge;
pub mod http_contract;
pub mod post_release;
pub mod pre_bump;
pub mod types;

use cutver_pdk::{
    Capability, ForgeSyncNotesRequest, ForgeUploadAssetRequest, ForgeUpsertReleaseRequest,
    PROTOCOL_VERSION, PluginInvocation, PluginOperation, PostReleasePayload, PreBumpPayload,
    PrePromotePayload, PrePublishPayload,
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

    match (invocation.capability, invocation.operation) {
        (Capability::LifecycleV1, PluginOperation::OnPreBump) => {
            let payload: PreBumpPayload = decode_payload(invocation.payload, "on_pre_bump")?;
            let cfg = config::load_config(&payload.root_dir, &env_lookup, &read_file)?;
            let response = pre_bump::handle_pre_bump(&payload, &cfg, token, client)?;
            encode_protocol_response(&response)
        }
        (Capability::LifecycleV1, PluginOperation::OnPrePublish) => {
            let payload: PrePublishPayload = decode_payload(invocation.payload, "on_pre_publish")?;
            let cfg = config::load_config(&payload.root_dir, &env_lookup, &read_file)?;
            let response = pre_bump::handle_pre_publish(&payload, &cfg, token, client)?;
            encode_protocol_response(&response)
        }
        (Capability::LifecycleV1, PluginOperation::OnPrePromote) => {
            let payload: PrePromotePayload = decode_payload(invocation.payload, "on_pre_promote")?;
            let cfg = config::load_config(&payload.root_dir, &env_lookup, &read_file)?;
            let response = pre_bump::handle_pre_promote(&payload, &cfg, token, client)?;
            encode_protocol_response(&response)
        }
        (Capability::LifecycleV1, PluginOperation::OnPostRelease) => {
            let payload: PostReleasePayload =
                decode_payload(invocation.payload, "on_post_release")?;
            let cfg = config::load_config(&payload.root_dir, &env_lookup, &read_file)?;
            handle_post_release_and_format(&payload, &cfg, token, client, read_file, list_dir)
        }
        (Capability::ForgeV1, PluginOperation::UpsertRelease) => {
            let payload: ForgeUpsertReleaseRequest =
                decode_payload(invocation.payload, "upsert_release")?;
            let cfg = config::load_config(&payload.root_dir, &env_lookup, &read_file)?;
            let response = forge::handle_upsert_release(&payload, &cfg, token, client)?;
            encode_protocol_response(&response)
        }
        (Capability::ForgeV1, PluginOperation::SyncNotes) => {
            let payload: ForgeSyncNotesRequest = decode_payload(invocation.payload, "sync_notes")?;
            let cfg = config::load_config(&payload.root_dir, &env_lookup, &read_file)?;
            let response = forge::handle_sync_notes(&payload, &cfg, token, client)?;
            encode_protocol_response(&response)
        }
        (Capability::ForgeV1, PluginOperation::UploadAsset) => {
            let payload: ForgeUploadAssetRequest =
                decode_payload(invocation.payload, "upload_asset")?;
            let cfg = config::load_config(&payload.root_dir, &env_lookup, &read_file)?;
            let response = forge::handle_upload_asset(&payload, &cfg, token, client, read_file)?;
            encode_protocol_response(&response)
        }
        (Capability::LifecycleV1 | Capability::ForgeV1, other) => {
            Err(PluginError::UnsupportedOperation {
                operation: other.as_str().to_string(),
            })
        }
        (other, _) => Err(PluginError::UnsupportedCapability {
            capability: other.as_str().to_string(),
        }),
    }
}

fn decode_payload<T: serde::de::DeserializeOwned>(
    payload: serde_json::Value,
    operation: &str,
) -> Result<T, PluginError> {
    serde_json::from_value(payload).map_err(|source| PluginError::Payload {
        operation: operation.to_string(),
        source,
    })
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

    #[test]
    fn dispatches_forge_upsert_release_dry_run_envelope() {
        let envelope = r#"{"protocol":"1","capability":"forge.v1","operation":"upsert_release","payload":{"commit_sha":"4f2c1ab8d9e0f1a2b3c4d5e6f7a8b9c0d1e2f3a4","dry_run":true,"prerelease":false,"root_dir":"/workspace","tag_name":"v1.3.0","version":"1.3.0"}}"#;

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
        let resp: cutver_pdk::ForgeUpsertReleaseResponse = serde_json::from_value(raw).unwrap();
        assert!(resp.created);
        assert!(resp.changed);
        assert!(resp.dry_run);
        assert_eq!(mock.created_releases.lock().unwrap().len(), 0);
    }

    #[test]
    fn dispatches_forge_sync_notes_envelope() {
        let envelope = r###"{"protocol":"1","capability":"forge.v1","operation":"sync_notes","payload":{"commit_sha":"4f2c1ab8d9e0f1a2b3c4d5e6f7a8b9c0d1e2f3a4","dry_run":false,"notes":"## 1.3.0\n\n- Added forge sync.","root_dir":"/workspace","tag_name":"v1.3.0","version":"1.3.0"}}"###;

        let mock = MockGitHubClient::new().with_existing_release(types::ReleaseResponse {
            id: 42,
            tag_name: "v1.3.0".to_string(),
            name: Some("v1.3.0".to_string()),
            body: Some("## 1.3.0\n\n- Old notes.".to_string()),
            draft: false,
            prerelease: false,
            html_url: "https://github.com/cutver/plugins/releases/tag/v1.3.0".to_string(),
            upload_url:
                "https://uploads.github.com/repos/cutver/plugins/releases/42/assets{?name,label}"
                    .to_string(),
            assets: Vec::new(),
        });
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
        let resp: cutver_pdk::ForgeSyncNotesResponse = serde_json::from_value(raw).unwrap();
        assert_eq!(resp.release_id.as_deref(), Some("42"));
        assert!(resp.changed);
        assert!(!resp.dry_run);
        assert_eq!(mock.updated_releases.lock().unwrap().len(), 1);
    }

    #[test]
    fn dispatches_forge_upload_asset_envelope() {
        let payload_bytes = b"golden archive bytes";
        let expected_sha = checksum::sha256_digest(payload_bytes);
        let envelope = format!(
            r#"{{"protocol":"1","capability":"forge.v1","operation":"upload_asset","payload":{{"dry_run":false,"mode":"replace","name":"app.tar.gz","path":"dist/app.tar.gz","root_dir":"/workspace","sha256":"{expected_sha}","tag_name":"v1.3.0"}}}}"#
        );

        let mock = MockGitHubClient::new().with_existing_release(types::ReleaseResponse {
            id: 42,
            tag_name: "v1.3.0".to_string(),
            name: Some("v1.3.0".to_string()),
            body: Some("## 1.3.0".to_string()),
            draft: false,
            prerelease: false,
            html_url: "https://github.com/cutver/plugins/releases/tag/v1.3.0".to_string(),
            upload_url:
                "https://uploads.github.com/repos/cutver/plugins/releases/42/assets{?name,label}"
                    .to_string(),
            assets: Vec::new(),
        });
        let envs = [("GITHUB_REPOSITORY", "cutver/plugins")];
        let env_lookup = |key: &str| {
            envs.iter()
                .find(|(k, _)| *k == key)
                .map(|(_, v)| v.to_string())
        };
        let read_file = |path: &Path| {
            if path.to_string_lossy().ends_with("app.tar.gz") {
                Ok(payload_bytes.to_vec())
            } else {
                Err(std::io::Error::new(std::io::ErrorKind::NotFound, "missing"))
            }
        };

        let response_json =
            invoke_with(&envelope, Some("token_123"), &mock, env_lookup, read_file).unwrap();

        let raw: serde_json::Value = serde_json::from_str(&response_json).unwrap();
        assert_eq!(raw["protocol"], "1");
        let resp: cutver_pdk::ForgeUploadAssetResponse = serde_json::from_value(raw).unwrap();
        assert!(resp.uploaded);
        assert!(!resp.skipped);
        assert!(!resp.dry_run);
        assert_eq!(mock.uploaded_assets.lock().unwrap().len(), 1);
    }

    #[test]
    fn dispatches_forge_upload_asset_golden_envelope_and_checks_sha256() {
        let envelope = r#"{"protocol":"1","capability":"forge.v1","operation":"upload_asset","payload":{"dry_run":false,"mode":"replace","name":"app.tar.gz","path":"dist/app.tar.gz","root_dir":"/workspace","sha256":"a1b2c3d4e5f6a7b8c9d0e1f2a3b4c5d6e7f8a9b0c1d2e3f4a5b6c7d8e9f0a1b2","tag_name":"v1.3.0"}}"#;

        let mock = MockGitHubClient::new();
        let envs = [("GITHUB_REPOSITORY", "cutver/plugins")];
        let env_lookup = |key: &str| {
            envs.iter()
                .find(|(k, _)| *k == key)
                .map(|(_, v)| v.to_string())
        };
        let read_file = |path: &Path| {
            if path.to_string_lossy().ends_with("app.tar.gz") {
                Ok(b"different bytes".to_vec())
            } else {
                Err(std::io::Error::new(std::io::ErrorKind::NotFound, "missing"))
            }
        };

        let err =
            invoke_with(envelope, Some("token_123"), &mock, env_lookup, read_file).unwrap_err();
        assert!(matches!(err, PluginError::AssetChecksumMismatch { .. }));
    }

    #[test]
    fn rejects_unsupported_forge_operation() {
        let envelope = r#"{
            "protocol": "1",
            "capability": "forge.v1",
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
    fn dispatches_golden_pre_publish_and_pre_promote_envelopes() {
        let envs = [("GITHUB_REPOSITORY", "cutver/plugins")];
        let env_lookup = |key: &str| {
            envs.iter()
                .find(|(k, _)| *k == key)
                .map(|(_, v)| v.to_string())
        };
        let not_found =
            |_: &Path| Err(std::io::Error::new(std::io::ErrorKind::NotFound, "missing"));

        let pre_publish_envelope = r#"{"protocol":"1","capability":"lifecycle.v1","operation":"on_pre_publish","payload":{"commit_sha":"4f2c1ab8d9e0f1a2b3c4d5e6f7a8b9c0d1e2f3a4","dry_run":false,"root_dir":"/workspace","tag_name":"v1.3.0","version":"1.3.0"}}"#;
        let existing_tag_mock = MockGitHubClient::new().with_tag("v1.3.0");
        let raw = invoke_with(
            pre_publish_envelope,
            Some("token_123"),
            &existing_tag_mock,
            env_lookup,
            not_found,
        )
        .unwrap();
        let val: serde_json::Value = serde_json::from_str(&raw).unwrap();
        assert_eq!(val["protocol"], "1");
        let resp: cutver_pdk::PreBumpResponse = serde_json::from_value(val).unwrap();
        assert!(resp.allow);

        let pre_promote_envelope = r#"{"protocol":"1","capability":"lifecycle.v1","operation":"on_pre_promote","payload":{"channel":"stable","current_version":"1.3.0-rc.1","dry_run":false,"next_version":"1.3.0","root_dir":"/workspace","tag_name":"v1.3.0"}}"#;
        let clean_mock = MockGitHubClient::new();
        let ok_raw = invoke_with(
            pre_promote_envelope,
            Some("token_123"),
            &clean_mock,
            env_lookup,
            not_found,
        )
        .unwrap();
        let ok_val: serde_json::Value = serde_json::from_str(&ok_raw).unwrap();
        assert_eq!(ok_val["protocol"], "1");
        assert!(
            serde_json::from_value::<cutver_pdk::PreBumpResponse>(ok_val)
                .unwrap()
                .allow
        );

        let blocked_raw = invoke_with(
            pre_promote_envelope,
            Some("token_123"),
            &existing_tag_mock,
            env_lookup,
            not_found,
        )
        .unwrap();
        let blocked_val: serde_json::Value = serde_json::from_str(&blocked_raw).unwrap();
        assert_eq!(blocked_val["protocol"], "1");
        assert!(
            !serde_json::from_value::<cutver_pdk::PreBumpResponse>(blocked_val)
                .unwrap()
                .allow
        );
    }
}
