//! Unit tests for deterministic release asset glob expansion.

use super::*;
use std::collections::HashMap;

fn fake_tree(
    entries: &[(&str, &[(&str, bool)])],
) -> impl Fn(&Path) -> Result<Vec<AssetEntry>, std::io::Error> {
    let mut map: HashMap<String, Vec<AssetEntry>> = HashMap::new();
    for (dir, children) in entries {
        let list = children
            .iter()
            .map(|(path, is_dir)| AssetEntry {
                path: PathBuf::from(path),
                is_dir: *is_dir,
            })
            .collect();
        map.insert((*dir).to_string(), list);
    }
    move |dir: &Path| {
        let key = dir.to_string_lossy().replace('\\', "/");
        map.get(&key)
            .cloned()
            .ok_or_else(|| std::io::Error::new(std::io::ErrorKind::NotFound, "missing dir"))
    }
}

#[test]
fn wildcard_matches_star_and_question_mark() {
    assert!(wildcard_matches("*.tar.gz", "app-linux.tar.gz"));
    assert!(wildcard_matches("app-?.bin", "app-1.bin"));
    assert!(!wildcard_matches("app-?.bin", "app-10.bin"));
    assert!(wildcard_matches("a*b*c", "axxxbyyyc"));
    assert!(!wildcard_matches("a*b*c", "axxxbyyyd"));
}

#[test]
fn expands_single_level_glob_in_sorted_order() {
    let list_dir = fake_tree(&[(
        "./dist",
        &[
            ("./dist/z.tar.gz", false),
            ("./dist/a.tar.gz", false),
            ("./dist/notes.txt", false),
            ("./dist/nested.tar.gz", true),
        ],
    )]);

    let patterns = vec!["dist/*.tar.gz".to_string()];
    let resolved = resolve_asset_paths(".", &patterns, &list_dir).unwrap();

    assert_eq!(
        resolved,
        vec![
            PathBuf::from("./dist/a.tar.gz"),
            PathBuf::from("./dist/z.tar.gz"),
        ]
    );
}

#[test]
fn expands_recursive_double_star_glob() {
    let list_dir = fake_tree(&[
        ("./dist", &[("./dist/sub", true), ("./dist/top.zip", false)]),
        ("./dist/sub", &[("./dist/sub/deep", true)]),
        ("./dist/sub/deep", &[("./dist/sub/deep/nested.zip", false)]),
    ]);

    let patterns = vec!["dist/**/*.zip".to_string()];
    let resolved = resolve_asset_paths(".", &patterns, &list_dir).unwrap();

    assert_eq!(
        resolved,
        vec![
            PathBuf::from("./dist/sub/deep/nested.zip"),
            PathBuf::from("./dist/top.zip"),
        ]
    );
}

#[test]
fn fails_closed_when_glob_matches_nothing() {
    let list_dir = fake_tree(&[("./dist", &[("./dist/readme.txt", false)])]);
    let patterns = vec!["dist/*.tar.gz".to_string()];

    let err = resolve_asset_paths(".", &patterns, &list_dir).unwrap_err();
    assert!(matches!(err, PluginError::AssetGlobEmpty { .. }));
}

#[test]
fn rejects_parent_traversal_in_pattern() {
    let list_dir = fake_tree(&[]);
    let patterns = vec!["../secret/*".to_string()];

    let err = resolve_asset_paths(".", &patterns, &list_dir).unwrap_err();
    assert!(matches!(err, PluginError::AssetGlobInvalid { .. }));
}

#[test]
fn rejects_duplicate_filenames_across_directories() {
    let list_dir = fake_tree(&[
        ("./dist", &[("./dist/a", true), ("./dist/b", true)]),
        ("./dist/a", &[("./dist/a/app.zip", false)]),
        ("./dist/b", &[("./dist/b/app.zip", false)]),
    ]);
    let patterns = vec!["dist/a/*.zip".to_string(), "dist/b/*.zip".to_string()];

    let err = resolve_asset_paths(".", &patterns, &list_dir).unwrap_err();
    assert!(matches!(err, PluginError::DuplicateAssetFilename { .. }));
}

#[test]
fn deduplicates_overlapping_glob_and_literal_patterns() {
    let list_dir = fake_tree(&[("./dist", &[("./dist/app.tar.gz", false)])]);
    let patterns = vec!["dist/*.tar.gz".to_string(), "dist/app.tar.gz".to_string()];

    let resolved = resolve_asset_paths(".", &patterns, &list_dir).unwrap();
    assert_eq!(resolved, vec![PathBuf::from("./dist/app.tar.gz")]);
}

#[test]
fn lists_real_directory_entries_sorted() {
    let dir = std::env::temp_dir().join(format!("cutver-assets-test-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("sub")).unwrap();
    std::fs::write(dir.join("b.txt"), b"b").unwrap();
    std::fs::write(dir.join("a.txt"), b"a").unwrap();

    let entries = list_directory_entries(&dir).unwrap();
    let names: Vec<String> = entries
        .iter()
        .map(|entry| {
            entry
                .path
                .file_name()
                .unwrap()
                .to_string_lossy()
                .into_owned()
        })
        .collect();
    assert_eq!(names, vec!["a.txt", "b.txt", "sub"]);
    assert!(!entries[0].is_dir);
    assert!(entries[2].is_dir);

    let _ = std::fs::remove_dir_all(&dir);
}
