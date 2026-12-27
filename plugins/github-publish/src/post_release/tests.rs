//! Unit tests for the post-release publishing handler.

use super::*;
use crate::client::MockGitHubClient;

const RENDERED_NOTES: &str = "## v0.2.0\n\n### Added\n- Support plugins";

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

#[test]
fn dry_run_does_not_call_create_release() {
    let payload = sample_payload(true);
    let config = PublishConfig {
        repository: Some("cutver/plugins".to_string()),
        ..Default::default()
    };
    let mock = MockGitHubClient::new();

    let result = handle_post_release(&payload, &config, Some("token"), &mock, |_| {
        Err(std::io::Error::new(std::io::ErrorKind::NotFound, "none"))
    })
    .unwrap();

    assert_eq!(result, None);
    assert_eq!(mock.created_releases.lock().unwrap().len(), 0);
}

#[test]
fn publishes_payload_notes_verbatim_and_never_reads_a_disk_changelog() {
    let payload = sample_payload(false);
    let config = PublishConfig {
        repository: Some("cutver/plugins".to_string()),
        assets: vec!["dist/app.tar.gz".to_string()],
        checksums: Some(true),
        ..Default::default()
    };
    let mock = MockGitHubClient::new();

    let file_reader = |path: &Path| -> Result<Vec<u8>, std::io::Error> {
        if path.to_string_lossy().contains("dist") {
            return Ok(b"tarball binary content".to_vec());
        }
        Err(std::io::Error::new(std::io::ErrorKind::NotFound, "missing"))
    };

    handle_post_release(&payload, &config, Some("token"), &mock, file_reader).unwrap();

    let releases = mock.created_releases.lock().unwrap();
    assert_eq!(releases.len(), 1);
    let (repo_slug, req) = &releases[0];
    assert_eq!(repo_slug, "cutver/plugins");
    assert_eq!(req.name, "v0.2.0");
    assert_eq!(req.body, RENDERED_NOTES);
    assert!(!req.generate_release_notes);
    assert!(!req.prerelease);
    assert_eq!(req.make_latest, None);

    let assets = mock.uploaded_assets.lock().unwrap();
    assert_eq!(assets.len(), 2);
    assert_eq!(assets[0].1, "app.tar.gz");
    assert_eq!(assets[1].1, "checksums.txt");
    let checksums_str = String::from_utf8(assets[1].2.clone()).unwrap();
    assert!(checksums_str.contains("app.tar.gz"));
}

#[test]
fn missing_notes_fails_closed_and_creates_no_release() {
    let mut payload = sample_payload(false);
    payload.notes = None;
    let config = PublishConfig {
        repository: Some("cutver/plugins".to_string()),
        assets: vec!["dist/app.tar.gz".to_string()],
        checksums: Some(true),
        ..Default::default()
    };
    let mock = MockGitHubClient::new();

    let err = handle_post_release(&payload, &config, Some("token"), &mock, |_| {
        Ok(b"## [0.2.0]\n\n### Added\n- from disk".to_vec())
    })
    .expect_err("absent notes must fail closed");

    assert!(matches!(err, PluginError::MissingReleaseNotes));
    let message = err.to_string();
    assert!(message.contains("[changelog] path"), "message: {message}");
    assert!(message.contains("generate_release_notes = true"));
    assert_eq!(mock.created_releases.lock().unwrap().len(), 0);
    assert_eq!(mock.uploaded_assets.lock().unwrap().len(), 0);
}

#[test]
fn blank_notes_are_treated_as_absent() {
    let mut payload = sample_payload(false);
    payload.notes = Some("  \n\t ".to_string());
    let config = PublishConfig {
        repository: Some("cutver/plugins".to_string()),
        ..Default::default()
    };
    let mock = MockGitHubClient::new();

    let err = handle_post_release(&payload, &config, Some("token"), &mock, |_| {
        Err(std::io::Error::new(std::io::ErrorKind::NotFound, "none"))
    })
    .expect_err("blank notes must fail closed");

    assert!(matches!(err, PluginError::MissingReleaseNotes));
    assert_eq!(mock.created_releases.lock().unwrap().len(), 0);
}

#[test]
fn generate_release_notes_remains_the_explicit_opt_in_when_notes_are_absent() {
    let mut payload = sample_payload(false);
    payload.notes = None;
    let config = PublishConfig {
        repository: Some("cutver/plugins".to_string()),
        generate_release_notes: true,
        ..Default::default()
    };
    let mock = MockGitHubClient::new();

    handle_post_release(&payload, &config, Some("token"), &mock, |_| {
        Err(std::io::Error::new(std::io::ErrorKind::NotFound, "none"))
    })
    .expect("the explicit opt-in must not fail closed");

    let releases = mock.created_releases.lock().unwrap();
    assert_eq!(releases.len(), 1);
    assert_eq!(releases[0].1.body, "");
    assert!(releases[0].1.generate_release_notes);
}

#[test]
fn automatically_marks_prerelease() {
    let mut payload = sample_payload(false);
    payload.version = "1.0.0-rc.1".to_string();
    payload.tag_name = "v1.0.0-rc.1".to_string();
    let config = PublishConfig {
        repository: Some("cutver/plugins".to_string()),
        ..Default::default()
    };
    let mock = MockGitHubClient::new();

    handle_post_release(&payload, &config, Some("token"), &mock, |_| {
        Err(std::io::Error::new(std::io::ErrorKind::NotFound, "none"))
    })
    .unwrap();

    let releases = mock.created_releases.lock().unwrap();
    assert!(releases[0].1.prerelease);
    assert_eq!(releases[0].1.make_latest, Some(MakeLatest::False));
}

#[test]
fn explicit_make_latest_overrides_default_for_stable_release() {
    let payload = sample_payload(false);
    let config = PublishConfig {
        repository: Some("cutver/plugins".to_string()),
        make_latest: Some(MakeLatest::False),
        ..Default::default()
    };
    let mock = MockGitHubClient::new();

    handle_post_release(&payload, &config, Some("token"), &mock, |_| {
        Err(std::io::Error::new(std::io::ErrorKind::NotFound, "none"))
    })
    .unwrap();

    let releases = mock.created_releases.lock().unwrap();
    assert!(!releases[0].1.prerelease);
    assert_eq!(releases[0].1.make_latest, Some(MakeLatest::False));
}
