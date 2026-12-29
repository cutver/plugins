//! Unit tests for the GitHub client contract and mock implementation.

use super::*;

#[test]
fn cleans_github_upload_url_template() {
    let template = "https://uploads.github.com/repos/cutver/plugins/releases/1/assets{?name,label}";
    assert_eq!(
        clean_upload_url(template),
        "https://uploads.github.com/repos/cutver/plugins/releases/1/assets"
    );

    let plain = "https://uploads.github.com/repos/cutver/plugins/releases/1/assets";
    assert_eq!(clean_upload_url(plain), plain);
}

#[test]
fn mock_client_records_releases_and_assets() {
    let mock = MockGitHubClient::new().with_tag("v0.1.0");
    let repo = Repository::parse("cutver/plugins").unwrap();

    assert!(mock.check_repository_access(&repo).is_ok());
    assert!(mock.tag_exists(&repo, "v0.1.0").unwrap());
    assert!(!mock.tag_exists(&repo, "v0.2.0").unwrap());

    let req = CreateReleaseRequest {
        tag_name: "v0.2.0".to_string(),
        target_commitish: Some("abcdef1".to_string()),
        name: "v0.2.0".to_string(),
        body: "Notes".to_string(),
        draft: false,
        prerelease: false,
        make_latest: None,
        generate_release_notes: false,
        discussion_category_name: None,
    };

    let res = mock.create_release(&repo, &req).unwrap();
    assert_eq!(res.id, 1);
    assert_eq!(res.tag_name, "v0.2.0");

    let asset = AssetFile {
        path: "dist/app.tar.gz".to_string(),
        filename: "app.tar.gz".to_string(),
        bytes: b"archive bytes".to_vec(),
        content_type: "application/gzip".to_string(),
    };

    mock.upload_asset(&res.upload_url, &asset).unwrap();
    assert_eq!(mock.uploaded_assets.lock().unwrap().len(), 1);
    let found = mock.find_release_by_tag(&repo, "v0.2.0").unwrap().unwrap();
    assert_eq!(found.assets.len(), 1);
    assert_eq!(found.assets[0].name, "app.tar.gz");
    assert_eq!(
        found.assets[0].browser_download_url.as_deref(),
        Some("https://github.com/cutver/plugins/releases/download/v0.2.0/app.tar.gz")
    );
}

#[test]
fn mock_client_updates_releases_and_replaces_assets() {
    let mock = MockGitHubClient::new();
    let repo = Repository::parse("cutver/plugins").unwrap();

    let created = mock
        .create_release(
            &repo,
            &CreateReleaseRequest {
                tag_name: "v1.0.0".to_string(),
                target_commitish: Some("abc123".to_string()),
                name: "v1.0.0".to_string(),
                body: "Initial notes".to_string(),
                draft: true,
                prerelease: false,
                make_latest: None,
                generate_release_notes: false,
                discussion_category_name: None,
            },
        )
        .unwrap();
    assert_eq!(created.name.as_deref(), Some("v1.0.0"));
    assert_eq!(created.body.as_deref(), Some("Initial notes"));
    assert!(created.draft);

    let updated = mock
        .update_release(
            &repo,
            created.id,
            &UpdateReleaseRequest {
                body: Some("Updated notes".to_string()),
                draft: Some(false),
                ..Default::default()
            },
        )
        .unwrap();
    assert_eq!(updated.body.as_deref(), Some("Updated notes"));
    assert!(!updated.draft);
    assert_eq!(mock.updated_releases.lock().unwrap().len(), 1);

    let uploaded = mock
        .upload_asset_returning(
            &created.upload_url,
            &AssetFile {
                path: "dist/app.tar.gz".to_string(),
                filename: "app.tar.gz".to_string(),
                bytes: b"v1".to_vec(),
                content_type: "application/gzip".to_string(),
            },
        )
        .unwrap();
    assert_eq!(uploaded.id, 1);
    assert_eq!(uploaded.name, "app.tar.gz");
    assert_eq!(
        uploaded.browser_download_url.as_deref(),
        Some("https://github.com/cutver/plugins/releases/download/v1.0.0/app.tar.gz")
    );

    mock.delete_asset(&repo, uploaded.id).unwrap();
    assert_eq!(
        mock.deleted_assets.lock().unwrap().as_slice(),
        &[("cutver/plugins".to_string(), 1)]
    );
    let after_delete = mock.find_release_by_tag(&repo, "v1.0.0").unwrap().unwrap();
    assert!(after_delete.assets.is_empty());
}
