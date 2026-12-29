# webhook-notify (Cutver Plugin)

Official Cutver plugin that dispatches release lifecycle notifications to Slack, Discord, or generic JSON webhooks.
Built on the sandboxed `wasm32-wasip1` runtime via Extism and `cutver-pdk` `0.3.0`.

## Supported Events

Implements `lifecycle.v1` for four events:

| Event | Status | Discord Color | Details Included |
| --- | --- | --- | --- |
| `on_post_release` | `success` | `0x2ECC71` | Release notes (when `include_notes = true`) |
| `on_post_promote` | `info` | `0x3498DB` | None |
| `on_rollback` | `warning` | `0xF39C12` | Rollback error message |
| `on_publish_failed` | `error` | `0xE74C3C` | Failure error and resume command |

## Configuration

Add the plugin to `cutver.toml`:

```toml
[plugins.webhook-notify]
runtime = "wasm"
source = "https://github.com/cutver/plugins/releases/download/webhook-notify-v0.1.0/webhook-notify.wasm"
hash = "sha256:<sha256_digest>"
capabilities = ["lifecycle.v1"]
events = ["on_post_release", "on_post_promote", "on_rollback", "on_publish_failed"]

[plugins.webhook-notify.permissions]
network = ["hooks.slack.com"] # or "discord.com" / your webhook host
env = ["CUTVER_WEBHOOK_URL"]
filesystem = ["cutver.toml"]

[plugins.webhook-notify.config]
format = "slack"                 # "slack" | "discord" | "generic" (default: "generic")
url_env = "CUTVER_WEBHOOK_URL"   # env var holding webhook URL (default: "CUTVER_WEBHOOK_URL")
# url = "https://..."            # fallback only when env var is unset or blank
# username = "cutver-bot"        # optional override for Slack or Discord
# channel = "#releases"          # optional override for Slack
# title_prefix = "[prod]"        # optional prefix prepended to titles
include_notes = true             # include release notes on on_post_release (default: true)
max_notes_chars = 1500           # UTF-8-safe truncation limit (default: 1500)

[plugins.webhook-notify.config.headers]
# X-Custom-Header = "value"
```

### Configuration Keys

| Key | Type | Default | Description |
| --- | --- | --- | --- |
| `format` | `string` | `"generic"` | Payload format: `"slack"`, `"discord"`, or `"generic"`. |
| `url_env` | `string` | `"CUTVER_WEBHOOK_URL"` | Environment variable checked first for the webhook URL. |
| `url` | `string?` | `None` | Fallback webhook URL used only when `url_env` is unset or blank. |
| `username` | `string?` | `None` | Optional display username for Slack or Discord payloads. |
| `channel` | `string?` | `None` | Optional channel override for Slack payloads. |
| `title_prefix` | `string?` | `None` | Optional prefix added before the notification title. |
| `include_notes` | `bool` | `true` | Includes `PostReleasePayload.notes` when present. |
| `max_notes_chars` | `usize` | `1500` | Maximum Unicode scalar count for details before appending `"..."`. |
| `headers` | `table` | `{}` | Extra HTTP headers attached to outbound POST requests. |

Unknown configuration keys, malformed TOML, and wrong table shapes fail closed. Missing `cutver.toml` or missing `[plugins.webhook-notify.config]` uses defaults.

## Environment Variable Overrides

| Environment Variable | Description |
| --- | --- |
| `<url_env>` (default `CUTVER_WEBHOOK_URL`) | Webhook endpoint URL. Always overrides `config.url`. |
| `WEBHOOK_NOTIFY_FORMAT` | Overrides `format` (`slack`, `discord`, or `generic`; invalid values fail closed). |
| `WEBHOOK_NOTIFY_TITLE_PREFIX` | Overrides `title_prefix`. |

## Security & URL Redaction

- Only `https://` and `http://` URLs with a non-empty host are accepted.
- Error messages and transport failures always redact userinfo, path, query string, and fragment (`<scheme>://<host[:port]>/<redacted>`), so Slack/Discord webhook tokens never appear in logs or JSON responses.
- Invalid URLs are reported as `<redacted>`.
- Dry-run invocations (`dry_run: true`) validate configuration, resolve/validate the URL, and format the payload without sending an HTTP request.

## Response Schema

```json
{
  "protocol": "1",
  "sent": true,
  "dry_run": false,
  "event": "on_post_release",
  "format": "slack",
  "status_code": 200
}
```

Any `200..=299` HTTP status code (including Discord's `204 No Content`) is treated as success.

## Building from Source

```bash
cargo build --release --target wasm32-wasip1 -p webhook-notify
cargo test -p webhook-notify
```
