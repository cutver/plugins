//! Unit tests for `forge.v1` handlers (`upsert_release`, `sync_notes`, `upload_asset`).

use super::*;
use crate::client::MockGitHubClient;
use crate::types::{ReleaseAssetInfo, ReleaseResponse};

fn sample_config() -> PublishConfig {
    PublishConfig {
        repository: Some("cutver/plugins".to_string()),
        ..Default::default()
    }
}

fn existing_release(
    id: u64,
    tag_name: &str,
    name: Option<&str>,
    body: Option<&str>,
    draft: bool,
    prerelease: bool,
    assets: Vec<ReleaseAssetInfo>,
) -> ReleaseResponse {
    ReleaseResponse {
        id,
        tag_name: tag_name.to_string(),
        name: name.map(String::from),
        body: body.map(String::from),
        draft,
        prerelease,
        html_url: format!("https://github.com/cutver/plugins/releases/tag/{tag_name}"),
        upload_url: format!(
            "https://uploads.github.com/repos/cutver/plugins/releases/{id}/assets{{?name,label}}"
        ),
        assets,
    }
}

fn missing_file(_: &Path) -> Result<Vec<u8>, std::io::Error> {
    Err(std::io::Error::new(
        std::io::ErrorKind::NotFound,
        "file not found",
    ))
}

#[test]
fn upsert_release_creates_new_release_when_absent() {
    let mock = MockGitHubClient::new();
    let req = ForgeUpsertReleaseRequest {
        root_dir: "/workspace".to_string(),
        version: "1.3.0".to_string(),
        tag_name: "v1.3.0".to_string(),
        commit_sha: "4f2c1ab8d9e0f1a2b3c4d5e6f7a8b9c0d1e2f3a4".to_string(),
        title: Some("Release 1.3.0".to_string()),
        notes: Some("## 1.3.0\n\n- Added forge support.".to_string()),
        draft: Some(true),
        prerelease: false,
        dry_run: false,
    };

    let res = handle_upsert_release(&req, &sample_config(), Some("token"), &mock).unwrap();
    assert!(res.created);
    assert!(res.changed);
    assert!(!res.dry_run);
    assert_eq!(res.release_id.as_deref(), Some("1"));
    assert_eq!(
        res.release_url.as_deref(),
        Some("https://github.com/cutver/plugins/releases/tag/v1.3.0")
    );

    let created = mock.created_releases.lock().unwrap();
    assert_eq!(created.len(), 1);
    assert_eq!(created[0].1.name, "Release 1.3.0");
    assert_eq!(created[0].1.body, "## 1.3.0\n\n- Added forge support.");
    assert!(created[0].1.draft);
    assert!(!created[0].1.prerelease);
    assert_eq!(
        created[0].1.target_commitish.as_deref(),
        Some("4f2c1ab8d9e0f1a2b3c4d5e6f7a8b9c0d1e2f3a4")
    );
}

#[test]
fn upsert_release_sets_make_latest_false_for_prerelease() {
    let mock = MockGitHubClient::new();
    let req = ForgeUpsertReleaseRequest {
        root_dir: "/workspace".to_string(),
        version: "1.4.0-rc.1".to_string(),
        tag_name: "v1.4.0-rc.1".to_string(),
        commit_sha: "abc123".to_string(),
        title: None,
        notes: None,
        draft: None,
        prerelease: true,
        dry_run: false,
    };

    handle_upsert_release(&req, &sample_config(), Some("token"), &mock).unwrap();
    let created = mock.created_releases.lock().unwrap();
    assert_eq!(created[0].1.name, "v1.4.0-rc.1");
    assert_eq!(created[0].1.body, "");
    assert!(created[0].1.prerelease);
    assert_eq!(created[0].1.make_latest, Some(MakeLatest::False));
}

#[test]
fn upsert_release_updates_only_changed_fields() {
    let mock = MockGitHubClient::new().with_existing_release(existing_release(
        10,
        "v1.3.0",
        Some("v1.3.0"),
        Some("## 1.3.0\n\n- Old"),
        true,
        false,
        Vec::new(),
    ));
    let req = ForgeUpsertReleaseRequest {
        root_dir: "/workspace".to_string(),
        version: "1.3.0".to_string(),
        tag_name: "v1.3.0".to_string(),
        commit_sha: "abc123".to_string(),
        title: Some("v1.3.0".to_string()),
        notes: Some("## 1.3.0\n\n- New".to_string()),
        draft: Some(false),
        prerelease: false,
        dry_run: false,
    };

    let res = handle_upsert_release(&req, &sample_config(), Some("token"), &mock).unwrap();
    assert!(!res.created);
    assert!(res.changed);
    assert!(!res.dry_run);
    assert_eq!(res.release_id.as_deref(), Some("10"));

    let updated = mock.updated_releases.lock().unwrap();
    assert_eq!(updated.len(), 1);
    assert_eq!(updated[0].2.name, None);
    assert_eq!(updated[0].2.body.as_deref(), Some("## 1.3.0\n\n- New"));
    assert_eq!(updated[0].2.draft, Some(false));
    assert_eq!(updated[0].2.prerelease, None);
    assert_eq!(updated[0].2.target_commitish, None);
}

#[test]
fn upsert_release_is_noop_when_matching_including_crlf_notes() {
    let mock = MockGitHubClient::new().with_existing_release(existing_release(
        10,
        "v1.3.0",
        Some("v1.3.0"),
        Some("## 1.3.0\r\n\r\n- Same"),
        false,
        false,
        Vec::new(),
    ));
    let req = ForgeUpsertReleaseRequest {
        root_dir: "/workspace".to_string(),
        version: "1.3.0".to_string(),
        tag_name: "v1.3.0".to_string(),
        commit_sha: "abc123".to_string(),
        title: None,
        notes: Some("## 1.3.0\n\n- Same".to_string()),
        draft: None,
        prerelease: false,
        dry_run: false,
    };

    let res = handle_upsert_release(&req, &sample_config(), Some("token"), &mock).unwrap();
    assert!(!res.created);
    assert!(!res.changed);
    assert!(!res.dry_run);
    assert_eq!(res.release_id.as_deref(), Some("10"));
    assert!(mock.created_releases.lock().unwrap().is_empty());
    assert!(mock.updated_releases.lock().unwrap().is_empty());
}

#[test]
fn upsert_release_dry_run_never_mutates_remote() {
    let empty_mock = MockGitHubClient::new();
    let req = ForgeUpsertReleaseRequest {
        root_dir: "/workspace".to_string(),
        version: "1.3.0".to_string(),
        tag_name: "v1.3.0".to_string(),
        commit_sha: "abc123".to_string(),
        title: None,
        notes: Some("## 1.3.0".to_string()),
        draft: None,
        prerelease: false,
        dry_run: true,
    };

    let create_plan =
        handle_upsert_release(&req, &sample_config(), Some("token"), &empty_mock).unwrap();
    assert!(create_plan.created);
    assert!(create_plan.changed);
    assert!(create_plan.dry_run);
    assert_eq!(create_plan.release_id, None);
    assert_eq!(create_plan.release_url, None);
    assert!(empty_mock.created_releases.lock().unwrap().is_empty());

    let existing_mock = MockGitHubClient::new().with_existing_release(existing_release(
        11,
        "v1.3.0",
        Some("Old title"),
        Some("## 1.3.0"),
        false,
        false,
        Vec::new(),
    ));
    let update_plan =
        handle_upsert_release(&req, &sample_config(), Some("token"), &existing_mock).unwrap();
    assert!(!update_plan.created);
    assert!(update_plan.changed);
    assert!(update_plan.dry_run);
    assert_eq!(update_plan.release_id.as_deref(), Some("11"));
    assert!(existing_mock.updated_releases.lock().unwrap().is_empty());
}

#[test]
fn sync_notes_updates_when_body_differs() {
    let mock = MockGitHubClient::new().with_existing_release(existing_release(
        20,
        "v1.3.0",
        Some("v1.3.0"),
        Some("## 1.3.0\n\n- Old"),
        false,
        false,
        Vec::new(),
    ));
    let req = ForgeSyncNotesRequest {
        root_dir: "/workspace".to_string(),
        version: "1.3.0".to_string(),
        tag_name: "v1.3.0".to_string(),
        commit_sha: "abc123".to_string(),
        notes: "## 1.3.0\n\n- Updated".to_string(),
        dry_run: false,
        source: Some(".github/releases/v1.3.0.md".to_string()),
    };

    let res = handle_sync_notes(&req, &sample_config(), Some("token"), &mock).unwrap();
    assert!(res.changed);
    assert!(!res.dry_run);
    assert_eq!(res.release_id.as_deref(), Some("20"));
    assert_eq!(mock.updated_releases.lock().unwrap().len(), 1);
    assert_eq!(
        mock.updated_releases.lock().unwrap()[0].2.body.as_deref(),
        Some("## 1.3.0\n\n- Updated")
    );
}

#[test]
fn sync_notes_treats_crlf_and_lf_as_unchanged() {
    let mock = MockGitHubClient::new().with_existing_release(existing_release(
        21,
        "v1.3.0",
        Some("v1.3.0"),
        Some("## 1.3.0\r\n\r\n- Identical"),
        false,
        false,
        Vec::new(),
    ));
    let req = ForgeSyncNotesRequest {
        root_dir: "/workspace".to_string(),
        version: "1.3.0".to_string(),
        tag_name: "v1.3.0".to_string(),
        commit_sha: "abc123".to_string(),
        notes: "## 1.3.0\n\n- Identical".to_string(),
        dry_run: false,
        source: None,
    };

    let res = handle_sync_notes(&req, &sample_config(), Some("token"), &mock).unwrap();
    assert!(!res.changed);
    assert!(!res.dry_run);
    assert!(mock.updated_releases.lock().unwrap().is_empty());
}

#[test]
fn sync_notes_dry_run_reports_change_without_patching() {
    let mock = MockGitHubClient::new().with_existing_release(existing_release(
        22,
        "v1.3.0",
        Some("v1.3.0"),
        Some("Old"),
        false,
        false,
        Vec::new(),
    ));
    let req = ForgeSyncNotesRequest {
        root_dir: "/workspace".to_string(),
        version: "1.3.0".to_string(),
        tag_name: "v1.3.0".to_string(),
        commit_sha: "abc123".to_string(),
        notes: "New".to_string(),
        dry_run: true,
        source: None,
    };

    let res = handle_sync_notes(&req, &sample_config(), Some("token"), &mock).unwrap();
    assert!(res.changed);
    assert!(res.dry_run);
    assert!(mock.updated_releases.lock().unwrap().is_empty());
}

#[test]
fn sync_notes_fails_when_release_missing() {
    let mock = MockGitHubClient::new();
    let req = ForgeSyncNotesRequest {
        root_dir: "/workspace".to_string(),
        version: "1.3.0".to_string(),
        tag_name: "v1.3.0".to_string(),
        commit_sha: "abc123".to_string(),
        notes: "New".to_string(),
        dry_run: false,
        source: None,
    };

    let err = handle_sync_notes(&req, &sample_config(), Some("token"), &mock).unwrap_err();
    assert!(matches!(
        err,
        PluginError::ReleaseNotFound { ref tag, ref repo }
            if tag == "v1.3.0" && repo == "cutver/plugins"
    ));
}

#[test]
fn upload_asset_uploads_new_asset_with_verified_sha256() {
    let bytes = b"release tarball";
    let sha = sha256_digest(bytes).to_ascii_uppercase();
    let mock = MockGitHubClient::new().with_existing_release(existing_release(
        30,
        "v1.3.0",
        Some("v1.3.0"),
        Some("Notes"),
        false,
        false,
        Vec::new(),
    ));
    let req = ForgeUploadAssetRequest {
        root_dir: "/workspace".to_string(),
        tag_name: "v1.3.0".to_string(),
        path: "dist/app.tar.gz".to_string(),
        name: "app.tar.gz".to_string(),
        sha256: sha,
        mode: ForgeAssetConflictMode::Replace,
        dry_run: false,
    };

    let res = handle_upload_asset(&req, &sample_config(), Some("token"), &mock, |_| {
        Ok(bytes.to_vec())
    })
    .unwrap();
    assert!(res.uploaded);
    assert!(!res.skipped);
    assert!(!res.dry_run);
    assert_eq!(res.asset_id.as_deref(), Some("1"));
    assert_eq!(
        res.asset_url.as_deref(),
        Some("https://github.com/cutver/plugins/releases/download/v1.3.0/app.tar.gz")
    );
    assert!(mock.deleted_assets.lock().unwrap().is_empty());
    assert_eq!(mock.uploaded_assets.lock().unwrap().len(), 1);
}

#[test]
fn upload_asset_replace_deletes_existing_before_upload() {
    let bytes = b"replacement tarball";
    let mock = MockGitHubClient::new().with_existing_release(existing_release(
        31,
        "v1.3.0",
        Some("v1.3.0"),
        Some("Notes"),
        false,
        false,
        vec![ReleaseAssetInfo {
            id: 7,
            name: "app.tar.gz".to_string(),
            browser_download_url: Some(
                "https://github.com/cutver/plugins/releases/download/v1.3.0/app.tar.gz".to_string(),
            ),
        }],
    ));
    let req = ForgeUploadAssetRequest {
        root_dir: "/workspace".to_string(),
        tag_name: "v1.3.0".to_string(),
        path: "dist/app.tar.gz".to_string(),
        name: "app.tar.gz".to_string(),
        sha256: sha256_digest(bytes),
        mode: ForgeAssetConflictMode::Replace,
        dry_run: false,
    };

    let res = handle_upload_asset(&req, &sample_config(), Some("token"), &mock, |_| {
        Ok(bytes.to_vec())
    })
    .unwrap();
    assert!(res.uploaded);
    assert!(!res.skipped);
    assert!(!res.dry_run);
    assert_eq!(
        mock.deleted_assets.lock().unwrap().as_slice(),
        &[("cutver/plugins".to_string(), 7)]
    );
    assert_eq!(mock.uploaded_assets.lock().unwrap().len(), 1);
}

#[test]
fn upload_asset_skip_preserves_existing_asset() {
    let bytes = b"new tarball";
    let existing_url = "https://github.com/cutver/plugins/releases/download/v1.3.0/app.tar.gz";
    let mock = MockGitHubClient::new().with_existing_release(existing_release(
        32,
        "v1.3.0",
        Some("v1.3.0"),
        Some("Notes"),
        false,
        false,
        vec![ReleaseAssetInfo {
            id: 9,
            name: "app.tar.gz".to_string(),
            browser_download_url: Some(existing_url.to_string()),
        }],
    ));
    let req = ForgeUploadAssetRequest {
        root_dir: "/workspace".to_string(),
        tag_name: "v1.3.0".to_string(),
        path: "dist/app.tar.gz".to_string(),
        name: "app.tar.gz".to_string(),
        sha256: String::new(),
        mode: ForgeAssetConflictMode::Skip,
        dry_run: false,
    };

    let res = handle_upload_asset(&req, &sample_config(), Some("token"), &mock, |_| {
        Ok(bytes.to_vec())
    })
    .unwrap();
    assert!(!res.uploaded);
    assert!(res.skipped);
    assert!(!res.dry_run);
    assert_eq!(res.asset_id.as_deref(), Some("9"));
    assert_eq!(res.asset_url.as_deref(), Some(existing_url));
    assert!(mock.deleted_assets.lock().unwrap().is_empty());
    assert!(mock.uploaded_assets.lock().unwrap().is_empty());
}

#[test]
fn upload_asset_dry_run_never_deletes_or_uploads() {
    let bytes = b"dry run tarball";
    let existing_url = "https://github.com/cutver/plugins/releases/download/v1.3.0/app.tar.gz";
    let mock = MockGitHubClient::new().with_existing_release(existing_release(
        33,
        "v1.3.0",
        Some("v1.3.0"),
        Some("Notes"),
        false,
        false,
        vec![ReleaseAssetInfo {
            id: 12,
            name: "app.tar.gz".to_string(),
            browser_download_url: Some(existing_url.to_string()),
        }],
    ));
    let req = ForgeUploadAssetRequest {
        root_dir: "/workspace".to_string(),
        tag_name: "v1.3.0".to_string(),
        path: "dist/app.tar.gz".to_string(),
        name: "app.tar.gz".to_string(),
        sha256: sha256_digest(bytes),
        mode: ForgeAssetConflictMode::Replace,
        dry_run: true,
    };

    let res = handle_upload_asset(&req, &sample_config(), Some("token"), &mock, |_| {
        Ok(bytes.to_vec())
    })
    .unwrap();
    assert!(!res.uploaded);
    assert!(!res.skipped);
    assert!(res.dry_run);
    assert_eq!(res.asset_id.as_deref(), Some("12"));
    assert_eq!(res.asset_url.as_deref(), Some(existing_url));
    assert!(mock.deleted_assets.lock().unwrap().is_empty());
    assert!(mock.uploaded_assets.lock().unwrap().is_empty());
}

#[test]
fn upload_asset_rejects_checksum_mismatch() {
    let mock = MockGitHubClient::new();
    let req = ForgeUploadAssetRequest {
        root_dir: "/workspace".to_string(),
        tag_name: "v1.3.0".to_string(),
        path: "dist/app.tar.gz".to_string(),
        name: "app.tar.gz".to_string(),
        sha256: "0000000000000000000000000000000000000000000000000000000000000000".to_string(),
        mode: ForgeAssetConflictMode::Replace,
        dry_run: false,
    };

    let err = handle_upload_asset(&req, &sample_config(), Some("token"), &mock, |_| {
        Ok(b"actual".to_vec())
    })
    .unwrap_err();
    assert!(matches!(err, PluginError::AssetChecksumMismatch { .. }));
    assert!(err.to_string().contains("app.tar.gz"));
    assert!(mock.uploaded_assets.lock().unwrap().is_empty());
}

#[test]
fn upload_asset_rejects_path_traversal_and_empty_path() {
    let mock = MockGitHubClient::new();
    for bad_path in ["../secret.bin", "dist/../../secret.bin", "   "] {
        let req = ForgeUploadAssetRequest {
            root_dir: "/workspace".to_string(),
            tag_name: "v1.3.0".to_string(),
            path: bad_path.to_string(),
            name: "secret.bin".to_string(),
            sha256: String::new(),
            mode: ForgeAssetConflictMode::Replace,
            dry_run: false,
        };

        let err = handle_upload_asset(&req, &sample_config(), Some("token"), &mock, missing_file)
            .unwrap_err();
        assert!(
            matches!(err, PluginError::AssetGlobInvalid { .. }),
            "expected AssetGlobInvalid for `{bad_path}`, got: {err}"
        );
    }
}
