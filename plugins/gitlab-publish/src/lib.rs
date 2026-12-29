//! Cutver plugin that publishes releases and assets to GitLab.
//!
//! Implements `lifecycle.v1` (`on_pre_bump`, `on_pre_publish`, `on_pre_promote`,
//! `on_post_release`) and `forge.v1` (`upsert_release`, `sync_notes`, `upload_asset`)
//! for GitLab.com and self-hosted GitLab instances.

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
use types::GitLabAuth;

#[cfg(target_arch = "wasm32")]
use extism_pdk::{FnResult, plugin_fn};

/// Core invocation dispatcher decoupled from runtime host memory and sandbox.
pub fn invoke_with<C, E, R>(
    input: &str,
    auth: Option<&GitLabAuth>,
    client: &C,
    env_lookup: E,
    read_file: R,
) -> Result<String, PluginError>
where
    C: client::GitLabClient + ?Sized,
    E: Fn(&str) -> Option<String>,
    R: Fn(&Path) -> Result<Vec<u8>, std::io::Error>,
{
    invoke_with_fs(
        input,
        auth,
        client,
        env_lookup,
        read_file,
        assets::list_directory_entries,
    )
}

/// Core invocation dispatcher with injectable file-read and directory-listing ports.
pub fn invoke_with_fs<C, E, R, L>(
    input: &str,
    auth: Option<&GitLabAuth>,
    client: &C,
    env_lookup: E,
    read_file: R,
    list_dir: L,
) -> Result<String, PluginError>
where
    C: client::GitLabClient + ?Sized,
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
            let payload: PreBumpPayload = decode_payload("on_pre_bump", invocation.payload)?;
            let cfg = config::load_config(&payload.root_dir, &env_lookup, &read_file)?;
            let response = pre_bump::handle_pre_bump(&payload, &cfg, auth, client)?;
            encode_protocol_response(&response)
        }
        (Capability::LifecycleV1, PluginOperation::OnPrePublish) => {
            let payload: PrePublishPayload = decode_payload("on_pre_publish", invocation.payload)?;
            let cfg = config::load_config(&payload.root_dir, &env_lookup, &read_file)?;
            let response = pre_bump::handle_pre_publish(&payload, &cfg, auth, client)?;
            encode_protocol_response(&response)
        }
        (Capability::LifecycleV1, PluginOperation::OnPrePromote) => {
            let payload: PrePromotePayload = decode_payload("on_pre_promote", invocation.payload)?;
            let cfg = config::load_config(&payload.root_dir, &env_lookup, &read_file)?;
            let response = pre_bump::handle_pre_promote(&payload, &cfg, auth, client)?;
            encode_protocol_response(&response)
        }
        (Capability::LifecycleV1, PluginOperation::OnPostRelease) => {
            let payload: PostReleasePayload =
                decode_payload("on_post_release", invocation.payload)?;
            let cfg = config::load_config(&payload.root_dir, &env_lookup, &read_file)?;
            match post_release::handle_post_release_with_fs(
                &payload, &cfg, auth, client, read_file, list_dir,
            )? {
                Some(release) => encode_protocol_response(&release),
                None => encode_protocol_response(&serde_json::json!({})),
            }
        }
        (Capability::ForgeV1, PluginOperation::UpsertRelease) => {
            let payload: ForgeUpsertReleaseRequest =
                decode_payload("upsert_release", invocation.payload)?;
            let cfg = config::load_config(&payload.root_dir, &env_lookup, &read_file)?;
            let response = forge::handle_upsert_release(&payload, &cfg, auth, client)?;
            encode_protocol_response(&response)
        }
        (Capability::ForgeV1, PluginOperation::SyncNotes) => {
            let payload: ForgeSyncNotesRequest = decode_payload("sync_notes", invocation.payload)?;
            let cfg = config::load_config(&payload.root_dir, &env_lookup, &read_file)?;
            let response = forge::handle_sync_notes(&payload, &cfg, auth, client)?;
            encode_protocol_response(&response)
        }
        (Capability::ForgeV1, PluginOperation::UploadAsset) => {
            let payload: ForgeUploadAssetRequest =
                decode_payload("upload_asset", invocation.payload)?;
            let cfg = config::load_config(&payload.root_dir, &env_lookup, &read_file)?;
            let response = forge::handle_upload_asset(&payload, &cfg, auth, client, read_file)?;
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
    operation: &str,
    payload: serde_json::Value,
) -> Result<T, PluginError> {
    serde_json::from_value(payload).map_err(|source| PluginError::Payload {
        operation: operation.to_string(),
        source,
    })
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

#[cfg(target_arch = "wasm32")]
fn resolve_runtime_api_base<F, R>(input: &str, env_lookup: &F, read_file: &R) -> String
where
    F: Fn(&str) -> Option<String>,
    R: Fn(&Path) -> Result<Vec<u8>, std::io::Error>,
{
    let config_api_url = serde_json::from_str::<PluginInvocation>(input)
        .ok()
        .and_then(|inv| {
            inv.payload
                .get("root_dir")
                .and_then(serde_json::Value::as_str)
                .map(str::to_string)
        })
        .and_then(|root_dir| config::load_config(&root_dir, env_lookup, read_file).ok())
        .and_then(|cfg| cfg.api_url);

    http_contract::resolve_api_base(config_api_url.as_deref(), env_lookup)
        .unwrap_or_else(|_| http_contract::DEFAULT_API_BASE.to_string())
}

/// The plugin's single exported Extism entry point for `wasm32-wasip1`.
#[cfg(target_arch = "wasm32")]
#[plugin_fn]
pub fn invoke(input: String) -> FnResult<String> {
    let env_lookup = |key: &str| -> Option<String> { extism_pdk::config::get(key).ok().flatten() };
    let read_file = |path: &Path| std::fs::read(path);
    let auth = GitLabAuth::from_env(&env_lookup);
    let api_base = resolve_runtime_api_base(&input, &env_lookup, &read_file);
    let client = client::ExtismGitLabClient::new(auth.clone(), api_base);

    invoke_with_fs(
        &input,
        auth.as_ref(),
        &client,
        env_lookup,
        read_file,
        assets::list_directory_entries,
    )
    .map_err(Into::into)
}

#[cfg(test)]
mod tests {
    use super::*;
    use client::MockGitLabClient;

    fn not_found(_: &Path) -> Result<Vec<u8>, std::io::Error> {
        Err(std::io::Error::new(std::io::ErrorKind::NotFound, "none"))
    }

    fn private_auth() -> GitLabAuth {
        GitLabAuth::PrivateToken("glpat-test".to_string())
    }

    #[test]
    fn rejects_missing_protocol_field() {
        let envelope = r#"{
            "capability": "lifecycle.v1",
            "operation": "on_pre_bump",
            "payload": {}
        }"#;
        let mock = MockGitLabClient::new();
        let auth = private_auth();
        let err = invoke_with(envelope, Some(&auth), &mock, |_| None, not_found).unwrap_err();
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
        let mock = MockGitLabClient::new();
        let auth = private_auth();
        let err = invoke_with(envelope, Some(&auth), &mock, |_| None, not_found).unwrap_err();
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
        let mock = MockGitLabClient::new();
        let auth = private_auth();
        let err = invoke_with(envelope, Some(&auth), &mock, |_| None, not_found).unwrap_err();
        assert!(matches!(err, PluginError::UnsupportedCapability { .. }));
    }

    #[test]
    fn rejects_unsupported_operation_for_supported_capabilities() {
        let mock = MockGitLabClient::new();
        let auth = private_auth();

        let lifecycle_bad = r#"{
            "protocol": "1",
            "capability": "lifecycle.v1",
            "operation": "upsert_release",
            "payload": {}
        }"#;
        let err = invoke_with(lifecycle_bad, Some(&auth), &mock, |_| None, not_found).unwrap_err();
        assert!(matches!(err, PluginError::UnsupportedOperation { .. }));

        let forge_bad = r#"{
            "protocol": "1",
            "capability": "forge.v1",
            "operation": "on_pre_bump",
            "payload": {}
        }"#;
        let err = invoke_with(forge_bad, Some(&auth), &mock, |_| None, not_found).unwrap_err();
        assert!(matches!(err, PluginError::UnsupportedOperation { .. }));
    }

    #[test]
    fn dispatches_pre_bump_and_post_release() {
        let mock = MockGitLabClient::new();
        let auth = private_auth();
        let env_lookup = |key: &str| match key {
            "CI_PROJECT_PATH" => Some("group/subgroup/repo".to_string()),
            _ => None,
        };

        let pre_envelope = r#"{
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
        let pre_raw: serde_json::Value = serde_json::from_str(
            &invoke_with(pre_envelope, Some(&auth), &mock, env_lookup, not_found).unwrap(),
        )
        .unwrap();
        assert_eq!(pre_raw["protocol"], "1");
        assert_eq!(pre_raw["allow"], true);

        let post_envelope = r###"{
            "protocol": "1",
            "capability": "lifecycle.v1",
            "operation": "on_post_release",
            "payload": {
                "root_dir": ".",
                "version": "0.2.0",
                "tag_name": "v0.2.0",
                "commit_sha": "abcdef123456",
                "dry_run": false,
                "notes": "## v0.2.0\n\n- Added feature."
            }
        }"###;
        let post_raw: serde_json::Value = serde_json::from_str(
            &invoke_with(post_envelope, Some(&auth), &mock, env_lookup, not_found).unwrap(),
        )
        .unwrap();
        assert_eq!(post_raw["protocol"], "1");
        assert_eq!(post_raw["tag_name"], "v0.2.0");
    }

    #[test]
    fn dispatches_golden_forge_envelopes() {
        let env_lookup = |key: &str| match key {
            "GITLAB_PROJECT" => Some("group/app".to_string()),
            _ => None,
        };
        let auth = private_auth();
        let asset_bytes = b"release archive";
        let asset_sha = checksum::sha256_digest(asset_bytes);

        // Matches cutver/tests/fixtures/plugin_requests/forge-upsert-release.json
        let upsert_json = r#"{"protocol":"1","capability":"forge.v1","operation":"upsert_release","payload":{"commit_sha":"4f2c1ab8d9e0f1a2b3c4d5e6f7a8b9c0d1e2f3a4","dry_run":true,"prerelease":false,"root_dir":"/workspace","tag_name":"v1.3.0","version":"1.3.0"}}"#;
        let mock = MockGitLabClient::new();
        let upsert_out: serde_json::Value = serde_json::from_str(
            &invoke_with(upsert_json, Some(&auth), &mock, env_lookup, not_found).unwrap(),
        )
        .unwrap();
        assert_eq!(upsert_out["protocol"], "1");
        assert_eq!(upsert_out["created"], false);
        assert_eq!(upsert_out["changed"], true);
        assert_eq!(upsert_out["dry_run"], true);

        // Seed existing release for sync_notes and upload_asset golden envelopes
        let mock = mock.with_existing_release(types::ReleaseResponse {
            tag_name: "v1.3.0".to_string(),
            name: Some("v1.3.0".to_string()),
            description: Some("old notes".to_string()),
            links: types::ReleaseLinks {
                self_url: Some("https://gitlab.com/group/app/-/releases/v1.3.0".to_string()),
            },
            assets: types::ReleaseAssets::default(),
        });

        // Matches cutver/tests/fixtures/plugin_requests/forge-sync-notes.json
        let sync_json = r###"{"protocol":"1","capability":"forge.v1","operation":"sync_notes","payload":{"commit_sha":"4f2c1ab8d9e0f1a2b3c4d5e6f7a8b9c0d1e2f3a4","dry_run":false,"notes":"## 1.3.0\n\n- Added forge sync.","root_dir":"/workspace","tag_name":"v1.3.0","version":"1.3.0"}}"###;
        let sync_out: serde_json::Value = serde_json::from_str(
            &invoke_with(sync_json, Some(&auth), &mock, env_lookup, not_found).unwrap(),
        )
        .unwrap();
        assert_eq!(sync_out["protocol"], "1");
        assert_eq!(sync_out["changed"], true);
        assert_eq!(sync_out["dry_run"], false);

        // Matches cutver/tests/fixtures/plugin_requests/forge-upload-asset.json shape
        let upload_json = format!(
            r#"{{"protocol":"1","capability":"forge.v1","operation":"upload_asset","payload":{{"dry_run":false,"mode":"replace","name":"app.tar.gz","path":"dist/app.tar.gz","root_dir":"/workspace","sha256":"{asset_sha}","tag_name":"v1.3.0"}}}}"#
        );
        let read_file = |path: &Path| -> Result<Vec<u8>, std::io::Error> {
            if path.to_string_lossy().contains("app.tar.gz") {
                return Ok(asset_bytes.to_vec());
            }
            Err(std::io::Error::new(std::io::ErrorKind::NotFound, "none"))
        };
        let upload_out: serde_json::Value = serde_json::from_str(
            &invoke_with(&upload_json, Some(&auth), &mock, env_lookup, read_file).unwrap(),
        )
        .unwrap();
        assert_eq!(upload_out["protocol"], "1");
        assert_eq!(upload_out["uploaded"], true);
        assert_eq!(upload_out["skipped"], false);
        assert_eq!(upload_out["dry_run"], false);
    }

    #[test]
    fn dispatches_golden_pre_publish_and_pre_promote_envelopes() {
        let env_lookup = |key: &str| match key {
            "GITLAB_PROJECT" => Some("group/app".to_string()),
            _ => None,
        };
        let auth = private_auth();

        let pre_publish_envelope = r#"{"protocol":"1","capability":"lifecycle.v1","operation":"on_pre_publish","payload":{"commit_sha":"4f2c1ab8d9e0f1a2b3c4d5e6f7a8b9c0d1e2f3a4","dry_run":false,"root_dir":"/workspace","tag_name":"v1.3.0","version":"1.3.0"}}"#;
        let existing_tag_mock = MockGitLabClient::new().with_tag("v1.3.0");
        let raw = invoke_with(
            pre_publish_envelope,
            Some(&auth),
            &existing_tag_mock,
            env_lookup,
            not_found,
        )
        .unwrap();
        let val: serde_json::Value = serde_json::from_str(&raw).unwrap();
        assert_eq!(val["protocol"], "1");
        assert!(
            serde_json::from_value::<cutver_pdk::PreBumpResponse>(val)
                .unwrap()
                .allow
        );

        let pre_promote_envelope = r#"{"protocol":"1","capability":"lifecycle.v1","operation":"on_pre_promote","payload":{"channel":"stable","current_version":"1.3.0-rc.1","dry_run":false,"next_version":"1.3.0","root_dir":"/workspace","tag_name":"v1.3.0"}}"#;
        let clean_mock = MockGitLabClient::new();
        let ok_raw = invoke_with(
            pre_promote_envelope,
            Some(&auth),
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
            Some(&auth),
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
