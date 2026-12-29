//! Unit tests for deterministic release asset glob expansion.

use super::*;

fn entry(path: &str, is_dir: bool) -> AssetEntry {
    AssetEntry {
        path: PathBuf::from(path),
        is_dir,
    }
}

#[test]
fn expands_single_and_recursive_globs_in_sorted_order() {
    let list_dir = |dir: &Path| -> Result<Vec<AssetEntry>, std::io::Error> {
        match dir.to_string_lossy().replace('\\', "/").as_str() {
            "./dist" | "dist" => Ok(vec![
                entry("./dist/b.tar.gz", false),
                entry("./dist/a.tar.gz", false),
                entry("./dist/sub", true),
            ]),
            "./dist/sub" | "dist/sub" => Ok(vec![
                entry("./dist/sub/c.zip", false),
                entry("./dist/sub/ignore.txt", false),
            ]),
            _ => Ok(Vec::new()),
        }
    };

    let matched = resolve_asset_paths(
        ".",
        &["dist/*.tar.gz".to_string(), "dist/**/*.zip".to_string()],
        &list_dir,
    )
    .unwrap();
    let names: Vec<String> = matched
        .iter()
        .map(|p| p.to_string_lossy().replace('\\', "/"))
        .collect();
    assert_eq!(
        names,
        vec!["./dist/a.tar.gz", "./dist/b.tar.gz", "./dist/sub/c.zip"]
    );
}

#[test]
fn rejects_empty_glob_traversal_and_duplicate_basenames() {
    let empty_dir = |_: &Path| Ok(Vec::new());
    let err = resolve_asset_paths(".", &["dist/*.tar.gz".to_string()], &empty_dir).unwrap_err();
    assert!(matches!(err, PluginError::AssetGlobEmpty { .. }));

    let err = resolve_asset_paths(".", &["../secret.txt".to_string()], &empty_dir).unwrap_err();
    assert!(matches!(err, PluginError::AssetGlobInvalid { .. }));

    let err = resolve_asset_paths(
        ".",
        &["a/app.tar.gz".to_string(), "b/app.tar.gz".to_string()],
        &empty_dir,
    )
    .unwrap_err();
    assert!(matches!(err, PluginError::DuplicateAssetFilename { .. }));
}
