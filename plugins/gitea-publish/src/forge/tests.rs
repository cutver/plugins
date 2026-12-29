//! Unit tests for `forge.v1` operations (`upsert_release`, `sync_notes`, `upload_asset`).

use super::*;
use crate::client::MockGiteaClient;
use crate::types::ReleaseAssetInfo;

fn base_config() -> PublishConfig {
    PublishConfig {
        api_url: Some("https://codeberg.org/api/v1".to_string()),
        repository: Some("cutver/plugins".to_string()),
        ..Default::default()
    }
}

fn sample_release(body: &str) -> ReleaseResponse {
    ReleaseResponse {
        id: 42,
        tag_name: "v1.3.0".to_string(),
        name: "v1.3.0".to_string(),
        body: body.to_string(),
        draft: false,
        prerelease: false,
        html_url: "https://codeberg.org/cutver/plugins/releases/tag/v1.3.0".to_string(),
        upload_url: String::new(),
        assets: vec![ReleaseAssetInfo {
            id: 7,
            name: "app.tar.gz".to_string(),
            browser_download_url:
                "https://codeberg.org/cutver/plugins/releases/download/v1.3.0/app.tar.gz"
                    .to_string(),
        }],
    }
}

#[test]
fn upsert_release_creates_updates_noops_and_respects_dry_run() {
    let config = base_config();
    let req = ForgeUpsertReleaseRequest {
        root_dir: ".".to_string(),
        version: "1.3.0".to_string(),
        tag_name: "v1.3.0".to_string(),
        commit_sha: "abc123".to_string(),
        title: Some("Release 1.3.0".to_string()),
        notes: Some("Initial notes".to_string()),
        draft: Some(false),
        prerelease: false,
        dry_run: true,
    };

    let mock = MockGiteaClient::new();
    let dry = handle_upsert_release(&req, &config, Some("tok"), &mock).unwrap();
    assert!(dry.dry_run);
    assert!(dry.changed);
    assert!(!dry.created);
    assert!(mock.created_releases.lock().unwrap().is_empty());

    let create_req = ForgeUpsertReleaseRequest {
        dry_run: false,
        ..req.clone()
    };
    let created = handle_upsert_release(&create_req, &config, Some("tok"), &mock).unwrap();
    assert!(created.created);
    assert!(created.changed);
    assert!(!created.dry_run);
    assert_eq!(created.release_id.as_deref(), Some("1"));

    // Same payload again -> no-op
    let noop = handle_upsert_release(&create_req, &config, Some("tok"), &mock).unwrap();
    assert!(!noop.created);
    assert!(!noop.changed);
    assert!(mock.updated_releases.lock().unwrap().is_empty());

    // Changed notes -> update
    let update_req = ForgeUpsertReleaseRequest {
        notes: Some("Updated notes".to_string()),
        ..create_req
    };
    let updated = handle_upsert_release(&update_req, &config, Some("tok"), &mock).unwrap();
    assert!(!updated.created);
    assert!(updated.changed);
    assert_eq!(mock.updated_releases.lock().unwrap().len(), 1);
}

#[test]
fn sync_notes_normalizes_crlf_and_handles_missing_release() {
    let config = base_config();
    let mock = MockGiteaClient::new().with_existing_release(sample_release("line1\r\nline2\r\n"));

    let unchanged_req = ForgeSyncNotesRequest {
        root_dir: ".".to_string(),
        version: "1.3.0".to_string(),
        tag_name: "v1.3.0".to_string(),
        commit_sha: "abc123".to_string(),
        notes: "line1\nline2\n".to_string(),
        dry_run: false,
        source: None,
    };
    let res = handle_sync_notes(&unchanged_req, &config, Some("tok"), &mock).unwrap();
    assert!(!res.changed);
    assert!(mock.updated_releases.lock().unwrap().is_empty());

    let dry_req = ForgeSyncNotesRequest {
        notes: "line1\nchanged\n".to_string(),
        dry_run: true,
        ..unchanged_req.clone()
    };
    let dry_res = handle_sync_notes(&dry_req, &config, Some("tok"), &mock).unwrap();
    assert!(dry_res.changed);
    assert!(dry_res.dry_run);
    assert!(mock.updated_releases.lock().unwrap().is_empty());

    let apply_req = ForgeSyncNotesRequest {
        dry_run: false,
        ..dry_req
    };
    let apply_res = handle_sync_notes(&apply_req, &config, Some("tok"), &mock).unwrap();
    assert!(apply_res.changed);
    assert!(!apply_res.dry_run);
    assert_eq!(mock.updated_releases.lock().unwrap().len(), 1);

    let missing_req = ForgeSyncNotesRequest {
        tag_name: "v9.9.9".to_string(),
        ..unchanged_req
    };
    let err = handle_sync_notes(&missing_req, &config, Some("tok"), &mock).unwrap_err();
    assert!(matches!(err, PluginError::ReleaseNotFound { .. }));
}

#[test]
fn upload_asset_handles_replace_skip_dry_run_checksum_and_traversal() {
    let config = base_config();
    let bytes = b"release archive";
    let valid_sha = sha256_digest(bytes);

    let base_req = ForgeUploadAssetRequest {
        root_dir: ".".to_string(),
        tag_name: "v1.3.0".to_string(),
        path: "dist/app.tar.gz".to_string(),
        name: "app.tar.gz".to_string(),
        sha256: valid_sha.clone(),
        mode: ForgeAssetConflictMode::Skip,
        dry_run: false,
    };

    // Skip existing asset
    let mock = MockGiteaClient::new().with_existing_release(sample_release("notes"));
    let skipped = handle_upload_asset(&base_req, &config, Some("tok"), &mock, |_| {
        Ok(bytes.to_vec())
    })
    .unwrap();
    assert!(skipped.skipped);
    assert!(!skipped.uploaded);
    assert_eq!(skipped.asset_id.as_deref(), Some("7"));
    assert!(mock.deleted_assets.lock().unwrap().is_empty());

    // Dry-run replace does not delete or upload
    let dry_replace = ForgeUploadAssetRequest {
        mode: ForgeAssetConflictMode::Replace,
        dry_run: true,
        ..base_req.clone()
    };
    let dry = handle_upload_asset(&dry_replace, &config, Some("tok"), &mock, |_| {
        Ok(bytes.to_vec())
    })
    .unwrap();
    assert!(dry.dry_run);
    assert!(!dry.uploaded);
    assert!(!dry.skipped);
    assert!(mock.deleted_assets.lock().unwrap().is_empty());
    assert!(mock.uploaded_assets.lock().unwrap().is_empty());

    // Replace deletes existing and uploads new
    let replace = ForgeUploadAssetRequest {
        dry_run: false,
        ..dry_replace
    };
    let replaced =
        handle_upload_asset(
            &replace,
            &config,
            Some("tok"),
            &mock,
            |_| Ok(bytes.to_vec()),
        )
        .unwrap();
    assert!(replaced.uploaded);
    assert!(!replaced.skipped);
    assert_eq!(mock.deleted_assets.lock().unwrap().as_slice(), &[(42, 7)]);
    assert_eq!(mock.uploaded_assets.lock().unwrap().len(), 1);

    // Checksum mismatch fails closed
    let bad_sha = ForgeUploadAssetRequest {
        sha256: "0".repeat(64),
        ..base_req.clone()
    };
    let err = handle_upload_asset(
        &bad_sha,
        &config,
        Some("tok"),
        &mock,
        |_| Ok(bytes.to_vec()),
    )
    .unwrap_err();
    assert!(matches!(err, PluginError::ChecksumMismatch { .. }));

    // Path traversal fails closed
    let traversal = ForgeUploadAssetRequest {
        path: "../secret.tar.gz".to_string(),
        ..base_req
    };
    let err = handle_upload_asset(&traversal, &config, Some("tok"), &mock, |_| {
        Ok(bytes.to_vec())
    })
    .unwrap_err();
    assert!(matches!(err, PluginError::AssetGlobInvalid { .. }));
}
