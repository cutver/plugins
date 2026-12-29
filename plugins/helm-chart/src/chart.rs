//! Surgical reader and writer for Helm `Chart.yaml` (`version` and `appVersion`).

use crate::PluginError;

/// Policy controlling whether `appVersion` is updated when `version` is bumped.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SyncAppVersion {
    /// Update `appVersion` only when it matches `current_version` (with or without `v` prefix).
    Match,
    /// Always update top-level `appVersion` if present.
    Always,
    /// Never modify `appVersion`.
    Never,
}

impl SyncAppVersion {
    /// Parses `HELM_CHART_SYNC_APP_VERSION` (defaults to [`Self::Match`]).
    pub fn parse(raw: Option<&str>) -> Result<Self, PluginError> {
        let Some(value) = raw.map(str::trim).filter(|s| !s.is_empty()) else {
            return Ok(Self::Match);
        };
        match value.to_ascii_lowercase().as_str() {
            "match" => Ok(Self::Match),
            "always" | "true" | "1" => Ok(Self::Always),
            "never" | "false" | "0" => Ok(Self::Never),
            other => Err(PluginError::InvalidConfig {
                key: "HELM_CHART_SYNC_APP_VERSION",
                value: other.to_string(),
                expected: "match, always, or never",
            }),
        }
    }
}

/// Extracts the top-level `version` field from a Helm `Chart.yaml`.
pub fn read_version(content: &str) -> Result<String, PluginError> {
    for raw_line in content.lines() {
        let line = raw_line.strip_suffix('\r').unwrap_or(raw_line);
        if let Some(parts) = parse_top_level_field(line, "version") {
            let value = parts.unquoted.trim();
            if value.is_empty() {
                return Err(PluginError::InvalidManifest(
                    "top-level `version` field is empty".to_string(),
                ));
            }
            return Ok(value.to_string());
        }
    }
    Err(PluginError::InvalidManifest(
        "no top-level `version` field found in Chart.yaml".to_string(),
    ))
}

/// Updates top-level `version` (and optionally `appVersion`) preserving formatting and comments.
pub fn write_version(
    content: &str,
    current_version: &str,
    next_version: &str,
    sync_app_version: SyncAppVersion,
) -> Result<String, PluginError> {
    let mut out = String::with_capacity(content.len() + 16);
    let mut version_updated = false;
    let current_bare = current_version
        .trim()
        .strip_prefix('v')
        .unwrap_or(current_version.trim());
    let next_bare = next_version
        .trim()
        .strip_prefix('v')
        .unwrap_or(next_version.trim());

    for segment in content.split_inclusive('\n') {
        let (body, newline) = match segment.strip_suffix('\n') {
            Some(rest) => match rest.strip_suffix('\r') {
                Some(crlf_body) => (crlf_body, "\r\n"),
                None => (rest, "\n"),
            },
            None => match segment.strip_suffix('\r') {
                Some(cr_body) => (cr_body, "\r"),
                None => (segment, ""),
            },
        };

        if !version_updated && let Some(parts) = parse_top_level_field(body, "version") {
            out.push_str(&parts.format_with(next_bare));
            version_updated = true;
        } else if let Some(parts) = parse_top_level_field(body, "appVersion")
            && should_sync_app_version(sync_app_version, parts.unquoted, current_bare)
        {
            let replacement = if parts.unquoted.starts_with('v') {
                format!("v{next_bare}")
            } else {
                next_bare.to_string()
            };
            out.push_str(&parts.format_with(&replacement));
        } else {
            out.push_str(body);
        }
        out.push_str(newline);
    }

    if !version_updated {
        return Err(PluginError::InvalidManifest(
            "no top-level `version` field found in Chart.yaml".to_string(),
        ));
    }
    Ok(out)
}

fn should_sync_app_version(mode: SyncAppVersion, existing: &str, current_bare: &str) -> bool {
    match mode {
        SyncAppVersion::Never => false,
        SyncAppVersion::Always => true,
        SyncAppVersion::Match => {
            let trimmed = existing.trim();
            trimmed == current_bare || trimmed.strip_prefix('v') == Some(current_bare)
        }
    }
}

struct FieldParts<'a> {
    prefix: &'a str,
    quote: Option<char>,
    unquoted: &'a str,
    suffix: &'a str,
}

impl FieldParts<'_> {
    fn format_with(&self, new_value: &str) -> String {
        match self.quote {
            Some(q) => format!("{}{q}{new_value}{q}{}", self.prefix, self.suffix),
            None => format!("{}{new_value}{}", self.prefix, self.suffix),
        }
    }
}

/// Parses a column-0 YAML scalar field matching `key:` while preserving spacing, quotes, and comments.
fn parse_top_level_field<'a>(line: &'a str, key: &str) -> Option<FieldParts<'a>> {
    // Only column-0 fields belong to the chart root; nested blocks like `dependencies:` are indented.
    let rest = line.strip_prefix(key)?;
    let after_colon = rest.strip_prefix(':')?;
    let ws_len = after_colon
        .find(|c: char| !matches!(c, ' ' | '\t'))
        .unwrap_or(after_colon.len());
    let prefix_len = key.len() + 1 + ws_len;
    let prefix = &line[..prefix_len];
    let val_and_rest = &after_colon[ws_len..];

    if let Some(first) = val_and_rest.chars().next()
        && (first == '"' || first == '\'')
    {
        let inner = &val_and_rest[first.len_utf8()..];
        let close = inner.find(first)?;
        let unquoted = &inner[..close];
        let suffix = &inner[close + first.len_utf8()..];
        return Some(FieldParts {
            prefix,
            quote: Some(first),
            unquoted,
            suffix,
        });
    }

    let comment_at = val_and_rest.find(" #").or_else(|| {
        if val_and_rest.starts_with('#') {
            Some(0)
        } else {
            None
        }
    });
    let (raw_value, suffix) = match comment_at {
        Some(idx) => {
            let trimmed_end = val_and_rest[..idx].trim_end().len();
            (&val_and_rest[..trimmed_end], &val_and_rest[trimmed_end..])
        }
        None => {
            let trimmed_end = val_and_rest.trim_end().len();
            (&val_and_rest[..trimmed_end], &val_and_rest[trimmed_end..])
        }
    };

    Some(FieldParts {
        prefix,
        quote: None,
        unquoted: raw_value,
        suffix,
    })
}
