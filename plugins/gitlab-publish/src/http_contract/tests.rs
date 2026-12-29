//! Unit tests for GitLab REST API v4 HTTP contract helpers.

use super::*;

#[test]
fn resolves_api_base_precedence_and_trims_trailing_slash() {
    let env_both = |key: &str| match key {
        "GITLAB_API_URL" => Some("https://gitlab.internal/api/v4/".to_string()),
        "CI_API_V4_URL" => Some("https://ci.internal/api/v4/".to_string()),
        _ => None,
    };

    assert_eq!(
        resolve_api_base(Some("https://override.example/api/v4///"), &env_both).unwrap(),
        "https://override.example/api/v4"
    );
    assert_eq!(
        resolve_api_base(None, &env_both).unwrap(),
        "https://gitlab.internal/api/v4"
    );

    let env_ci_only = |key: &str| match key {
        "CI_API_V4_URL" => Some("https://ci.internal/api/v4/".to_string()),
        _ => None,
    };
    assert_eq!(
        resolve_api_base(None, &env_ci_only).unwrap(),
        "https://ci.internal/api/v4"
    );

    assert_eq!(resolve_api_base(None, &|_| None).unwrap(), DEFAULT_API_BASE);
}

#[test]
fn rejects_non_http_api_base_urls() {
    assert!(normalize_api_base("ftp://gitlab.example/api/v4").is_err());
    assert!(normalize_api_base("gitlab.example/api/v4").is_err());
    assert!(normalize_api_base("https://").is_err());
    assert!(normalize_api_base("").is_err());
    assert_eq!(
        normalize_api_base("http://localhost:8080/api/v4/").unwrap(),
        "http://localhost:8080/api/v4"
    );
}

#[test]
fn encodes_project_and_tag_paths() {
    assert_eq!(encode_project_path("12345"), "12345");
    assert_eq!(
        encode_project_path("group/subgroup/repo"),
        "group%2Fsubgroup%2Frepo"
    );
    assert_eq!(encode_tag_path("v1.2.3"), "v1.2.3");
    assert_eq!(encode_tag_path("refs/tags/pkg/v1.2.3"), "pkg%2Fv1.2.3");
    assert_eq!(encode_tag_path("v1.2.3+build.1"), "v1.2.3%2Bbuild.1");
}

#[test]
fn derives_generic_package_version() {
    assert_eq!(derive_package_version("v1.2.3"), "1.2.3");
    assert_eq!(derive_package_version("1.2.3"), "1.2.3");
    assert_eq!(derive_package_version("app-v2.0.0-rc.1"), "2.0.0-rc.1");
    assert_eq!(
        derive_package_version("my-pkg-v0.1.0+build.5"),
        "0.1.0+build.5"
    );
    assert_eq!(derive_package_version("pkg/v1.0.0"), "pkg-v1.0.0");
    assert_eq!(derive_package_version("v"), "0.0.0");
    assert_eq!(derive_package_version(""), "0.0.0");
    assert_eq!(derive_package_version("app-v"), "0.0.0");
}

#[test]
fn builds_generic_package_url_with_encoded_components() {
    let project = ProjectRef::parse("org/sub/service").unwrap();
    let url = generic_package_url(
        "https://gitlab.example/api/v4/",
        &project,
        "releases",
        "1.2.3+build.1",
        "my app.tar.gz",
    );
    assert_eq!(
        url,
        "https://gitlab.example/api/v4/projects/org%2Fsub%2Fservice/packages/generic/releases/1.2.3%2Bbuild.1/my%20app.tar.gz"
    );
}

#[test]
fn normalizes_line_endings_to_lf() {
    assert_eq!(
        normalize_line_endings("line1\r\nline2\rline3\nline4"),
        "line1\nline2\nline3\nline4"
    );
}
