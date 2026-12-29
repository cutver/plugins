//! Notification normalization and webhook payload formatting.

use crate::types::{Notification, NotificationStatus, NotifyConfig, WebhookFormat};
use cutver_pdk::{PostPromotePayload, PostReleasePayload, PublishFailedPayload, RollbackPayload};
use serde_json::{Map, Value, json};

/// Truncates `text` to at most `max_chars` Unicode scalar values on safe UTF-8 boundaries.
///
/// Appends `"..."` when truncation occurs and `max_chars > 3`. Returns an empty string when
/// `max_chars == 0`.
pub fn truncate_chars(text: &str, max_chars: usize) -> String {
    if max_chars == 0 {
        return String::new();
    }
    if text.chars().count() <= max_chars {
        return text.to_string();
    }
    if max_chars <= 3 {
        return ".".repeat(max_chars);
    }
    let mut out: String = text.chars().take(max_chars - 3).collect();
    out.push_str("...");
    out
}

/// Normalizes an `on_post_release` event payload into a [`Notification`].
pub fn from_post_release(payload: &PostReleasePayload, config: &NotifyConfig) -> Notification {
    let mut fields = vec![
        ("Version".to_string(), payload.version.clone()),
        ("Tag".to_string(), payload.tag_name.clone()),
    ];
    push_optional_field(&mut fields, "Commit", Some(payload.commit_sha.as_str()));

    let details = if config.include_notes {
        payload
            .notes
            .as_deref()
            .and_then(|notes| truncate_non_empty(notes, config.max_notes_chars))
    } else {
        None
    };

    Notification {
        event: "on_post_release",
        status: NotificationStatus::Success,
        title: format_title(
            config.title_prefix.as_deref(),
            &format!("Release {}", payload.tag_name),
        ),
        summary: format!("Released {} ({})", payload.version, payload.tag_name),
        fields,
        details,
    }
}

/// Normalizes an `on_post_promote` event payload into a [`Notification`].
pub fn from_post_promote(payload: &PostPromotePayload, config: &NotifyConfig) -> Notification {
    let mut fields = vec![
        (
            "Transition".to_string(),
            format!("{} -> {}", payload.current_version, payload.next_version),
        ),
        ("Tag".to_string(), payload.tag_name.clone()),
        ("Channel".to_string(), payload.channel.clone()),
    ];
    push_optional_field(&mut fields, "Commit", Some(payload.commit_sha.as_str()));
    push_optional_field(&mut fields, "Package", payload.package.as_deref());

    Notification {
        event: "on_post_promote",
        status: NotificationStatus::Info,
        title: format_title(
            config.title_prefix.as_deref(),
            &format!("Promoted {} to {}", payload.tag_name, payload.channel),
        ),
        summary: format!(
            "Promoted {} -> {} on {} ({})",
            payload.current_version, payload.next_version, payload.channel, payload.tag_name
        ),
        fields,
        details: None,
    }
}

/// Normalizes an `on_rollback` event payload into a [`Notification`].
pub fn from_rollback(payload: &RollbackPayload, config: &NotifyConfig) -> Notification {
    let mut fields = vec![
        (
            "Transition".to_string(),
            format!("{} -> {}", payload.next_version, payload.current_version),
        ),
        ("Tag".to_string(), payload.tag_name.clone()),
    ];
    push_optional_field(&mut fields, "Package", payload.package.as_deref());

    let details = truncate_non_empty(&payload.error, config.max_notes_chars);

    Notification {
        event: "on_rollback",
        status: NotificationStatus::Warning,
        title: format_title(
            config.title_prefix.as_deref(),
            &format!("Rollback {}", payload.tag_name),
        ),
        summary: format!(
            "Rolled back {} -> {} ({})",
            payload.next_version, payload.current_version, payload.tag_name
        ),
        fields,
        details,
    }
}

/// Normalizes an `on_publish_failed` event payload into a [`Notification`].
pub fn from_publish_failed(payload: &PublishFailedPayload, config: &NotifyConfig) -> Notification {
    let mut fields = vec![
        ("Version".to_string(), payload.version.clone()),
        ("Tag".to_string(), payload.tag_name.clone()),
    ];
    push_optional_field(&mut fields, "Commit", Some(payload.commit_sha.as_str()));
    push_optional_field(&mut fields, "Step", Some(payload.step.as_str()));
    push_optional_field(&mut fields, "Package", payload.package.as_deref());

    let mut detail_parts = Vec::new();
    let error_text = payload.error.trim();
    if !error_text.is_empty() {
        detail_parts.push(error_text.to_string());
    }
    let resume_text = payload.resume_command.trim();
    if !resume_text.is_empty() {
        detail_parts.push(format!("Resume: {resume_text}"));
    }
    let details = if detail_parts.is_empty() {
        None
    } else {
        truncate_non_empty(&detail_parts.join("\n"), config.max_notes_chars)
    };

    Notification {
        event: "on_publish_failed",
        status: NotificationStatus::Error,
        title: format_title(
            config.title_prefix.as_deref(),
            &format!("Publish Failed {}", payload.tag_name),
        ),
        summary: format!(
            "Publish failed for {} ({}) at step {}",
            payload.version, payload.tag_name, payload.step
        ),
        fields,
        details,
    }
}

/// Renders a normalized [`Notification`] into the JSON payload for `format`.
pub fn format_payload(
    format: WebhookFormat,
    notification: &Notification,
    config: &NotifyConfig,
) -> Value {
    match format {
        WebhookFormat::Generic => format_generic(notification),
        WebhookFormat::Slack => format_slack(notification, config),
        WebhookFormat::Discord => format_discord(notification, config),
    }
}

fn format_generic(notification: &Notification) -> Value {
    let mut fields_map = Map::new();
    for (key, value) in &notification.fields {
        fields_map.insert(key.clone(), Value::String(value.clone()));
    }

    let mut payload = Map::new();
    payload.insert(
        "event".to_string(),
        Value::String(notification.event.to_string()),
    );
    payload.insert(
        "status".to_string(),
        Value::String(notification.status.as_str().to_string()),
    );
    payload.insert(
        "title".to_string(),
        Value::String(notification.title.clone()),
    );
    payload.insert(
        "summary".to_string(),
        Value::String(notification.summary.clone()),
    );
    payload.insert("fields".to_string(), Value::Object(fields_map));
    if let Some(details) = &notification.details {
        payload.insert("details".to_string(), Value::String(details.clone()));
    }
    Value::Object(payload)
}

fn format_slack(notification: &Notification, config: &NotifyConfig) -> Value {
    let field_blocks: Vec<Value> = notification
        .fields
        .iter()
        .map(|(key, value)| {
            json!({
                "type": "mrkdwn",
                "text": format!("*{key}*\n{value}"),
            })
        })
        .collect();

    let mut blocks = vec![
        json!({
            "type": "header",
            "text": {
                "type": "plain_text",
                "text": notification.title,
            },
        }),
        json!({
            "type": "section",
            "fields": field_blocks,
        }),
    ];

    if let Some(details) = &notification.details {
        blocks.push(json!({
            "type": "section",
            "text": {
                "type": "mrkdwn",
                "text": details,
            },
        }));
    }

    let mut payload = Map::new();
    payload.insert(
        "text".to_string(),
        Value::String(notification.summary.clone()),
    );
    insert_optional_string(&mut payload, "username", config.username.as_deref());
    insert_optional_string(&mut payload, "channel", config.channel.as_deref());
    payload.insert("blocks".to_string(), Value::Array(blocks));
    Value::Object(payload)
}

fn format_discord(notification: &Notification, config: &NotifyConfig) -> Value {
    let embed_fields: Vec<Value> = notification
        .fields
        .iter()
        .map(|(name, value)| {
            json!({
                "name": name,
                "value": value,
                "inline": true,
            })
        })
        .collect();

    let mut embed = Map::new();
    embed.insert(
        "title".to_string(),
        Value::String(notification.title.clone()),
    );
    if let Some(details) = &notification.details {
        embed.insert("description".to_string(), Value::String(details.clone()));
    }
    embed.insert(
        "color".to_string(),
        json!(notification.status.discord_color()),
    );
    embed.insert("fields".to_string(), Value::Array(embed_fields));

    let mut payload = Map::new();
    payload.insert(
        "content".to_string(),
        Value::String(notification.summary.clone()),
    );
    insert_optional_string(&mut payload, "username", config.username.as_deref());
    payload.insert(
        "embeds".to_string(),
        Value::Array(vec![Value::Object(embed)]),
    );
    Value::Object(payload)
}

fn format_title(prefix: Option<&str>, base: &str) -> String {
    match prefix.map(str::trim).filter(|p| !p.is_empty()) {
        Some(prefix) => format!("{prefix} {base}"),
        None => base.to_string(),
    }
}

fn push_optional_field(fields: &mut Vec<(String, String)>, label: &str, value: Option<&str>) {
    if let Some(trimmed) = value.map(str::trim).filter(|v| !v.is_empty()) {
        fields.push((label.to_string(), trimmed.to_string()));
    }
}

fn insert_optional_string(map: &mut Map<String, Value>, key: &str, value: Option<&str>) {
    if let Some(trimmed) = value.map(str::trim).filter(|v| !v.is_empty()) {
        map.insert(key.to_string(), Value::String(trimmed.to_string()));
    }
}

fn truncate_non_empty(text: &str, max_chars: usize) -> Option<String> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return None;
    }
    let truncated = truncate_chars(trimmed, max_chars);
    (!truncated.is_empty()).then_some(truncated)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_config() -> NotifyConfig {
        NotifyConfig {
            title_prefix: Some("[ci]".to_string()),
            username: Some("cutver-bot".to_string()),
            channel: Some("#releases".to_string()),
            ..NotifyConfig::default()
        }
    }

    fn all_sample_notifications(
        cfg: &NotifyConfig,
    ) -> Vec<(Notification, NotificationStatus, u32)> {
        let post_release = PostReleasePayload {
            root_dir: "/workspace".to_string(),
            version: "1.3.0".to_string(),
            tag_name: "v1.3.0".to_string(),
            commit_sha: "4f2c1ab8".to_string(),
            dry_run: false,
            notes: Some("## v1.3.0\n- Added feature".to_string()),
        };
        let post_promote = PostPromotePayload {
            root_dir: "/workspace".to_string(),
            current_version: "1.3.0-rc.1".to_string(),
            next_version: "1.3.0".to_string(),
            tag_name: "v1.3.0".to_string(),
            commit_sha: "4f2c1ab8".to_string(),
            channel: "stable".to_string(),
            dry_run: false,
            package: Some("core".to_string()),
        };
        let rollback = RollbackPayload {
            root_dir: "/workspace".to_string(),
            current_version: "1.2.3".to_string(),
            next_version: "1.3.0".to_string(),
            tag_name: "v1.3.0".to_string(),
            error: "post_bump failed".to_string(),
            dry_run: false,
            package: None,
        };
        let publish_failed = PublishFailedPayload {
            root_dir: "/workspace".to_string(),
            version: "1.3.0".to_string(),
            tag_name: "v1.3.0".to_string(),
            commit_sha: "4f2c1ab8".to_string(),
            step: "publish_commands".to_string(),
            error: "exit status 1".to_string(),
            resume_command: "cutver release publish --tag v1.3.0 --resume".to_string(),
            dry_run: false,
            package: None,
        };

        vec![
            (
                from_post_release(&post_release, cfg),
                NotificationStatus::Success,
                0x2ECC71,
            ),
            (
                from_post_promote(&post_promote, cfg),
                NotificationStatus::Info,
                0x3498DB,
            ),
            (
                from_rollback(&rollback, cfg),
                NotificationStatus::Warning,
                0xF39C12,
            ),
            (
                from_publish_failed(&publish_failed, cfg),
                NotificationStatus::Error,
                0xE74C3C,
            ),
        ]
    }

    #[test]
    fn formats_all_events_across_all_webhook_formats() {
        let cfg = sample_config();
        let samples = all_sample_notifications(&cfg);
        assert_eq!(samples.len(), 4);

        for (notification, expected_status, expected_color) in &samples {
            assert_eq!(notification.status, *expected_status);
            assert!(notification.title.starts_with("[ci] "));

            // Generic format
            let generic = format_payload(WebhookFormat::Generic, notification, &cfg);
            assert_eq!(generic["event"], notification.event);
            assert_eq!(generic["status"], expected_status.as_str());
            assert_eq!(generic["title"], notification.title);
            assert_eq!(generic["summary"], notification.summary);
            assert!(generic["fields"].is_object());
            assert_eq!(
                generic.get("details").is_some(),
                notification.details.is_some()
            );

            // Slack format
            let slack = format_payload(WebhookFormat::Slack, notification, &cfg);
            assert_eq!(slack["text"], notification.summary);
            assert_eq!(slack["username"], "cutver-bot");
            assert_eq!(slack["channel"], "#releases");
            let blocks = slack["blocks"].as_array().unwrap();
            assert_eq!(blocks[0]["type"], "header");
            assert_eq!(blocks[0]["text"]["text"], notification.title);
            assert_eq!(blocks[1]["type"], "section");
            assert!(blocks[1]["fields"].is_array());
            let expected_block_count = if notification.details.is_some() { 3 } else { 2 };
            assert_eq!(blocks.len(), expected_block_count);

            // Discord format
            let discord = format_payload(WebhookFormat::Discord, notification, &cfg);
            assert_eq!(discord["content"], notification.summary);
            assert_eq!(discord["username"], "cutver-bot");
            let embed = &discord["embeds"][0];
            assert_eq!(embed["title"], notification.title);
            assert_eq!(embed["color"], *expected_color);
            assert_eq!(
                embed.get("description").is_some(),
                notification.details.is_some()
            );
            let fields = embed["fields"].as_array().unwrap();
            assert!(!fields.is_empty());
            assert!(fields.iter().all(|f| f["inline"] == true));
        }
    }

    #[test]
    fn include_notes_false_omits_post_release_details() {
        let cfg = NotifyConfig {
            include_notes: false,
            ..NotifyConfig::default()
        };
        let payload = PostReleasePayload {
            root_dir: "/workspace".to_string(),
            version: "1.0.0".to_string(),
            tag_name: "v1.0.0".to_string(),
            commit_sha: "abc".to_string(),
            dry_run: false,
            notes: Some("Release body".to_string()),
        };
        let notification = from_post_release(&payload, &cfg);
        assert_eq!(notification.details, None);
    }

    #[test]
    fn truncate_chars_is_utf8_safe_and_handles_edge_cases() {
        assert_eq!(truncate_chars("hello world", 0), "");
        assert_eq!(truncate_chars("hello", 5), "hello");
        assert_eq!(truncate_chars("hello", 10), "hello");
        assert_eq!(truncate_chars("hello world", 8), "hello...");
        assert_eq!(truncate_chars("hello world", 3), "...");
        assert_eq!(truncate_chars("hello world", 2), "..");
        assert_eq!(truncate_chars("🚀🎉🔥✨💡", 4), "🚀...");
        assert_eq!(truncate_chars("café résumé", 7), "café...");
    }
}
