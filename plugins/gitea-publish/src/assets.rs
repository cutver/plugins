//! Deterministic release asset path resolution and glob expansion.
//!
//! Supports `*` (any characters within a segment), `?` (single character), and
//! `**` (zero or more directory segments) without extra dependencies or
//! ambient filesystem access inside unit tests.

use crate::error::PluginError;
use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};

/// One directory entry returned by a pluggable directory listing port.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AssetEntry {
    pub path: PathBuf,
    pub is_dir: bool,
}

/// Lists direct children of `dir` sorted by path for deterministic uploads.
pub fn list_directory_entries(dir: &Path) -> Result<Vec<AssetEntry>, std::io::Error> {
    let mut entries = Vec::new();
    for entry in std::fs::read_dir(dir)? {
        let entry = entry?;
        let is_dir = entry.file_type()?.is_dir();
        entries.push(AssetEntry {
            path: entry.path(),
            is_dir,
        });
    }
    entries.sort_by(|left, right| left.path.cmp(&right.path));
    Ok(entries)
}

/// Returns `true` when `pattern` contains wildcard metacharacters (`*` or `?`).
pub fn has_glob_meta(pattern: &str) -> bool {
    pattern.contains('*') || pattern.contains('?')
}

/// Matches a single path segment against a wildcard pattern supporting `*` and `?`.
pub fn wildcard_matches(pattern: &str, text: &str) -> bool {
    let pat: Vec<char> = pattern.chars().collect();
    let txt: Vec<char> = text.chars().collect();
    let (mut pi, mut ti) = (0usize, 0usize);
    let mut star_idx: Option<usize> = None;
    let mut match_idx = 0usize;

    while ti < txt.len() {
        if pi < pat.len() && (pat[pi] == '?' || pat[pi] == txt[ti]) {
            pi += 1;
            ti += 1;
            continue;
        }
        if pi < pat.len() && pat[pi] == '*' {
            star_idx = Some(pi);
            match_idx = ti;
            pi += 1;
            continue;
        }
        let Some(last_star) = star_idx else {
            return false;
        };
        pi = last_star + 1;
        match_idx += 1;
        ti = match_idx;
    }

    while pi < pat.len() && pat[pi] == '*' {
        pi += 1;
    }
    pi == pat.len()
}

/// Resolves literal asset paths and glob patterns in deterministic order.
///
/// Rejects path traversal (`..`), empty glob matches, and duplicate basenames
/// across distinct files before any upload reaches the forge.
pub fn resolve_asset_paths<L>(
    root_dir: &str,
    patterns: &[String],
    list_dir: &L,
) -> Result<Vec<PathBuf>, PluginError>
where
    L: Fn(&Path) -> Result<Vec<AssetEntry>, std::io::Error>,
{
    let mut ordered = Vec::new();
    let mut seen_paths = HashSet::new();

    for pattern in patterns {
        let normalized = normalize_pattern(pattern)?;
        let matches = match has_glob_meta(&normalized) {
            true => expand_glob(root_dir, &normalized, list_dir)?,
            false => vec![resolve_literal_path(root_dir, &normalized)],
        };
        for path in matches {
            let key = normalize_path_key(&path);
            if seen_paths.insert(key) {
                ordered.push(path);
            }
        }
    }

    ensure_unique_filenames(&ordered)?;
    Ok(ordered)
}

/// Resolves a single relative or absolute asset path while rejecting `..` traversal.
pub fn resolve_single_asset_path(root_dir: &str, raw_path: &str) -> Result<PathBuf, PluginError> {
    let normalized = normalize_pattern(raw_path)?;
    Ok(resolve_literal_path(root_dir, &normalized))
}

fn normalize_pattern(raw: &str) -> Result<String, PluginError> {
    let normalized = raw.trim().replace('\\', "/");
    if normalized.is_empty() {
        return Err(PluginError::AssetGlobInvalid {
            pattern: raw.to_string(),
            reason: "pattern cannot be empty",
        });
    }
    if normalized.split('/').any(|segment| segment == "..") {
        return Err(PluginError::AssetGlobInvalid {
            pattern: raw.to_string(),
            reason: "parent directory traversal (`..`) is not allowed",
        });
    }
    Ok(normalized)
}

fn resolve_literal_path(root_dir: &str, pattern: &str) -> PathBuf {
    let direct = PathBuf::from(pattern);
    if direct.is_file() || direct.is_absolute() {
        return direct;
    }
    Path::new(root_dir).join(pattern)
}

fn expand_glob<L>(root_dir: &str, pattern: &str, list_dir: &L) -> Result<Vec<PathBuf>, PluginError>
where
    L: Fn(&Path) -> Result<Vec<AssetEntry>, std::io::Error>,
{
    let (base, segments) = split_glob_base(root_dir, pattern)?;
    let mut collected = Vec::new();
    walk_segments(&base, &segments, pattern, list_dir, &mut collected)?;
    collected.sort_by_key(|path| normalize_path_key(path));

    if collected.is_empty() {
        return Err(PluginError::AssetGlobEmpty {
            pattern: pattern.to_string(),
        });
    }
    Ok(collected)
}

fn split_glob_base<'a>(
    root_dir: &str,
    pattern: &'a str,
) -> Result<(PathBuf, Vec<&'a str>), PluginError> {
    let raw_segments: Vec<&str> = pattern
        .split('/')
        .filter(|segment| !segment.is_empty() && *segment != ".")
        .collect();
    let first_meta = raw_segments
        .iter()
        .position(|segment| has_glob_meta(segment))
        .ok_or_else(|| PluginError::AssetGlobInvalid {
            pattern: pattern.to_string(),
            reason: "glob segment missing",
        })?;

    let base = raw_segments[..first_meta]
        .iter()
        .fold(PathBuf::from(root_dir), |acc, segment| acc.join(segment));
    Ok((base, raw_segments[first_meta..].to_vec()))
}

fn walk_segments<L>(
    dir: &Path,
    segments: &[&str],
    pattern: &str,
    list_dir: &L,
    out: &mut Vec<PathBuf>,
) -> Result<(), PluginError>
where
    L: Fn(&Path) -> Result<Vec<AssetEntry>, std::io::Error>,
{
    let Some((head, tail)) = segments.split_first() else {
        return Ok(());
    };
    let entries = read_dir_entries(dir, list_dir)?;

    if *head == "**" {
        walk_recursive(&entries, tail, pattern, list_dir, out)?;
        return Ok(());
    }

    for entry in entries {
        let Some(name) = entry.path.file_name().and_then(|value| value.to_str()) else {
            continue;
        };
        if !wildcard_matches(head, name) {
            continue;
        }
        if tail.is_empty() && !entry.is_dir {
            out.push(entry.path);
            continue;
        }
        if !tail.is_empty() && entry.is_dir {
            walk_segments(&entry.path, tail, pattern, list_dir, out)?;
        }
    }
    Ok(())
}

fn walk_recursive<L>(
    entries: &[AssetEntry],
    tail: &[&str],
    pattern: &str,
    list_dir: &L,
    out: &mut Vec<PathBuf>,
) -> Result<(), PluginError>
where
    L: Fn(&Path) -> Result<Vec<AssetEntry>, std::io::Error>,
{
    let Some((next, rest)) = tail.split_first() else {
        return Ok(());
    };
    for entry in entries {
        let Some(name) = entry.path.file_name().and_then(|value| value.to_str()) else {
            continue;
        };
        if rest.is_empty() && !entry.is_dir && wildcard_matches(next, name) {
            out.push(entry.path.clone());
            continue;
        }
        if entry.is_dir && wildcard_matches(next, name) && !rest.is_empty() {
            walk_segments(&entry.path, rest, pattern, list_dir, out)?;
        }
        if entry.is_dir {
            let nested = read_dir_entries(&entry.path, list_dir)?;
            walk_recursive(&nested, tail, pattern, list_dir, out)?;
        }
    }
    Ok(())
}

fn read_dir_entries<L>(dir: &Path, list_dir: &L) -> Result<Vec<AssetEntry>, PluginError>
where
    L: Fn(&Path) -> Result<Vec<AssetEntry>, std::io::Error>,
{
    match list_dir(dir) {
        Ok(entries) => Ok(entries),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(err) => Err(PluginError::AssetRead {
            path: dir.display().to_string(),
            reason: err.to_string(),
        }),
    }
}

fn normalize_path_key(path: &Path) -> String {
    path.to_string_lossy().replace('\\', "/")
}

fn ensure_unique_filenames(paths: &[PathBuf]) -> Result<(), PluginError> {
    let mut seen: BTreeMap<String, String> = BTreeMap::new();
    for path in paths {
        let Some(filename) = path.file_name().and_then(|name| name.to_str()) else {
            continue;
        };
        let rendered = normalize_path_key(path);
        if let Some(previous) = seen.insert(filename.to_string(), rendered.clone()) {
            return Err(PluginError::DuplicateAssetFilename {
                filename: filename.to_string(),
                first: previous,
                second: rendered,
            });
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mock_tree(dir: &Path) -> Result<Vec<AssetEntry>, std::io::Error> {
        let key = dir.to_string_lossy().replace('\\', "/");
        match key.as_str() {
            "./dist" | "dist" => Ok(vec![
                AssetEntry {
                    path: PathBuf::from("./dist/b.tar.gz"),
                    is_dir: false,
                },
                AssetEntry {
                    path: PathBuf::from("./dist/a.tar.gz"),
                    is_dir: false,
                },
                AssetEntry {
                    path: PathBuf::from("./dist/nested"),
                    is_dir: true,
                },
            ]),
            "./dist/nested" => Ok(vec![AssetEntry {
                path: PathBuf::from("./dist/nested/c.zip"),
                is_dir: false,
            }]),
            _ => Err(std::io::Error::new(std::io::ErrorKind::NotFound, "missing")),
        }
    }

    #[test]
    fn expands_globs_deterministically() {
        let resolved = resolve_asset_paths(
            ".",
            &["dist/*.tar.gz".to_string(), "dist/**/*.zip".to_string()],
            &mock_tree,
        )
        .unwrap();
        let names: Vec<String> = resolved
            .iter()
            .map(|p| p.to_string_lossy().replace('\\', "/"))
            .collect();
        assert_eq!(
            names,
            vec!["./dist/a.tar.gz", "./dist/b.tar.gz", "./dist/nested/c.zip"]
        );
    }

    #[test]
    fn rejects_traversal_empty_match_and_duplicate_basenames() {
        let err = resolve_asset_paths(".", &["../secret.bin".to_string()], &mock_tree).unwrap_err();
        assert!(matches!(err, PluginError::AssetGlobInvalid { .. }));

        let err = resolve_asset_paths(".", &["dist/*.rpm".to_string()], &mock_tree).unwrap_err();
        assert!(matches!(err, PluginError::AssetGlobEmpty { .. }));

        let err = resolve_asset_paths(
            ".",
            &["dist/a.tar.gz".to_string(), "other/a.tar.gz".to_string()],
            &mock_tree,
        )
        .unwrap_err();
        assert!(matches!(err, PluginError::DuplicateAssetFilename { .. }));
    }
}
