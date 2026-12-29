//! Cutver plugin that publishes releases and assets to Gitea, Forgejo, and Codeberg.
//!
//! Implements `lifecycle.v1` (`on_pre_bump`, `on_pre_publish`, `on_pre_promote`,
//! `on_post_release`) and `forge.v1` (`upsert_release`, `sync_notes`, `upload_asset`)
//! against REST API v1.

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
    C: client::GiteaClient + ?Sized,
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
    C: client::GiteaClient + ?Sized,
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

    match invocation.capability {
        Capability::LifecycleV1 => {
            dispatch_lifecycle(&invocation, token, client, &env_lookup, read_file, list_dir)
        }
        Capability::ForgeV1 => dispatch_forge(&invocation, token, client, &env_lookup, read_file),
        other => Err(PluginError::UnsupportedCapability {
            capability: other.as_str().to_string(),
        }),
    }
}

fn dispatch_lifecycle<C, E, R, L>(
    invocation: &PluginInvocation,
    token: Option<&str>,
    client: &C,
    env_lookup: &E,
    read_file: R,
    list_dir: L,
) -> Result<String, PluginError>
where
    C: client::GiteaClient + ?Sized,
    E: Fn(&str) -> Option<String>,
    R: Fn(&Path) -> Result<Vec<u8>, std::io::Error>,
    L: Fn(&Path) -> Result<Vec<assets::AssetEntry>, std::io::Error>,
{
    match invocation.operation {
        PluginOperation::OnPreBump => {
            let payload: PreBumpPayload =
                decode_payload("on_pre_bump", invocation.payload.clone())?;
            let cfg = config::load_config(&payload.root_dir, env_lookup, &read_file)?;
            let response = pre_bump::handle_pre_bump(&payload, &cfg, token, client)?;
            encode_protocol_response(&response)
        }
        PluginOperation::OnPrePublish => {
            let payload: PrePublishPayload =
                decode_payload("on_pre_publish", invocation.payload.clone())?;
            let cfg = config::load_config(&payload.root_dir, env_lookup, &read_file)?;
            let response = pre_bump::handle_pre_publish(&payload, &cfg, token, client)?;
            encode_protocol_response(&response)
        }
        PluginOperation::OnPrePromote => {
            let payload: PrePromotePayload =
                decode_payload("on_pre_promote", invocation.payload.clone())?;
            let cfg = config::load_config(&payload.root_dir, env_lookup, &read_file)?;
            let response = pre_bump::handle_pre_promote(&payload, &cfg, token, client)?;
            encode_protocol_response(&response)
        }
        PluginOperation::OnPostRelease => {
            let payload: PostReleasePayload =
                decode_payload("on_post_release", invocation.payload.clone())?;
            let cfg = config::load_config(&payload.root_dir, env_lookup, &read_file)?;
            match post_release::handle_post_release_with_fs(
                &payload, &cfg, token, client, read_file, list_dir,
            )? {
                Some(release) => encode_protocol_response(&release),
                None => encode_protocol_response(&serde_json::json!({})),
            }
        }
        other => Err(PluginError::UnsupportedOperation {
            operation: other.as_str().to_string(),
        }),
    }
}

fn dispatch_forge<C, E, R>(
    invocation: &PluginInvocation,
    token: Option<&str>,
    client: &C,
    env_lookup: &E,
    read_file: R,
) -> Result<String, PluginError>
where
    C: client::GiteaClient + ?Sized,
    E: Fn(&str) -> Option<String>,
    R: Fn(&Path) -> Result<Vec<u8>, std::io::Error>,
{
    match invocation.operation {
        PluginOperation::UpsertRelease => {
            let payload: ForgeUpsertReleaseRequest =
                decode_payload("upsert_release", invocation.payload.clone())?;
            let cfg = config::load_config(&payload.root_dir, env_lookup, &read_file)?;
            let response = forge::handle_upsert_release(&payload, &cfg, token, client)?;
            encode_protocol_response(&response)
        }
        PluginOperation::SyncNotes => {
            let payload: ForgeSyncNotesRequest =
                decode_payload("sync_notes", invocation.payload.clone())?;
            let cfg = config::load_config(&payload.root_dir, env_lookup, &read_file)?;
            let response = forge::handle_sync_notes(&payload, &cfg, token, client)?;
            encode_protocol_response(&response)
        }
        PluginOperation::UploadAsset => {
            let payload: ForgeUploadAssetRequest =
                decode_payload("upload_asset", invocation.payload.clone())?;
            let cfg = config::load_config(&payload.root_dir, env_lookup, &read_file)?;
            let response = forge::handle_upload_asset(&payload, &cfg, token, client, read_file)?;
            encode_protocol_response(&response)
        }
        other => Err(PluginError::UnsupportedOperation {
            operation: other.as_str().to_string(),
        }),
    }
}

fn decode_payload<T: serde::de::DeserializeOwned>(
    operation: &str,
    value: serde_json::Value,
) -> Result<T, PluginError> {
    serde_json::from_value(value).map_err(|source| PluginError::Payload {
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

/// The plugin's single exported Extism entry point for `wasm32-wasip1`.
#[cfg(target_arch = "wasm32")]
#[plugin_fn]
pub fn invoke(input: String) -> FnResult<String> {
    let env_lookup = |key: &str| -> Option<String> { extism_pdk::config::get(key).ok().flatten() };
    let token = config::resolve_token(&env_lookup);

    // Resolve `api_url` from the workspace config when available so `cutver.toml`
    // takes precedence over environment variables inside the WASM adapter.
    let api_base = resolve_wasm_api_url(&input, &env_lookup);
    let client = client::ExtismGiteaClient::new(token.clone().unwrap_or_default(), api_base);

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

#[cfg(target_arch = "wasm32")]
fn resolve_wasm_api_url<E>(input: &str, env_lookup: &E) -> Option<String>
where
    E: Fn(&str) -> Option<String>,
{
    let invocation: PluginInvocation = serde_json::from_str(input).ok()?;
    let root_dir = invocation.payload.get("root_dir")?.as_str()?;
    config::load_config(root_dir, env_lookup, |p| std::fs::read(p))
        .ok()
        .and_then(|cfg| cfg.api_url)
}

#[cfg(test)]
mod tests {
    use super::*;
    use client::MockGiteaClient;
    use types::ReleaseResponse;

    fn env_from<'a>(pairs: &'a [(&'a str, &'a str)]) -> impl Fn(&str) -> Option<String> + 'a {
        move |key: &str| {
            pairs
                .iter()
                .find(|(k, _)| *k == key)
                .map(|(_, v)| (*v).to_string())
        }
    }

    fn no_file(_: &Path) -> Result<Vec<u8>, std::io::Error> {
        Err(std::io::Error::new(std::io::ErrorKind::NotFound, "none"))
    }

    #[test]
    fn rejects_invalid_envelope_protocol_capability_and_operation() {
        let mock = MockGiteaClient::new();

        let missing_protocol = r#"{
            "capability": "lifecycle.v1",
            "operation": "on_pre_bump",
            "payload": {}
        }"#;
        assert!(matches!(
            invoke_with(missing_protocol, Some("tok"), &mock, |_| None, no_file).unwrap_err(),
            PluginError::Envelope(_)
        ));

        let bad_protocol = r#"{
            "protocol": "2",
            "capability": "lifecycle.v1",
            "operation": "on_pre_bump",
            "payload": {}
        }"#;
        assert!(matches!(
            invoke_with(bad_protocol, Some("tok"), &mock, |_| None, no_file).unwrap_err(),
            PluginError::UnsupportedProtocol { .. }
        ));

        let bad_cap = r#"{
            "protocol": "1",
            "capability": "manifest.v1",
            "operation": "read",
            "payload": {}
        }"#;
        assert!(matches!(
            invoke_with(bad_cap, Some("tok"), &mock, |_| None, no_file).unwrap_err(),
            PluginError::UnsupportedCapability { .. }
        ));

        let bad_lifecycle_op = r#"{
            "protocol": "1",
            "capability": "lifecycle.v1",
            "operation": "upsert_release",
            "payload": {}
        }"#;
        assert!(matches!(
            invoke_with(bad_lifecycle_op, Some("tok"), &mock, |_| None, no_file).unwrap_err(),
            PluginError::UnsupportedOperation { .. }
        ));

        let bad_forge_op = r#"{
            "protocol": "1",
            "capability": "forge.v1",
            "operation": "on_pre_bump",
            "payload": {}
        }"#;
        assert!(matches!(
            invoke_with(bad_forge_op, Some("tok"), &mock, |_| None, no_file).unwrap_err(),
            PluginError::UnsupportedOperation { .. }
        ));
    }

    #[test]
    fn dispatches_lifecycle_pre_bump_and_post_release() {
        let envs = [
            ("GITEA_API_URL", "https://codeberg.org/api/v1"),
            ("GITEA_REPOSITORY", "cutver/plugins"),
        ];
        let mock = MockGiteaClient::new();

        let pre_bump = r#"{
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
        let pre_json = invoke_with(pre_bump, Some("tok"), &mock, env_from(&envs), no_file).unwrap();
        let pre_val: serde_json::Value = serde_json::from_str(&pre_json).unwrap();
        assert_eq!(pre_val["protocol"], "1");
        let pre_resp: cutver_pdk::PreBumpResponse = serde_json::from_value(pre_val).unwrap();
        assert!(pre_resp.allow);

        let post_release = r#"{
            "protocol": "1",
            "capability": "lifecycle.v1",
            "operation": "on_post_release",
            "payload": {
                "root_dir": ".",
                "version": "0.2.0",
                "tag_name": "v0.2.0",
                "commit_sha": "abcdef1234567890",
                "dry_run": false,
                "notes": "Rendered notes"
            }
        }"#;
        let post_json =
            invoke_with(post_release, Some("tok"), &mock, env_from(&envs), no_file).unwrap();
        let post_val: serde_json::Value = serde_json::from_str(&post_json).unwrap();
        assert_eq!(post_val["protocol"], "1");
        let post_resp: ReleaseResponse = serde_json::from_value(post_val).unwrap();
        assert_eq!(post_resp.tag_name, "v0.2.0");
    }

    #[test]
    fn dispatches_golden_forge_envelopes() {
        let envs = [
            ("GITEA_API_URL", "https://codeberg.org/api/v1"),
            ("GITEA_REPOSITORY", "cutver/plugins"),
        ];

        // Exact wire shape of `cutver`'s `forge-upsert-release.json`.
        let upsert_envelope = r#"{"protocol":"1","capability":"forge.v1","operation":"upsert_release","payload":{"commit_sha":"4f2c1ab8d9e0f1a2b3c4d5e6f7a8b9c0d1e2f3a4","dry_run":true,"prerelease":false,"root_dir":"/workspace","tag_name":"v1.3.0","version":"1.3.0"}}"#;
        let mock = MockGiteaClient::new();
        let upsert_json = invoke_with(
            upsert_envelope,
            Some("tok"),
            &mock,
            env_from(&envs),
            no_file,
        )
        .unwrap();
        let upsert_val: serde_json::Value = serde_json::from_str(&upsert_json).unwrap();
        assert_eq!(upsert_val["protocol"], "1");
        let upsert_resp: cutver_pdk::ForgeUpsertReleaseResponse =
            serde_json::from_value(upsert_val).unwrap();
        assert!(upsert_resp.dry_run);
        assert!(upsert_resp.changed);
        assert!(!upsert_resp.created);

        // Exact wire shape of `cutver`'s `forge-sync-notes.json`.
        let sync_envelope = r###"{"protocol":"1","capability":"forge.v1","operation":"sync_notes","payload":{"commit_sha":"4f2c1ab8d9e0f1a2b3c4d5e6f7a8b9c0d1e2f3a4","dry_run":false,"notes":"## 1.3.0\n\n- Added forge sync.","root_dir":"/workspace","tag_name":"v1.3.0","version":"1.3.0"}}"###;
        let mock_with_release = MockGiteaClient::new().with_existing_release(ReleaseResponse {
            id: 42,
            tag_name: "v1.3.0".to_string(),
            name: "v1.3.0".to_string(),
            body: "old notes".to_string(),
            draft: false,
            prerelease: false,
            html_url: "https://codeberg.org/cutver/plugins/releases/tag/v1.3.0".to_string(),
            upload_url: String::new(),
            assets: Vec::new(),
        });
        let sync_json = invoke_with(
            sync_envelope,
            Some("tok"),
            &mock_with_release,
            env_from(&envs),
            no_file,
        )
        .unwrap();
        let sync_val: serde_json::Value = serde_json::from_str(&sync_json).unwrap();
        assert_eq!(sync_val["protocol"], "1");
        let sync_resp: cutver_pdk::ForgeSyncNotesResponse =
            serde_json::from_value(sync_val).unwrap();
        assert!(sync_resp.changed);
        assert_eq!(sync_resp.release_id.as_deref(), Some("42"));

        // Exact wire shape of `cutver`'s `forge-upload-asset.json` with matching SHA-256.
        let payload_bytes = b"archive bytes";
        let digest = checksum::sha256_digest(payload_bytes);
        let upload_envelope = format!(
            r#"{{"protocol":"1","capability":"forge.v1","operation":"upload_asset","payload":{{"dry_run":false,"mode":"replace","name":"app.tar.gz","path":"dist/app.tar.gz","root_dir":"/workspace","sha256":"{digest}","tag_name":"v1.3.0"}}}}"#
        );
        let upload_json = invoke_with(
            &upload_envelope,
            Some("tok"),
            &mock_with_release,
            env_from(&envs),
            |path| {
                if path.to_string_lossy().contains("app.tar.gz") {
                    return Ok(payload_bytes.to_vec());
                }
                Err(std::io::Error::new(std::io::ErrorKind::NotFound, "none"))
            },
        )
        .unwrap();
        let upload_val: serde_json::Value = serde_json::from_str(&upload_json).unwrap();
        assert_eq!(upload_val["protocol"], "1");
        let upload_resp: cutver_pdk::ForgeUploadAssetResponse =
            serde_json::from_value(upload_val).unwrap();
        assert!(upload_resp.uploaded);
        assert!(!upload_resp.skipped);
        assert!(upload_resp.asset_id.is_some());
    }

    #[test]
    fn dispatches_golden_pre_publish_and_pre_promote_envelopes() {
        let envs = [
            ("GITEA_API_URL", "https://codeberg.org/api/v1"),
            ("GITEA_REPOSITORY", "cutver/plugins"),
        ];

        let pre_publish_envelope = r#"{"protocol":"1","capability":"lifecycle.v1","operation":"on_pre_publish","payload":{"commit_sha":"4f2c1ab8d9e0f1a2b3c4d5e6f7a8b9c0d1e2f3a4","dry_run":false,"root_dir":"/workspace","tag_name":"v1.3.0","version":"1.3.0"}}"#;
        let existing_tag_mock = MockGiteaClient::new().with_tag("v1.3.0");
        let raw = invoke_with(
            pre_publish_envelope,
            Some("tok"),
            &existing_tag_mock,
            env_from(&envs),
            no_file,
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
        let clean_mock = MockGiteaClient::new();
        let ok_raw = invoke_with(
            pre_promote_envelope,
            Some("tok"),
            &clean_mock,
            env_from(&envs),
            no_file,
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
            Some("tok"),
            &existing_tag_mock,
            env_from(&envs),
            no_file,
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
