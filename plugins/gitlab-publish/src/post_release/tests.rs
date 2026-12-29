//! Unit tests for the post-release GitLab publishing handler.

use super::*;
use crate::client::MockGitLabClient;
use crate::types::{ReleaseAssets, ReleaseLink, ReleaseLinks};

const RENDERED_NOTES: &str = "## v0.2.0\n\n### Added\n- GitLab publishing";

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

fn private_auth() -> GitLabAuth {
    GitLabAuth::PrivateToken("glpat-test".to_string())
}

#[test]
fn dry_run_does_not_create_release_or_upload_assets() {
    let payload = sample_payload(true);
    let config = PublishConfig {
        project: Some("group/subgroup/repo".to_string()),
        ..Default::default()
    };
    let mock = MockGitLabClient::new();
    let auth = private_auth();

    let result = handle_post_release(&payload, &config, Some(&auth), &mock, |_| {
        Err(std::io::Error::new(std::io::ErrorKind::NotFound, "none"))
    })
    .unwrap();

    assert_eq!(result, None);
    assert_eq!(mock.created_releases.lock().unwrap().len(), 0);
    assert_eq!(mock.uploaded_packages.lock().unwrap().len(), 0);
}

#[test]
fn publishes_release_assets_and_checksums() {
    let payload = sample_payload(false);
    let config = PublishConfig {
        project: Some("group/subgroup/repo".to_string()),
        assets: vec!["dist/app.tar.gz".to_string()],
        checksums: Some(true),
        package_name: "my-releases".to_string(),
        milestones: vec!["0.2.0".to_string()],
        ..Default::default()
    };
    let mock = MockGitLabClient::new();
    let auth = private_auth();

    let file_reader = |path: &Path| -> Result<Vec<u8>, std::io::Error> {
        if path.to_string_lossy().contains("app.tar.gz") {
            return Ok(b"tarball bytes".to_vec());
        }
        Err(std::io::Error::new(std::io::ErrorKind::NotFound, "missing"))
    };

    let release = handle_post_release(&payload, &config, Some(&auth), &mock, file_reader)
        .unwrap()
        .expect("release should be returned");

    assert_eq!(release.tag_name, "v0.2.0");
    assert_eq!(release.assets.links.len(), 2);

    let created = mock.created_releases.lock().unwrap();
    assert_eq!(created.len(), 1);
    assert_eq!(created[0].0, "group/subgroup/repo");
    assert_eq!(created[0].1.description, RENDERED_NOTES);
    assert_eq!(created[0].1.git_ref.as_deref(), Some("c0ffee1234567890"));
    assert_eq!(created[0].1.milestones, vec!["0.2.0"]);

    let uploaded = mock.uploaded_packages.lock().unwrap();
    assert_eq!(uploaded.len(), 2);
    assert_eq!(uploaded[0].package_name, "my-releases");
    assert_eq!(uploaded[0].package_version, "0.2.0");
    assert_eq!(uploaded[0].filename, "app.tar.gz");
    assert_eq!(uploaded[1].filename, "checksums.txt");
    let checksums = String::from_utf8(uploaded[1].bytes.clone()).unwrap();
    assert!(checksums.contains("app.tar.gz"));
}

#[test]
fn missing_or_blank_notes_fail_closed() {
    let config = PublishConfig {
        project: Some("12345".to_string()),
        ..Default::default()
    };
    let mock = MockGitLabClient::new();
    let auth = private_auth();

    let mut missing = sample_payload(false);
    missing.notes = None;
    let err = handle_post_release(&missing, &config, Some(&auth), &mock, |_| {
        Err(std::io::Error::new(std::io::ErrorKind::NotFound, "none"))
    })
    .unwrap_err();
    assert!(matches!(err, PluginError::MissingReleaseNotes));

    let mut blank = sample_payload(false);
    blank.notes = Some("   \n\t ".to_string());
    let err = handle_post_release(&blank, &config, Some(&auth), &mock, |_| {
        Err(std::io::Error::new(std::io::ErrorKind::NotFound, "none"))
    })
    .unwrap_err();
    assert!(matches!(err, PluginError::MissingReleaseNotes));
    assert_eq!(mock.created_releases.lock().unwrap().len(), 0);
}

#[test]
fn resumes_existing_release_on_409_and_skips_linked_assets() {
    let payload = sample_payload(false);
    let config = PublishConfig {
        project: Some("group/repo".to_string()),
        assets: vec!["dist/a.tar.gz".to_string(), "dist/b.tar.gz".to_string()],
        checksums: Some(true),
        ..Default::default()
    };
    let existing = ReleaseResponse {
        tag_name: "v0.2.0".to_string(),
        name: Some("v0.2.0".to_string()),
        description: Some(RENDERED_NOTES.to_string()),
        links: ReleaseLinks {
            self_url: Some("https://gitlab.com/group/repo/-/releases/v0.2.0".to_string()),
        },
        assets: ReleaseAssets {
            links: vec![ReleaseLink {
                id: 7,
                name: "a.tar.gz".to_string(),
                url: "https://gitlab.com/api/v4/projects/group%2Frepo/packages/generic/releases/0.2.0/a.tar.gz".to_string(),
                direct_asset_url: None,
            }],
        },
    };
    let mut mock = MockGitLabClient::new().with_existing_release(existing);
    mock.fail_create_with_409 = true;
    let auth = private_auth();

    let result = handle_post_release(&payload, &config, Some(&auth), &mock, |path| {
        Ok(format!("bytes:{}", path.display()).into_bytes())
    })
    .unwrap()
    .expect("existing release must be returned");

    assert_eq!(result.tag_name, "v0.2.0");
    let uploaded = mock.uploaded_packages.lock().unwrap();
    let names: Vec<&str> = uploaded.iter().map(|item| item.filename.as_str()).collect();
    assert_eq!(names, vec!["b.tar.gz", "checksums.txt"]);
    let checksums = String::from_utf8(uploaded[1].bytes.clone()).unwrap();
    assert!(checksums.contains("a.tar.gz"));
    assert!(checksums.contains("b.tar.gz"));
}
