//! Unit tests for Gitea / Forgejo / Codeberg HTTP contract helpers.

use super::*;

#[test]
fn normalizes_api_and_server_urls_without_doubling_suffix() {
    assert_eq!(
        normalize_api_url("  https://codeberg.org/api/v1/  ").unwrap(),
        "https://codeberg.org/api/v1"
    );
    assert_eq!(
        normalize_api_url("http://localhost:3000/api/v1///").unwrap(),
        "http://localhost:3000/api/v1"
    );
    assert_eq!(
        normalize_server_url("https://codeberg.org/").unwrap(),
        "https://codeberg.org/api/v1"
    );
    assert_eq!(
        normalize_server_url("https://gitea.example.com/subpath/").unwrap(),
        "https://gitea.example.com/subpath/api/v1"
    );
    assert_eq!(
        normalize_server_url("https://codeberg.org/api/v1/").unwrap(),
        "https://codeberg.org/api/v1"
    );
}

#[test]
fn rejects_invalid_api_and_server_urls() {
    for invalid in [
        "",
        "   ",
        "codeberg.org",
        "ftp://codeberg.org",
        "https://",
        "http:///api/v1",
    ] {
        assert!(
            normalize_api_url(invalid).is_err(),
            "expected `{invalid}` to be rejected"
        );
        assert!(
            normalize_server_url(invalid).is_err(),
            "expected `{invalid}` to be rejected"
        );
    }
}

#[test]
fn percent_encodes_reserved_query_characters_and_tag_paths() {
    assert_eq!(
        percent_encode_query_value("app-v1.0_x~1.tar.gz"),
        "app-v1.0_x~1.tar.gz"
    );
    assert_eq!(
        percent_encode_query_value("my app+1#2?3%4.zip"),
        "my%20app%2B1%232%3F3%254.zip"
    );
    assert_eq!(
        encode_tag_path("refs/tags/v1.0.0+build.1"),
        "v1.0.0%2Bbuild.1"
    );
    assert_eq!(encode_tag_path("pkg/v1.2.3"), "pkg/v1.2.3");
}

#[test]
fn finds_matching_draft_release_in_list_payload() {
    let body = br#"[
        {"id": 1, "tag_name": "v0.1.0", "name": "v0.1.0", "body": "", "draft": false, "prerelease": false, "html_url": "https://codeberg.org/org/repo/releases/tag/v0.1.0"},
        {"id": 2, "tag_name": "v0.2.0", "name": "v0.2.0", "body": "draft notes", "draft": true, "prerelease": false, "html_url": "https://codeberg.org/org/repo/releases/tag/v0.2.0", "assets": [{"id": 9, "name": "app.tar.gz", "browser_download_url": "https://codeberg.org/org/repo/releases/download/v0.2.0/app.tar.gz"}]}
    ]"#;

    let found = find_matching_release_in_list(body, "v0.2.0")
        .unwrap()
        .expect("draft release should be found");
    assert_eq!(found.id, 2);
    assert!(found.draft);
    assert_eq!(found.body, "draft notes");
    assert_eq!(found.assets.len(), 1);
    assert_eq!(found.assets[0].name, "app.tar.gz");
    assert!(
        find_matching_release_in_list(body, "v9.9.9")
            .unwrap()
            .is_none()
    );
}

#[test]
fn builds_deterministic_multipart_attachment_and_sanitizes_filename() {
    let payload = b"binary\x00content";
    let (boundary_a, body_a) =
        build_multipart_attachment("app\r\n\"name\\1.tar.gz", "application/gzip", payload);
    let (boundary_b, body_b) =
        build_multipart_attachment("app\r\n\"name\\1.tar.gz", "application/gzip", payload);

    assert_eq!(boundary_a, boundary_b);
    assert_eq!(body_a, body_b);
    assert!(boundary_a.starts_with("cutver-boundary-"));

    let expected_prefix = format!(
        "--{boundary_a}\r\n\
         Content-Disposition: form-data; name=\"attachment\"; filename=\"appname1.tar.gz\"\r\n\
         Content-Type: application/gzip\r\n\
         \r\n"
    );
    let expected_suffix = format!("\r\n--{boundary_a}--\r\n");

    assert!(body_a.starts_with(expected_prefix.as_bytes()));
    assert!(body_a.ends_with(expected_suffix.as_bytes()));

    let inner = &body_a[expected_prefix.len()..body_a.len() - expected_suffix.len()];
    assert_eq!(inner, payload);
}

#[test]
fn adjusts_multipart_boundary_when_colliding_with_payload() {
    let payload =
        b"before cutver-boundary-0123456789abcdef and cutver-boundary-0123456789abcdef-1 after";
    let adjusted = select_non_colliding_boundary("cutver-boundary-0123456789abcdef", payload);
    assert_eq!(adjusted, "cutver-boundary-0123456789abcdef-2");
    assert!(!contains_subslice(payload, adjusted.as_bytes()));
}
