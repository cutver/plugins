//! Unit tests for the post-release publishing handler.

use super::*;
use crate::client::MockGiteaClient;
use crate::types::ReleaseAssetInfo;
use std::path::PathBuf;

const RENDERED_NOTES: &str = "## v0.2.0\n\n### Added\n- Support Forgejo";

fn sample_payload(dry_run: bool) -> PostReleasePayload {
    PostReleasePayload {
        root_dir: ".".to_string(),
        version: "0.2.0".to_string(),
        tag_name: "v0.2.0".to_string(),
        commit_sha: "c0ffee1234567890".to_string(),
        dry_run,
        notes: Some(RENDERED_NOTES.to_string()),
    }
}

fn base_config() -> PublishConfig {
    PublishConfig {
        api_url: Some("https://codeberg.org/api/v1".to_string()),
        repository: Some("cutver/plugins".to_string()),
        ..Default::default()
    }
}

#[test]
fn dry_run_performs_no_remote_mutations() {
    let payload = sample_payload(true);
    let config = base_config();
    let mock = MockGiteaClient::new();

    let result = handle_post_release(&payload, &config, Some("token"), &mock, |_| {
        Err(std::io::Error::new(std::io::ErrorKind::NotFound, "none"))
    })
    .unwrap();

    assert_eq!(result, None);
    assert!(mock.created_releases.lock().unwrap().is_empty());
    assert!(mock.uploaded_assets.lock().unwrap().is_empty());
}

#[test]
fn fails_closed_when_token_api_url_or_notes_missing() {
    let payload = sample_payload(false);
    let mock = MockGiteaClient::new();

    let err = handle_post_release(&payload, &base_config(), None, &mock, |_| {
        Err(std::io::Error::new(std::io::ErrorKind::NotFound, "none"))
    })
    .unwrap_err();
    assert!(matches!(err, PluginError::MissingToken));

    let no_api = PublishConfig {
        api_url: None,
        ..base_config()
    };
    let err = handle_post_release(&payload, &no_api, Some("token"), &mock, |_| {
        Err(std::io::Error::new(std::io::ErrorKind::NotFound, "none"))
    })
    .unwrap_err();
    assert!(matches!(err, PluginError::MissingApiUrl));

    let mut missing_notes = sample_payload(false);
    missing_notes.notes = Some("  \n ".to_string());
    let err = handle_post_release(&missing_notes, &base_config(), Some("token"), &mock, |_| {
        Err(std::io::Error::new(std::io::ErrorKind::NotFound, "none"))
    })
    .unwrap_err();
    assert!(matches!(err, PluginError::MissingReleaseNotes));
}

#[test]
fn publishes_release_expands_globs_and_attaches_checksums() {
    let payload = sample_payload(false);
    let config = PublishConfig {
        assets: vec!["dist/*.tar.gz".to_string()],
        ..base_config()
    };
    let mock = MockGiteaClient::new();

    let list_dir = |dir: &Path| -> Result<Vec<AssetEntry>, std::io::Error> {
        if dir.to_string_lossy().replace('\\', "/") == "./dist" {
            return Ok(vec![
                AssetEntry {
                    path: PathBuf::from("./dist/b.tar.gz"),
                    is_dir: false,
                },
                AssetEntry {
                    path: PathBuf::from("./dist/a.tar.gz"),
                    is_dir: false,
                },
            ]);
        }
        Err(std::io::Error::new(std::io::ErrorKind::NotFound, "none"))
    };

    handle_post_release_with_fs(
        &payload,
        &config,
        Some("token"),
        &mock,
        |path| Ok(format!("bytes:{}", path.display()).into_bytes()),
        list_dir,
    )
    .unwrap();

    let created = mock.created_releases.lock().unwrap();
    assert_eq!(created.len(), 1);
    assert_eq!(created[0].1.body, RENDERED_NOTES);
    assert!(!created[0].1.prerelease);

    let uploaded = mock.uploaded_assets.lock().unwrap();
    let names: Vec<&str> = uploaded.iter().map(|item| item.1.as_str()).collect();
    assert_eq!(names, vec!["a.tar.gz", "b.tar.gz", "checksums.txt"]);
    let checksums = String::from_utf8(uploaded[2].2.clone()).unwrap();
    assert!(checksums.contains("a.tar.gz"));
    assert!(checksums.contains("b.tar.gz"));
}

#[test]
fn resumes_on_409_or_422_and_skips_existing_assets() {
    for status in [409u16, 422u16] {
        let payload = sample_payload(false);
        let config = PublishConfig {
            assets: vec!["dist/a.tar.gz".to_string(), "dist/b.tar.gz".to_string()],
            checksums: Some(true),
            ..base_config()
        };
        let existing = ReleaseResponse {
            id: 77,
            tag_name: "v0.2.0".to_string(),
            name: "v0.2.0".to_string(),
            body: RENDERED_NOTES.to_string(),
            draft: false,
            prerelease: false,
            html_url: "https://codeberg.org/cutver/plugins/releases/tag/v0.2.0".to_string(),
            upload_url: String::new(),
            assets: vec![ReleaseAssetInfo {
                id: 1,
                name: "a.tar.gz".to_string(),
                browser_download_url: String::new(),
            }],
        };
        let mut mock = MockGiteaClient::new().with_existing_release(existing);
        mock.fail_create_with_status = Some(status);

        let result = handle_post_release(&payload, &config, Some("token"), &mock, |_| {
            Ok(b"payload".to_vec())
        })
        .unwrap()
        .expect("existing release must be reused");

        assert_eq!(result.id, 77);
        let uploaded = mock.uploaded_assets.lock().unwrap();
        let names: Vec<&str> = uploaded.iter().map(|item| item.1.as_str()).collect();
        assert_eq!(names, vec!["b.tar.gz", "checksums.txt"]);
    }
}

#[test]
fn reuses_existing_draft_without_creating_duplicate() {
    let payload = sample_payload(false);
    let config = PublishConfig {
        draft: true,
        assets: vec!["dist/a.tar.gz".to_string()],
        checksums: Some(false),
        ..base_config()
    };
    let existing = ReleaseResponse {
        id: 88,
        tag_name: "v0.2.0".to_string(),
        name: "v0.2.0".to_string(),
        body: RENDERED_NOTES.to_string(),
        draft: true,
        prerelease: false,
        html_url: "https://codeberg.org/cutver/plugins/releases/tag/v0.2.0".to_string(),
        upload_url: String::new(),
        assets: Vec::new(),
    };
    let mock = MockGiteaClient::new().with_existing_release(existing);

    let result = handle_post_release(&payload, &config, Some("token"), &mock, |_| {
        Ok(b"payload".to_vec())
    })
    .unwrap()
    .expect("existing draft must be reused");

    assert_eq!(result.id, 88);
    assert!(mock.created_releases.lock().unwrap().is_empty());
    let uploaded = mock.uploaded_assets.lock().unwrap();
    assert_eq!(uploaded.len(), 1);
    assert_eq!(uploaded[0].1, "a.tar.gz");
}
