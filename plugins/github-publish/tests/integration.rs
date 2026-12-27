use cutver_pdk::PreBumpResponse;
use github_publish::assets::AssetEntry;
use github_publish::client::MockGitHubClient;
use github_publish::error::PluginError;
use github_publish::types::ReleaseResponse;
use github_publish::{invoke_with, invoke_with_fs};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

#[test]
fn end_to_end_pre_bump_and_post_release_lifecycle() {
    let mock = MockGitHubClient::new().with_tag("v0.1.0");
    let mut envs = HashMap::new();
    envs.insert("GITHUB_REPOSITORY".to_string(), "cutver/cutver".to_string());
    envs.insert(
        "GITHUB_PUBLISH_ASSETS".to_string(),
        "dist/cutver-x86_64.tar.gz,dist/cutver-aarch64.tar.gz".to_string(),
    );
    envs.insert("GITHUB_PUBLISH_CHECKSUMS".to_string(), "true".to_string());

    let env_lookup = |key: &str| envs.get(key).cloned();

    // 1. Phase 1: Pre-bump preflight check
    let pre_bump_envelope = r#"{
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

    let pre_res_str = invoke_with(
        pre_bump_envelope,
        Some("gho_test_token_123"),
        &mock,
        env_lookup,
        |_| Err(std::io::Error::new(std::io::ErrorKind::NotFound, "err")),
    )
    .expect("pre-bump invocation should succeed");

    let pre_res: PreBumpResponse = serde_json::from_str(&pre_res_str).unwrap();
    assert!(pre_res.allow, "preflight check must allow bump");
    assert_eq!(pre_res.reason, None);

    // 2. Phase 2: Post-release execution.
    //    `notes` is the entry Cutver already rendered from the project's changelog
    //    template: the plugin publishes it verbatim and never reads the working tree.
    let fs_mock = move |p: &Path| -> Result<Vec<u8>, std::io::Error> {
        let path_str = p.to_string_lossy();
        if path_str.contains("x86_64") {
            Ok(b"x86_64 binary bytes".to_vec())
        } else if path_str.contains("aarch64") {
            Ok(b"aarch64 binary bytes".to_vec())
        } else {
            Err(std::io::Error::new(
                std::io::ErrorKind::NotFound,
                "not found",
            ))
        }
    };

    let rendered_notes = "## v0.2.0\n\n### Features\n- Added official github-publish plugin (#50)\n- Sandboxed asset upload with automatic checksums\n\n### Bug Fixes\n- Fixed preflight verification on Windows MSVC";

    let post_release_envelope = serde_json::json!({
        "protocol": "1",
        "capability": "lifecycle.v1",
        "operation": "on_post_release",
        "payload": {
            "root_dir": ".",
            "version": "0.2.0",
            "tag_name": "v0.2.0",
            "commit_sha": "f00ba41234567890",
            "dry_run": false,
            "notes": rendered_notes,
        }
    })
    .to_string();

    let post_res_str = invoke_with(
        &post_release_envelope,
        Some("gho_test_token_123"),
        &mock,
        env_lookup,
        fs_mock,
    )
    .expect("post-release invocation should succeed");

    let post_res: ReleaseResponse = serde_json::from_str(&post_res_str).unwrap();
    assert_eq!(post_res.tag_name, "v0.2.0");
    assert_eq!(
        post_res.html_url,
        "https://github.com/cutver/cutver/releases/tag/v0.2.0"
    );

    // Verify release created on mock
    let created = mock.created_releases.lock().unwrap();
    assert_eq!(created.len(), 1);
    let (repo, req) = &created[0];
    assert_eq!(repo, "cutver/cutver");
    assert_eq!(req.tag_name, "v0.2.0");
    assert_eq!(req.name, "v0.2.0");
    assert!(
        req.body.starts_with("## v0.2.0"),
        "body must be the rendered entry verbatim, heading included: {}",
        req.body
    );
    assert!(
        req.body
            .contains("Added official github-publish plugin (#50)")
    );
    assert!(
        req.body
            .contains("Fixed preflight verification on Windows MSVC")
    );
    assert!(!req.draft);
    assert!(!req.prerelease);

    // Verify assets uploaded: 2 binaries + 1 checksums.txt
    let uploaded = mock.uploaded_assets.lock().unwrap();
    assert_eq!(uploaded.len(), 3);
    assert_eq!(uploaded[0].1, "cutver-x86_64.tar.gz");
    assert_eq!(uploaded[1].1, "cutver-aarch64.tar.gz");
    assert_eq!(uploaded[2].1, "checksums.txt");

    // Checksums file verification
    let checksums_body = String::from_utf8(uploaded[2].2.clone()).unwrap();
    assert!(checksums_body.contains("cutver-x86_64.tar.gz"));
    assert!(checksums_body.contains("cutver-aarch64.tar.gz"));
}

#[test]
fn pre_bump_collision_stops_release() {
    let mock = MockGitHubClient::new().with_tag("v0.2.0");
    let mut envs = HashMap::new();
    envs.insert("GITHUB_REPOSITORY".to_string(), "cutver/cutver".to_string());

    let pre_bump_envelope = r#"{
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

    let res_str = invoke_with(
        pre_bump_envelope,
        Some("gho_test_token_123"),
        &mock,
        |k| envs.get(k).cloned(),
        |_| Err(std::io::Error::new(std::io::ErrorKind::NotFound, "err")),
    )
    .unwrap();

    let res: PreBumpResponse = serde_json::from_str(&res_str).unwrap();
    assert!(!res.allow);
    assert!(res.reason.unwrap().contains("already exists on remote"));
}

#[test]
fn dry_run_skips_mutating_api_calls() {
    let mock = MockGitHubClient::new();
    let mut envs = HashMap::new();
    envs.insert("GITHUB_REPOSITORY".to_string(), "cutver/cutver".to_string());

    let post_release_envelope = r#"{
        "protocol": "1",
        "capability": "lifecycle.v1",
        "operation": "on_post_release",
        "payload": {
            "root_dir": ".",
            "version": "0.2.0",
            "tag_name": "v0.2.0",
            "commit_sha": "f00ba41234567890",
            "dry_run": true
        }
    }"#;

    let res_str = invoke_with(
        post_release_envelope,
        Some("gho_test_token_123"),
        &mock,
        |k| envs.get(k).cloned(),
        |_| Err(std::io::Error::new(std::io::ErrorKind::NotFound, "err")),
    )
    .unwrap();

    let parsed: serde_json::Value = serde_json::from_str(&res_str).unwrap();
    assert_eq!(parsed, serde_json::json!({ "protocol": "1" }));
    assert_eq!(mock.created_releases.lock().unwrap().len(), 0);
    assert_eq!(mock.uploaded_assets.lock().unwrap().len(), 0);
}

#[test]
fn broken_plugin_config_aborts_before_any_api_call() {
    // GITHUB_REPOSITORY refills `repository` whenever the config block is
    // silently discarded, which used to turn a typo into a live release.
    let mock = MockGitHubClient::new();
    let mut envs = HashMap::new();
    envs.insert("GITHUB_REPOSITORY".to_string(), "cutver/cutver".to_string());

    let envelope = serde_json::json!({
        "protocol": "1",
        "capability": "lifecycle.v1",
        "operation": "on_post_release",
        "payload": {
            "root_dir": ".",
            "version": "0.2.0",
            "tag_name": "v0.2.0",
            "commit_sha": "f00ba41234567890",
            "dry_run": false,
            "notes": "## v0.2.0\n\n- Rendered by the host",
        }
    })
    .to_string();

    let read_file = |path: &Path| -> Result<Vec<u8>, std::io::Error> {
        let name = path.to_string_lossy();
        if name.ends_with("cutver.toml") {
            Ok(b"[plugins.github-publish.config]\nchecksum = true\n".to_vec())
        } else {
            Ok(b"asset bytes".to_vec())
        }
    };

    let err = invoke_with(
        &envelope,
        Some("gho_test_token_123"),
        &mock,
        |k| envs.get(k).cloned(),
        read_file,
    )
    .unwrap_err();

    assert!(
        matches!(err, PluginError::ConfigInvalid { .. }),
        "expected ConfigInvalid, got: {err}"
    );
    assert!(
        err.to_string().contains("checksum"),
        "error must name the offending key: {err}"
    );
    assert_eq!(mock.created_releases.lock().unwrap().len(), 0);
    assert_eq!(mock.uploaded_assets.lock().unwrap().len(), 0);
}

#[test]
fn broken_plugin_config_aborts_pre_bump_before_any_api_call() {
    // GITHUB_REPOSITORY supplies a repository slug, so a silently ignored config
    // would let the preflight pass and the release go out asset-less.
    let mock = MockGitHubClient::new();
    let mut envs = HashMap::new();
    envs.insert("GITHUB_REPOSITORY".to_string(), "cutver/cutver".to_string());

    let envelope = serde_json::json!({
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
    })
    .to_string();

    let read_file = |path: &Path| -> Result<Vec<u8>, std::io::Error> {
        let name = path.to_string_lossy();
        if name.ends_with("cutver.toml") {
            Ok(b"[plugins.github-publish.config]\nchangelog_path = \"CHANGELOG.md\"\n".to_vec())
        } else {
            Ok(b"asset bytes".to_vec())
        }
    };

    let err = invoke_with(
        &envelope,
        Some("gho_test_token_123"),
        &mock,
        |k| envs.get(k).cloned(),
        read_file,
    )
    .unwrap_err();

    assert!(
        matches!(err, PluginError::ConfigKeyRemoved { .. }),
        "expected ConfigKeyRemoved, got: {err}"
    );
    assert!(
        err.to_string().contains("[changelog] path"),
        "error must point at the migration target: {err}"
    );
    assert_eq!(mock.created_releases.lock().unwrap().len(), 0);
    assert_eq!(mock.uploaded_assets.lock().unwrap().len(), 0);
}

#[test]
fn expands_asset_globs_and_uploads_deterministic_checksums() {
    let mock = MockGitHubClient::new();
    let mut envs = HashMap::new();
    envs.insert("GITHUB_REPOSITORY".to_string(), "cutver/cutver".to_string());

    let envelope = serde_json::json!({
        "protocol": "1",
        "capability": "lifecycle.v1",
        "operation": "on_post_release",
        "payload": {
            "root_dir": ".",
            "version": "0.3.0",
            "tag_name": "v0.3.0",
            "commit_sha": "abc1234567890",
            "dry_run": false,
            "notes": "## v0.3.0\n\n- Added asset globs"
        }
    })
    .to_string();

    let read_file = |path: &Path| -> Result<Vec<u8>, std::io::Error> {
        let name = path.to_string_lossy();
        if name.ends_with("cutver.toml") {
            return Ok(
                b"[plugins.github-publish.config]\nassets = [\"dist/*.tar.gz\", \"dist/*.zip\"]\n"
                    .to_vec(),
            );
        }
        Ok(format!("bytes:{name}").into_bytes())
    };

    let list_dir = |dir: &Path| -> Result<Vec<AssetEntry>, std::io::Error> {
        if dir.to_string_lossy().replace('\\', "/") == "./dist" {
            return Ok(vec![
                AssetEntry {
                    path: PathBuf::from("./dist/linux.tar.gz"),
                    is_dir: false,
                },
                AssetEntry {
                    path: PathBuf::from("./dist/windows.zip"),
                    is_dir: false,
                },
                AssetEntry {
                    path: PathBuf::from("./dist/ignore.txt"),
                    is_dir: false,
                },
            ]);
        }
        Err(std::io::Error::new(std::io::ErrorKind::NotFound, "missing"))
    };

    invoke_with_fs(
        &envelope,
        Some("gho_test_token_123"),
        &mock,
        |k| envs.get(k).cloned(),
        read_file,
        list_dir,
    )
    .unwrap();

    let uploaded = mock.uploaded_assets.lock().unwrap();
    let names: Vec<&str> = uploaded.iter().map(|item| item.1.as_str()).collect();
    assert_eq!(names, vec!["linux.tar.gz", "windows.zip", "checksums.txt"]);
    let checksums = String::from_utf8(uploaded[2].2.clone()).unwrap();
    assert!(checksums.contains("linux.tar.gz"));
    assert!(checksums.contains("windows.zip"));
}
