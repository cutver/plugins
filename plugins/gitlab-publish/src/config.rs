//! Configuration loader for `gitlab-publish`.

use crate::error::PluginError;
use crate::http_contract::normalize_api_base;
use crate::types::{PublishConfig, validate_package_name};
use std::path::Path;

/// Plugin key inside `cutver.toml`'s `[plugins]` table.
const PLUGIN_KEY: &str = "gitlab-publish";

/// Key holding the plugin configuration block.
const CONFIG_KEY: &str = "config";

/// Dotted path of the plugin's configuration block.
const CONFIG_PREFIX: &str = "plugins.gitlab-publish";

/// Loads effective configuration from `<root_dir>/cutver.toml` through the
/// injected `read_file`, then applies environment fallbacks and overrides.
///
/// A missing file or missing `[plugins.gitlab-publish.config]` table falls back
/// to defaults. Every other outcome — unreadable, non-UTF-8, malformed TOML,
/// wrong shape, unknown key, invalid value — fails closed.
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
    validate_effective_config(&mut config)?;
    Ok(config)
}

/// Reads `path` and returns the `[plugins.gitlab-publish.config]` table, or
/// `None` when the file or that section is absent.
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

fn non_empty_env<F>(env_lookup: &F, key: &str) -> Option<String>
where
    F: Fn(&str) -> Option<String>,
{
    env_lookup(key)
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
}

fn has_value(opt: &Option<String>) -> bool {
    opt.as_deref().is_some_and(|value| !value.trim().is_empty())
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
    if !has_value(&config.project) {
        config.project = non_empty_env(env_lookup, "GITLAB_PROJECT")
            .or_else(|| non_empty_env(env_lookup, "CI_PROJECT_ID"))
            .or_else(|| non_empty_env(env_lookup, "CI_PROJECT_PATH"));
    }

    if !has_value(&config.api_url) {
        config.api_url = non_empty_env(env_lookup, "GITLAB_API_URL")
            .or_else(|| non_empty_env(env_lookup, "CI_API_V4_URL"));
    }

    if let Some(assets_env) = env_lookup("GITLAB_PUBLISH_ASSETS") {
        let items: Vec<String> = assets_env
            .split(',')
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .collect();
        if !items.is_empty() {
            config.assets = items;
        }
    }

    if let Some(chk_env) = env_lookup("GITLAB_PUBLISH_CHECKSUMS")
        && !chk_env.trim().is_empty()
    {
        config.checksums = Some(parse_env_bool("GITLAB_PUBLISH_CHECKSUMS", &chk_env)?);
    }

    if let Some(title_env) = non_empty_env(env_lookup, "GITLAB_PUBLISH_TITLE") {
        config.title_template = title_env;
    }

    if let Some(pkg_env) = non_empty_env(env_lookup, "GITLAB_PUBLISH_PACKAGE_NAME") {
        config.package_name = pkg_env;
    }

    Ok(())
}

fn validate_effective_config(config: &mut PublishConfig) -> Result<(), PluginError> {
    if let Some(raw_url) = config.api_url.as_deref() {
        let trimmed = raw_url.trim();
        config.api_url = if trimmed.is_empty() {
            None
        } else {
            Some(normalize_api_base(trimmed)?)
        };
    }

    validate_package_name(&config.package_name)?;
    Ok(())
}

#[cfg(test)]
mod tests;
