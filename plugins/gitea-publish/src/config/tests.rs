//! Unit tests for configuration loading, URL normalization, and env precedence.

use super::*;

fn env_from<'a>(pairs: &'a [(&'a str, &'a str)]) -> impl Fn(&str) -> Option<String> + 'a {
    move |key: &str| {
        pairs
            .iter()
            .find(|(k, _)| *k == key)
            .map(|(_, v)| (*v).to_string())
    }
}

fn no_file(_: &Path) -> Result<Vec<u8>, std::io::Error> {
    Err(std::io::Error::new(std::io::ErrorKind::NotFound, "missing"))
}

#[test]
fn token_resolution_follows_precedence_and_skips_blank_values() {
    assert_eq!(
        resolve_token(&env_from(&[
            ("GITEA_TOKEN", "gitea-tok"),
            ("FORGEJO_TOKEN", "forgejo-tok"),
            ("CODEBERG_TOKEN", "codeberg-tok"),
        ])),
        Some("gitea-tok".to_string())
    );
    assert_eq!(
        resolve_token(&env_from(&[
            ("GITEA_TOKEN", "   "),
            ("FORGEJO_TOKEN", "forgejo-tok"),
            ("CODEBERG_TOKEN", "codeberg-tok"),
        ])),
        Some("forgejo-tok".to_string())
    );
    assert_eq!(
        resolve_token(&env_from(&[
            ("GITEA_TOKEN", ""),
            ("FORGEJO_TOKEN", " "),
            ("CODEBERG_TOKEN", " codeberg-tok "),
        ])),
        Some("codeberg-tok".to_string())
    );
    assert_eq!(resolve_token(&env_from(&[])), None);
}

#[test]
fn api_url_precedence_and_server_normalization() {
    let toml_cfg = br#"
[plugins.gitea-publish.config]
api_url = "https://custom.gitea.local/api/v1/"
repository = "cfg/repo"
"#;
    let cfg = load_config(
        ".",
        env_from(&[
            ("GITEA_API_URL", "https://env-gitea.local/api/v1"),
            ("FORGEJO_API_URL", "https://env-forgejo.local/api/v1"),
            ("GITEA_SERVER_URL", "https://gitea-srv.local"),
            ("FORGEJO_SERVER_URL", "https://forgejo-srv.local"),
            ("GITEA_REPOSITORY", "env/repo"),
        ]),
        |_| Ok(toml_cfg.to_vec()),
    )
    .unwrap();
    assert_eq!(
        cfg.api_url.as_deref(),
        Some("https://custom.gitea.local/api/v1")
    );
    assert_eq!(cfg.repository.as_deref(), Some("cfg/repo"));

    // GITEA_API_URL > FORGEJO_API_URL > GITEA_SERVER_URL > FORGEJO_SERVER_URL
    let cfg = load_config(
        ".",
        env_from(&[
            ("GITEA_API_URL", "https://env-gitea.local/api/v1/"),
            ("FORGEJO_API_URL", "https://env-forgejo.local/api/v1"),
            ("GITEA_SERVER_URL", "https://gitea-srv.local"),
        ]),
        no_file,
    )
    .unwrap();
    assert_eq!(
        cfg.api_url.as_deref(),
        Some("https://env-gitea.local/api/v1")
    );

    let cfg = load_config(
        ".",
        env_from(&[
            ("FORGEJO_API_URL", "https://env-forgejo.local/api/v1/"),
            ("GITEA_SERVER_URL", "https://gitea-srv.local"),
        ]),
        no_file,
    )
    .unwrap();
    assert_eq!(
        cfg.api_url.as_deref(),
        Some("https://env-forgejo.local/api/v1")
    );

    let cfg = load_config(
        ".",
        env_from(&[
            ("GITEA_SERVER_URL", "https://gitea-srv.local/"),
            ("FORGEJO_SERVER_URL", "https://forgejo-srv.local"),
        ]),
        no_file,
    )
    .unwrap();
    assert_eq!(
        cfg.api_url.as_deref(),
        Some("https://gitea-srv.local/api/v1")
    );

    let cfg = load_config(
        ".",
        env_from(&[("FORGEJO_SERVER_URL", "https://codeberg.org/api/v1/")]),
        no_file,
    )
    .unwrap();
    assert_eq!(cfg.api_url.as_deref(), Some("https://codeberg.org/api/v1"));
}

#[test]
fn missing_api_url_fails_closed() {
    let cfg = load_config(".", env_from(&[]), no_file).unwrap();
    let err = resolve_api_url(&cfg).unwrap_err();
    assert!(matches!(err, PluginError::MissingApiUrl));
    let msg = err.to_string();
    assert!(msg.contains("api_url"));
    assert!(msg.contains("GITEA_API_URL"));
    assert!(msg.contains("FORGEJO_API_URL"));
    assert!(msg.contains("GITEA_SERVER_URL"));
    assert!(msg.contains("FORGEJO_SERVER_URL"));
    assert!(msg.contains("https://codeberg.org/api/v1"));
}

#[test]
fn repository_env_precedence() {
    let cfg = load_config(
        ".",
        env_from(&[
            ("GITEA_REPOSITORY", "gitea/repo"),
            ("FORGEJO_REPOSITORY", "forgejo/repo"),
            ("GITHUB_REPOSITORY", "github/repo"),
        ]),
        no_file,
    )
    .unwrap();
    assert_eq!(cfg.repository.as_deref(), Some("gitea/repo"));

    let cfg = load_config(
        ".",
        env_from(&[
            ("FORGEJO_REPOSITORY", "forgejo/repo"),
            ("GITHUB_REPOSITORY", "github/repo"),
        ]),
        no_file,
    )
    .unwrap();
    assert_eq!(cfg.repository.as_deref(), Some("forgejo/repo"));

    let cfg = load_config(
        ".",
        env_from(&[("GITHUB_REPOSITORY", "github/repo")]),
        no_file,
    )
    .unwrap();
    assert_eq!(cfg.repository.as_deref(), Some("github/repo"));
}

#[test]
fn applies_publish_env_overrides_and_rejects_invalid_bools() {
    let cfg = load_config(
        ".",
        env_from(&[
            ("GITEA_PUBLISH_ASSETS", "dist/*.tar.gz, dist/*.zip, "),
            ("GITEA_PUBLISH_DRAFT", "true"),
            ("GITEA_PUBLISH_CHECKSUMS", "0"),
            ("GITEA_PUBLISH_TITLE", "Release {version}"),
        ]),
        no_file,
    )
    .unwrap();
    assert_eq!(cfg.assets, vec!["dist/*.tar.gz", "dist/*.zip"]);
    assert!(cfg.draft);
    assert_eq!(cfg.checksums, Some(false));
    assert_eq!(cfg.title_template, "Release {version}");

    let err = load_config(".", env_from(&[("GITEA_PUBLISH_DRAFT", "maybe")]), no_file).unwrap_err();
    assert!(matches!(err, PluginError::InvalidEnvValue { .. }));
}

#[test]
fn falls_back_to_defaults_when_file_or_section_missing() {
    let defaults = load_config(".", env_from(&[]), no_file).unwrap();
    assert_eq!(defaults, PublishConfig::default());

    let no_section = b"[package]\nname = \"demo\"\n";
    let defaults = load_config(".", env_from(&[]), |_| Ok(no_section.to_vec())).unwrap();
    assert_eq!(defaults, PublishConfig::default());
}

#[test]
fn fails_closed_on_malformed_wrong_shape_or_unknown_key() {
    let bad_toml = b"[plugins.gitea-publish.config\napi_url = ";
    assert!(matches!(
        load_config(".", env_from(&[]), |_| Ok(bad_toml.to_vec())).unwrap_err(),
        PluginError::ConfigParse { .. }
    ));

    let wrong_shape = b"[plugins.gitea-publish]\nconfig = \"not-a-table\"\n";
    assert!(matches!(
        load_config(".", env_from(&[]), |_| Ok(wrong_shape.to_vec())).unwrap_err(),
        PluginError::ConfigShape { .. }
    ));

    let unknown_key = b"[plugins.gitea-publish.config]\nchecksum = true\n";
    assert!(matches!(
        load_config(".", env_from(&[]), |_| Ok(unknown_key.to_vec())).unwrap_err(),
        PluginError::ConfigInvalid { .. }
    ));
}
