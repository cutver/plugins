//! Pure, forge-agnostic Keep a Changelog 1.1.0 body formatter.

use cutver_pdk::{ChangelogRenderRequest, PluginCommitEntry};

const SHORT_SHA_LEN: usize = 7;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Section {
    Added,
    Changed,
    Deprecated,
    Removed,
    Fixed,
    Security,
}

impl Section {
    const ORDERED: [Self; 6] = [
        Self::Added,
        Self::Changed,
        Self::Deprecated,
        Self::Removed,
        Self::Fixed,
        Self::Security,
    ];

    const fn heading(self) -> &'static str {
        match self {
            Self::Added => "Added",
            Self::Changed => "Changed",
            Self::Deprecated => "Deprecated",
            Self::Removed => "Removed",
            Self::Fixed => "Fixed",
            Self::Security => "Security",
        }
    }
}

fn classify(commit: &PluginCommitEntry, include_untyped_fallback: bool) -> Option<Section> {
    let kind = commit.r#type.as_deref();
    let scope = commit.scope.as_deref();

    if scope == Some("security") || kind == Some("security") {
        return Some(Section::Security);
    }
    if scope == Some("deprecated") || kind == Some("deprecate") {
        return Some(Section::Deprecated);
    }
    match kind {
        Some("revert") => Some(Section::Removed),
        Some("feat") => Some(Section::Added),
        Some("fix") => Some(Section::Fixed),
        Some("perf" | "refactor") => Some(Section::Changed),
        _ if commit.is_breaking => Some(Section::Changed),
        None if include_untyped_fallback => Some(Section::Changed),
        _ => None,
    }
}

/// Renders the Markdown body for a release using Keep a Changelog 1.1.0 section headings.
pub fn render_body(req: &ChangelogRenderRequest) -> String {
    let all_untyped = !req.commits.is_empty() && req.commits.iter().all(|c| c.r#type.is_none());

    let mut sections: Vec<(Section, Vec<String>)> = Vec::new();
    for section in Section::ORDERED {
        let mut lines = Vec::new();
        for commit in &req.commits {
            if classify(commit, all_untyped) == Some(section) {
                lines.push(format_bullet(commit));
            }
        }
        if !lines.is_empty() {
            sections.push((section, lines));
        }
    }

    let mut out = String::new();
    for (idx, (section, lines)) in sections.iter().enumerate() {
        if idx > 0 {
            out.push('\n');
        }
        out.push_str(&format!("### {}\n\n", section.heading()));
        for line in lines {
            out.push_str(line);
            out.push('\n');
        }
    }

    if let Some(url) = req
        .compare_url
        .as_deref()
        .map(str::trim)
        .filter(|u| !u.is_empty())
    {
        if !out.is_empty() {
            out.push('\n');
        }
        out.push_str(&format!("[Compare changes]({url})\n"));
    }

    out.trim_end().to_string()
}

fn format_bullet(commit: &PluginCommitEntry) -> String {
    let desc = strip_conventional_prefix(&commit.message);
    let sha = short_sha(&commit.sha);
    let breaking = if commit.is_breaking {
        "**BREAKING**: "
    } else {
        ""
    };
    let pr = commit
        .pr_number
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| format!(" ({s})"))
        .unwrap_or_default();

    match commit
        .scope
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        Some(scope) => format!("- {breaking}**{scope}**: {desc} ({sha}){pr}"),
        None => format!("- {breaking}{desc} ({sha}){pr}"),
    }
}

fn short_sha(sha: &str) -> &str {
    match sha.char_indices().nth(SHORT_SHA_LEN) {
        Some((idx, _)) => &sha[..idx],
        None => sha,
    }
}

fn strip_conventional_prefix(message: &str) -> &str {
    let first_line = message.lines().next().unwrap_or(message).trim();
    let Some((prefix, rest)) = first_line.split_once(':') else {
        return first_line;
    };
    let clean_prefix = prefix.strip_suffix('!').unwrap_or(prefix);
    let type_part = clean_prefix
        .split_once('(')
        .map_or(clean_prefix, |(t, _)| t);
    let valid_type = !type_part.is_empty()
        && type_part
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_');
    if valid_type { rest.trim() } else { first_line }
}
