//! Unit tests for `gitlab-publish` configuration loading and validation.

use super::*;

fn read_toml(content: &'static str) -> impl Fn(&Path) -> Result<Vec<u8>, std::io::Error> {
    move |_| Ok(content.as_bytes().to_vec())
}

fn missing_file(_: &Path) -> Result<Vec<u8>, std::io::Error> {
    Err(std::io::Error::new(std::io::ErrorKind::NotFound, "missing"))
}

#[test]
fn missing_file_falls_back_to_defaults_and_env() {
    let env = |key: &str| match key {
        "CI_PROJECT_ID" => Some("42".to_string()),
        "CI_PROJECT_PATH" => Some("group/repo".to_string()),
        "CI_API_V4_URL" => Some("https://gitlab.example/api/v4/".to_string()),
        "GITLAB_PUBLISH_ASSETS" => Some("dist/*.tar.gz, dist/checksums.sig".to_string()),
        "GITLAB_PUBLISH_CHECKSUMS" => Some("false".to_string()),
        "GITLAB_PUBLISH_TITLE" => Some("Release {version}".to_string()),
        "GITLAB_PUBLISH_PACKAGE_NAME" => Some("my-releases".to_string()),
        _ => None,
    };

    let cfg = load_config(".", env, missing_file).unwrap();
    assert_eq!(cfg.project.as_deref(), Some("42"));
    assert_eq!(
        cfg.api_url.as_deref(),
        Some("https://gitlab.example/api/v4")
    );
    assert_eq!(cfg.assets, vec!["dist/*.tar.gz", "dist/checksums.sig"]);
    assert_eq!(cfg.checksums, Some(false));
    assert_eq!(cfg.title_template, "Release {version}");
    assert_eq!(cfg.package_name, "my-releases");
}

#[test]
fn config_project_and_api_url_take_precedence_over_env() {
    let toml = r#"
[plugins.gitlab-publish.config]
project = "group/subgroup/app"
api_url = "https://selfhosted.example/api/v4/"
assets = ["dist/app.tar.gz"]
checksums = true
title_template = "App {version}"
package_name = "app_bins"
milestones = ["v1.0"]
ref_name = "main"
"#;
    let env = |key: &str| match key {
        "GITLAB_PROJECT" => Some("other/repo".to_string()),
        "GITLAB_API_URL" => Some("https://env.example/api/v4".to_string()),
        _ => None,
    };

    let cfg = load_config(".", env, read_toml(toml)).unwrap();
    assert_eq!(cfg.project.as_deref(), Some("group/subgroup/app"));
    assert_eq!(
        cfg.api_url.as_deref(),
        Some("https://selfhosted.example/api/v4")
    );
    assert_eq!(cfg.assets, vec!["dist/app.tar.gz"]);
    assert_eq!(cfg.checksums, Some(true));
    assert_eq!(cfg.title_template, "App {version}");
    assert_eq!(cfg.package_name, "app_bins");
    assert_eq!(cfg.milestones, vec!["v1.0"]);
    assert_eq!(cfg.ref_name.as_deref(), Some("main"));
}

#[test]
fn rejects_unknown_keys_and_malformed_toml_and_wrong_shape() {
    let unknown = r#"
[plugins.gitlab-publish.config]
checksum = true
"#;
    assert!(matches!(
        load_config(".", |_| None, read_toml(unknown)).unwrap_err(),
        PluginError::ConfigInvalid { .. }
    ));

    let malformed = "[plugins.gitlab-publish.config\nproject = \"a/b\"";
    assert!(matches!(
        load_config(".", |_| None, read_toml(malformed)).unwrap_err(),
        PluginError::ConfigParse { .. }
    ));

    let wrong_shape = r#"
[plugins.gitlab-publish]
config = "not-a-table"
"#;
    assert!(matches!(
        load_config(".", |_| None, read_toml(wrong_shape)).unwrap_err(),
        PluginError::ConfigShape { ref key, .. } if key == "plugins.gitlab-publish.config"
    ));
}

#[test]
fn rejects_invalid_package_name_from_config_or_env() {
    let bad_toml = r#"
[plugins.gitlab-publish.config]
package_name = "bad/name"
"#;
    assert!(matches!(
        load_config(".", |_| None, read_toml(bad_toml)).unwrap_err(),
        PluginError::InvalidPackageName(_)
    ));

    let env = |key: &str| match key {
        "GITLAB_PUBLISH_PACKAGE_NAME" => Some("bad package".to_string()),
        _ => None,
    };
    assert!(matches!(
        load_config(".", env, missing_file).unwrap_err(),
        PluginError::InvalidPackageName(_)
    ));
}

#[test]
fn rejects_invalid_api_url_and_invalid_checksums_env() {
    let bad_url = r#"
[plugins.gitlab-publish.config]
api_url = "gitlab.example/api/v4"
"#;
    assert!(matches!(
        load_config(".", |_| None, read_toml(bad_url)).unwrap_err(),
        PluginError::InvalidApiUrl(_)
    ));

    let env = |key: &str| match key {
        "GITLAB_PUBLISH_CHECKSUMS" => Some("maybe".to_string()),
        _ => None,
    };
    assert!(matches!(
        load_config(".", env, missing_file).unwrap_err(),
        PluginError::InvalidEnvValue { .. }
    ));
}

#[test]
fn unreadable_or_non_utf8_config_fails_closed() {
    let err = load_config(
        ".",
        |_| None,
        |_| {
            Err(std::io::Error::new(
                std::io::ErrorKind::PermissionDenied,
                "denied",
            ))
        },
    )
    .unwrap_err();
    assert!(matches!(err, PluginError::ConfigUnreadable { .. }));

    let err = load_config(".", |_| None, |_| Ok(vec![0xff, 0xfe])).unwrap_err();
    assert!(matches!(err, PluginError::ConfigUnreadable { .. }));
}
