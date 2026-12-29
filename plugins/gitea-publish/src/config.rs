//! Configuration loader and credential/endpoint resolvers for `gitea-publish`.

use crate::error::PluginError;
use crate::http_contract::{normalize_api_url, normalize_server_url};
use crate::types::PublishConfig;
use std::path::Path;

/// Plugin key inside `cutver.toml`'s `[plugins]` table.
const PLUGIN_KEY: &str = "gitea-publish";

/// Key holding the plugin configuration block.
const CONFIG_KEY: &str = "config";

/// Dotted path of the plugin's configuration block.
const CONFIG_PREFIX: &str = "plugins.gitea-publish";

/// Environment variable names checked in precedence order for authentication tokens.
const TOKEN_ENV_VARS: &[&str] = &["GITEA_TOKEN", "FORGEJO_TOKEN", "CODEBERG_TOKEN"];

/// Environment variable names checked in precedence order for repository slugs.
const REPOSITORY_ENV_VARS: &[&str] = &[
    "GITEA_REPOSITORY",
    "FORGEJO_REPOSITORY",
    "GITHUB_REPOSITORY",
];

/// Resolves the authentication token using `GITEA_TOKEN` -> `FORGEJO_TOKEN` -> `CODEBERG_TOKEN`.
pub fn resolve_token<F>(env_lookup: &F) -> Option<String>
where
    F: Fn(&str) -> Option<String>,
{
    TOKEN_ENV_VARS.iter().find_map(|key| {
        env_lookup(key)
            .map(|value| value.trim().to_string())
            .filter(|value| !value.is_empty())
    })
}

/// Validates and returns the effective API base URL, failing closed when unset.
pub fn resolve_api_url(config: &PublishConfig) -> Result<String, PluginError> {
    let Some(raw) = config
        .api_url
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
    else {
        return Err(PluginError::MissingApiUrl);
    };
    normalize_api_url(raw)
}

/// Loads effective configuration from `<root_dir>/cutver.toml` through the
/// injected `read_file`, then applies environment fallbacks and overrides.
///
/// A missing file or missing `[plugins.gitea-publish.config]` falls back to defaults.
/// Malformed TOML, unreadable or non-UTF-8 files, wrong table shapes, unknown keys,
/// and invalid URLs fail closed.
pub fn load_config<F, R>(
    root_dir: &str,
    env_lookup: F,
    read_file: R,
) -> Result<PublishConfig, PluginError>
where
    F: Fn(&str) -> Option<String>,
    R: Fn(&Path) -> Result<Vec<u8>, std::io::Error>,
{
    let path = Path::new(root_dir).join("cutver.toml");
    let mut config = match read_optional_table(&path, &read_file)? {
        Some(table) => config_from_table(&path, table)?,
        None => PublishConfig::default(),
    };
    apply_env_overrides(&mut config, &env_lookup)?;
    Ok(config)
}

fn read_optional_table<R>(path: &Path, read_file: &R) -> Result<Option<toml::Table>, PluginError>
where
    R: Fn(&Path) -> Result<Vec<u8>, std::io::Error>,
{
    let Some(content) = read_optional_text(path, read_file)? else {
        return Ok(None);
    };
    let document: toml::Table = content.parse().map_err(|source| PluginError::ConfigParse {
        path: path.display().to_string(),
        source,
    })?;

    let Some(plugins) = table_entry(&document, "", "plugins", path)? else {
        return Ok(None);
    };
    let Some(plugin) = table_entry(plugins, "plugins", PLUGIN_KEY, path)? else {
        return Ok(None);
    };
    let Some(config) = table_entry(plugin, CONFIG_PREFIX, CONFIG_KEY, path)? else {
        return Ok(None);
    };

    Ok(Some(config.clone()))
}

fn table_entry<'a>(
    parent: &'a toml::Table,
    prefix: &str,
    key: &str,
    path: &Path,
) -> Result<Option<&'a toml::Table>, PluginError> {
    let Some(value) = parent.get(key) else {
        return Ok(None);
    };
    let Some(table) = value.as_table() else {
        return Err(PluginError::ConfigShape {
            path: path.display().to_string(),
            key: join_key(prefix, key),
        });
    };
    Ok(Some(table))
}

fn join_key(prefix: &str, key: &str) -> String {
    if prefix.is_empty() {
        return key.to_string();
    }
    format!("{prefix}.{key}")
}

fn read_optional_text<R>(path: &Path, read_file: &R) -> Result<Option<String>, PluginError>
where
    R: Fn(&Path) -> Result<Vec<u8>, std::io::Error>,
{
    let bytes = match read_file(path) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => {
            return Err(PluginError::ConfigUnreadable {
                path: path.display().to_string(),
                reason: error.to_string(),
            });
        }
    };

    String::from_utf8(bytes)
        .map(Some)
        .map_err(|error| PluginError::ConfigUnreadable {
            path: path.display().to_string(),
            reason: format!("the file is not valid UTF-8 ({error})"),
        })
}

fn config_from_table(path: &Path, table: toml::Table) -> Result<PublishConfig, PluginError> {
    table
        .try_into::<PublishConfig>()
        .map_err(|source| PluginError::ConfigInvalid {
            path: path.display().to_string(),
            source,
        })
}

fn first_non_empty_env<F>(env_lookup: &F, keys: &[&str]) -> Option<String>
where
    F: Fn(&str) -> Option<String>,
{
    keys.iter().find_map(|key| {
        env_lookup(key)
            .map(|value| value.trim().to_string())
            .filter(|value| !value.is_empty())
    })
}

fn parse_env_bool(key: &str, raw: &str) -> Result<bool, PluginError> {
    let trimmed = raw.trim();
    if trimmed.eq_ignore_ascii_case("true") || trimmed == "1" {
        return Ok(true);
    }
    if trimmed.eq_ignore_ascii_case("false") || trimmed == "0" {
        return Ok(false);
    }
    Err(PluginError::InvalidEnvValue {
        key: key.to_string(),
        value: trimmed.to_string(),
        expected: "`true`, `false`, `1`, or `0`",
    })
}

fn apply_env_overrides<F>(config: &mut PublishConfig, env_lookup: &F) -> Result<(), PluginError>
where
    F: Fn(&str) -> Option<String>,
{
    // API URL precedence:
    // config.api_url -> GITEA_API_URL -> FORGEJO_API_URL
    //   -> normalized GITEA_SERVER_URL -> normalized FORGEJO_SERVER_URL
    let configured_api_url = config
        .api_url
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string);

    if let Some(raw) = configured_api_url {
        config.api_url = Some(normalize_api_url(&raw)?);
    } else if let Some(raw) = first_non_empty_env(env_lookup, &["GITEA_API_URL", "FORGEJO_API_URL"])
    {
        config.api_url = Some(normalize_api_url(&raw)?);
    } else if let Some(raw) =
        first_non_empty_env(env_lookup, &["GITEA_SERVER_URL", "FORGEJO_SERVER_URL"])
    {
        config.api_url = Some(normalize_server_url(&raw)?);
    } else {
        config.api_url = None;
    }

    // Repository precedence:
    // config.repository -> GITEA_REPOSITORY -> FORGEJO_REPOSITORY -> GITHUB_REPOSITORY
    let configured_repo = config
        .repository
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string);

    if let Some(repo) = configured_repo {
        config.repository = Some(repo);
    } else {
        config.repository = first_non_empty_env(env_lookup, REPOSITORY_ENV_VARS);
    }

    if let Some(assets_env) = env_lookup("GITEA_PUBLISH_ASSETS") {
        let items: Vec<String> = assets_env
            .split(',')
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .collect();
        if !items.is_empty() {
            config.assets = items;
        }
    }

    if let Some(draft_env) = env_lookup("GITEA_PUBLISH_DRAFT")
        && !draft_env.trim().is_empty()
    {
        config.draft = parse_env_bool("GITEA_PUBLISH_DRAFT", &draft_env)?;
    }

    if let Some(chk_env) = env_lookup("GITEA_PUBLISH_CHECKSUMS")
        && !chk_env.trim().is_empty()
    {
        config.checksums = Some(parse_env_bool("GITEA_PUBLISH_CHECKSUMS", &chk_env)?);
    }

    if let Some(title_env) = env_lookup("GITEA_PUBLISH_TITLE")
        && !title_env.trim().is_empty()
    {
        config.title_template = title_env.trim().to_string();
    }

    Ok(())
}

#[cfg(test)]
mod tests;
