//! Unit tests for `forge.v1` GitLab handlers.

use super::*;
use crate::client::MockGitLabClient;
use crate::types::{ReleaseAssets, ReleaseLinks};

fn private_auth() -> GitLabAuth {
    GitLabAuth::PrivateToken("glpat-test".to_string())
}

fn config_with_project(project: &str) -> PublishConfig {
    PublishConfig {
        project: Some(project.to_string()),
        ..Default::default()
    }
}

fn seeded_release(tag: &str, name: &str, description: &str) -> ReleaseResponse {
    ReleaseResponse {
        tag_name: tag.to_string(),
        name: Some(name.to_string()),
        description: Some(description.to_string()),
        links: ReleaseLinks {
            self_url: Some(format!("https://gitlab.com/group/app/-/releases/{tag}")),
        },
        assets: ReleaseAssets::default(),
    }
}

#[test]
fn upsert_release_creates_updates_noops_and_respects_dry_run() {
    let config = config_with_project("group/app");
    let auth = private_auth();
    let mock = MockGitLabClient::new();

    // 1. Dry-run when absent
    let dry_create = ForgeUpsertReleaseRequest {
        root_dir: ".".to_string(),
        version: "1.0.0".to_string(),
        tag_name: "v1.0.0".to_string(),
        commit_sha: "abc123".to_string(),
        title: Some("Release 1.0.0".to_string()),
        notes: Some("## 1.0.0\n- Initial".to_string()),
        draft: Some(false),
        prerelease: false,
        dry_run: true,
    };
    let res = handle_upsert_release(&dry_create, &config, Some(&auth), &mock).unwrap();
    assert!(!res.created);
    assert!(res.changed);
    assert!(res.dry_run);
    assert_eq!(mock.created_releases.lock().unwrap().len(), 0);

    // 2. Live create
    let live_create = ForgeUpsertReleaseRequest {
        dry_run: false,
        ..dry_create.clone()
    };
    let res = handle_upsert_release(&live_create, &config, Some(&auth), &mock).unwrap();
    assert!(res.created);
    assert!(res.changed);
    assert_eq!(res.release_id.as_deref(), Some("v1.0.0"));

    // 3. No-op with CRLF equivalent notes
    let noop = ForgeUpsertReleaseRequest {
        notes: Some("## 1.0.0\r\n- Initial".to_string()),
        ..live_create.clone()
    };
    let res = handle_upsert_release(&noop, &config, Some(&auth), &mock).unwrap();
    assert!(!res.created);
    assert!(!res.changed);
    assert_eq!(mock.updated_releases.lock().unwrap().len(), 0);

    // 4. Live update when title changes
    let update = ForgeUpsertReleaseRequest {
        title: Some("Release v1.0.0".to_string()),
        ..live_create
    };
    let res = handle_upsert_release(&update, &config, Some(&auth), &mock).unwrap();
    assert!(!res.created);
    assert!(res.changed);
    assert_eq!(mock.updated_releases.lock().unwrap().len(), 1);
}

#[test]
fn sync_notes_handles_missing_release_crlf_equivalence_and_dry_run() {
    let config = config_with_project("group/app");
    let auth = private_auth();
    let mock = MockGitLabClient::new();

    let req = ForgeSyncNotesRequest {
        root_dir: ".".to_string(),
        version: "1.0.0".to_string(),
        tag_name: "v1.0.0".to_string(),
        commit_sha: "abc123".to_string(),
        notes: "## 1.0.0\r\n- Item".to_string(),
        dry_run: false,
        source: None,
    };

    let err = handle_sync_notes(&req, &config, Some(&auth), &mock).unwrap_err();
    assert!(matches!(err, PluginError::ReleaseNotFound { .. }));

    let mock = mock.with_existing_release(seeded_release("v1.0.0", "v1.0.0", "## 1.0.0\n- Item"));
    let res = handle_sync_notes(&req, &config, Some(&auth), &mock).unwrap();
    assert!(!res.changed);
    assert_eq!(mock.updated_releases.lock().unwrap().len(), 0);

    let changed_req = ForgeSyncNotesRequest {
        notes: "## 1.0.0\n- Updated item".to_string(),
        dry_run: true,
        ..req.clone()
    };
    let res = handle_sync_notes(&changed_req, &config, Some(&auth), &mock).unwrap();
    assert!(res.changed);
    assert!(res.dry_run);
    assert_eq!(mock.updated_releases.lock().unwrap().len(), 0);

    let live_req = ForgeSyncNotesRequest {
        dry_run: false,
        ..changed_req
    };
    let res = handle_sync_notes(&live_req, &config, Some(&auth), &mock).unwrap();
    assert!(res.changed);
    assert!(!res.dry_run);
    assert_eq!(mock.updated_releases.lock().unwrap().len(), 1);
}

#[test]
fn upload_asset_supports_skip_replace_dry_run_checksum_and_traversal_checks() {
    let config = config_with_project("group/app");
    let auth = private_auth();
    let payload = b"binary-content";
    let digest = sha256_digest(payload);
    let read_file = |_: &Path| Ok(payload.to_vec());

    let mut release = seeded_release("v1.0.0", "v1.0.0", "notes");
    release.assets.links.push(ReleaseLink {
        id: 10,
        name: "app.tar.gz".to_string(),
        url: "https://gitlab.com/old/app.tar.gz".to_string(),
        direct_asset_url: Some("https://gitlab.com/direct/app.tar.gz".to_string()),
    });
    let mock = MockGitLabClient::new().with_existing_release(release);

    // Path traversal rejected
    let traversal = ForgeUploadAssetRequest {
        root_dir: ".".to_string(),
        tag_name: "v1.0.0".to_string(),
        path: "../secret.bin".to_string(),
        name: "secret.bin".to_string(),
        sha256: String::new(),
        mode: ForgeAssetConflictMode::Replace,
        dry_run: false,
    };
    assert!(matches!(
        handle_upload_asset(&traversal, &config, Some(&auth), &mock, read_file).unwrap_err(),
        PluginError::AssetGlobInvalid { .. }
    ));

    // Checksum mismatch rejected
    let bad_sha = ForgeUploadAssetRequest {
        path: "dist/app.tar.gz".to_string(),
        name: "app.tar.gz".to_string(),
        sha256: "0".repeat(64),
        ..traversal.clone()
    };
    assert!(matches!(
        handle_upload_asset(&bad_sha, &config, Some(&auth), &mock, read_file).unwrap_err(),
        PluginError::AssetChecksumMismatch { .. }
    ));

    // Skip existing link
    let skip_req = ForgeUploadAssetRequest {
        sha256: digest.clone(),
        mode: ForgeAssetConflictMode::Skip,
        ..bad_sha.clone()
    };
    let res = handle_upload_asset(&skip_req, &config, Some(&auth), &mock, read_file).unwrap();
    assert!(!res.uploaded);
    assert!(res.skipped);
    assert_eq!(res.asset_id.as_deref(), Some("10"));

    // Dry-run replace does not delete or upload
    let dry_replace = ForgeUploadAssetRequest {
        mode: ForgeAssetConflictMode::Replace,
        dry_run: true,
        ..skip_req.clone()
    };
    let res = handle_upload_asset(&dry_replace, &config, Some(&auth), &mock, read_file).unwrap();
    assert!(!res.uploaded);
    assert!(!res.skipped);
    assert!(res.dry_run);
    assert_eq!(mock.deleted_links.lock().unwrap().len(), 0);
    assert_eq!(mock.uploaded_packages.lock().unwrap().len(), 0);

    // Live replace deletes old link, uploads package, and links new asset
    let live_replace = ForgeUploadAssetRequest {
        dry_run: false,
        ..dry_replace
    };
    let res = handle_upload_asset(&live_replace, &config, Some(&auth), &mock, read_file).unwrap();
    assert!(res.uploaded);
    assert!(!res.skipped);
    assert_eq!(mock.deleted_links.lock().unwrap().len(), 1);
    assert_eq!(mock.deleted_links.lock().unwrap()[0].2, 10);
    assert_eq!(mock.uploaded_packages.lock().unwrap().len(), 1);
    assert_eq!(mock.created_links.lock().unwrap().len(), 1);
}
