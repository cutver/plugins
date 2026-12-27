//! Unit tests for GitHub REST HTTP contract helpers.

use super::*;

#[test]
fn percent_encodes_reserved_query_characters() {
    assert_eq!(
        percent_encode_query_value("app-v1.0_x~1.tar.gz"),
        "app-v1.0_x~1.tar.gz"
    );
    assert_eq!(
        percent_encode_query_value("my app+1#2?3%4.zip"),
        "my%20app%2B1%232%3F3%254.zip"
    );
}

#[test]
fn encodes_tag_path_segments_preserving_slashes() {
    assert_eq!(
        encode_tag_path("refs/tags/v1.0.0+build.1"),
        "v1.0.0%2Bbuild.1"
    );
    assert_eq!(encode_tag_path("pkg/v1.2.3"), "pkg/v1.2.3");
}

#[test]
fn cleans_upload_url_template_suffix() {
    let template = "https://uploads.github.com/repos/cutver/plugins/releases/1/assets{?name,label}";
    assert_eq!(
        clean_upload_url(template),
        "https://uploads.github.com/repos/cutver/plugins/releases/1/assets"
    );
    let plain = "https://uploads.github.com/repos/cutver/plugins/releases/1/assets";
    assert_eq!(clean_upload_url(plain), plain);
}

#[test]
fn validates_repository_permissions_fail_closed_on_read_only_tokens() {
    let repo = Repository::parse("cutver/plugins").unwrap();

    assert!(validate_repository_permissions(&repo, br#"{"permissions":{"push":true}}"#).is_ok());
    assert!(
        validate_repository_permissions(&repo, br#"{"permissions":{"admin":true,"push":false}}"#)
            .is_ok()
    );
    assert!(validate_repository_permissions(&repo, br#"{"full_name":"cutver/plugins"}"#).is_ok());

    let err = validate_repository_permissions(
        &repo,
        br#"{"permissions":{"admin":false,"maintain":false,"push":false}}"#,
    )
    .unwrap_err();
    assert!(matches!(err, PluginError::InsufficientPermissions { .. }));
}

#[test]
fn finds_matching_draft_release_in_list_payload() {
    let body = br#"[
        {"id": 1, "tag_name": "v0.1.0", "html_url": "https://example/1", "upload_url": "u1"},
        {"id": 2, "tag_name": "v0.2.0", "html_url": "https://example/2", "upload_url": "u2", "assets": [{"id": 9, "name": "app.tar.gz"}]}
    ]"#;

    let found = find_matching_release_in_list(body, "v0.2.0")
        .unwrap()
        .expect("matching release should be found");
    assert_eq!(found.id, 2);
    assert_eq!(found.assets.len(), 1);
    assert_eq!(found.assets[0].name, "app.tar.gz");
    assert!(
        find_matching_release_in_list(body, "v9.9.9")
            .unwrap()
            .is_none()
    );
}
