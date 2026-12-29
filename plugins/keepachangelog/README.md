# keepachangelog (Cutver Plugin)

Official, forge-agnostic Cutver plugin implementing `changelog.v1` (`render`) in Keep a Changelog 1.1.0 format.
Built on the sandboxed `wasm32-wasip1` runtime via Extism and `cutver-pdk`.

## Sections

Emits non-empty sections in canonical order:

1. `Added` (`feat`)
2. `Changed` (`perf`, `refactor`, breaking non-categorized commits, or all commits when none use conventional types)
3. `Deprecated` (`type = "deprecate"` or `scope = "deprecated"`)
4. `Removed` (`revert`)
5. `Fixed` (`fix`)
6. `Security` (`type = "security"` or `scope = "security"`, taking priority over `fix`)

Breaking commits carry a `**BREAKING**: ` prefix. When `compare_url` is supplied, appends `[Compare changes](<compare_url>)`.

## Configuration

```toml
[changelog]
path = "CHANGELOG.md"
format = "plugin"
plugin = "keepachangelog"

[plugins.keepachangelog]
runtime = "wasm"
source = "https://github.com/cutver/plugins/releases/download/keepachangelog-v0.1.0/keepachangelog.wasm"
hash = "sha256:<sha256_digest>"
capabilities = ["changelog.v1"]
```

## Building from Source

```bash
cargo build --release --target wasm32-wasip1 -p keepachangelog
cargo test -p keepachangelog
```
