//! Discord message search filters, and their query parameters.
//!
//! Each field is one filter of Discord's search box or of its search API. A
//! list field sends its parameter once per value, which is how Discord encodes
//! arrays. Values that start with `-` (in `has` and `author_type`) exclude.

use chrono::{DateTime, NaiveDate, Utc};

/// The Discord epoch (2015-01-01T00:00:00Z) in Unix milliseconds.
const DISCORD_EPOCH_MS: i64 = 1_420_070_400_000;

/// What `has:` accepts.
pub const HAS: [&str; 9] = [
    "link", "embed", "file", "image", "video", "sound", "sticker", "poll", "snapshot",
];
pub const AUTHOR_TYPES: [&str; 3] = ["user", "bot", "webhook"];
pub const EMBED_TYPES: [&str; 5] = ["image", "video", "gif", "sound", "article"];

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Sort {
    #[default]
    Newest,
    Oldest,
    Relevance,
}

#[derive(Debug, Clone, Default)]
pub struct SearchQuery {
    /// Words in the message text.
    pub content: Option<String>,
    pub author_id: Vec<String>,
    pub author_type: Vec<String>,
    pub mentions: Vec<String>,
    pub mentions_role_id: Vec<String>,
    pub mention_everyone: bool,
    pub has: Vec<String>,
    /// Channels inside a server search.
    pub channel_id: Vec<String>,
    pub pinned: Option<bool>,
    /// Only messages after this snowflake.
    pub min_id: Option<u64>,
    /// Only messages before this snowflake.
    pub max_id: Option<u64>,
    pub link_hostname: Vec<String>,
    pub embed_type: Vec<String>,
    pub embed_provider: Vec<String>,
    pub attachment_filename: Vec<String>,
    pub attachment_extension: Vec<String>,
    pub replied_to_user_id: Vec<String>,
    pub replied_to_message_id: Vec<String>,
    pub sort: Sort,
    pub include_nsfw: bool,
}

impl SearchQuery {
    /// True when any filter narrows the search, beyond scope and order.
    pub fn filters(&self) -> bool {
        self.content.is_some()
            || self.mention_everyone
            || self.pinned.is_some()
            || self.min_id.is_some()
            || self.max_id.is_some()
            || [
                &self.author_id,
                &self.author_type,
                &self.mentions,
                &self.mentions_role_id,
                &self.has,
                &self.link_hostname,
                &self.embed_type,
                &self.embed_provider,
                &self.attachment_filename,
                &self.attachment_extension,
                &self.replied_to_user_id,
                &self.replied_to_message_id,
            ]
            .iter()
            .any(|list| !list.is_empty())
    }

    /// Check the values that Discord accepts from a fixed set.
    pub fn validate(&self) -> anyhow::Result<()> {
        let check = |name: &str, values: &[String], allowed: &[&str]| {
            for value in values {
                anyhow::ensure!(
                    allowed.contains(&value.trim_start_matches('-')),
                    "You gave {name} {value:?}. Use one of: {} (prefix - to exclude where allowed).",
                    allowed.join(", ")
                );
            }
            Ok(())
        };
        check("--has", &self.has, &HAS)?;
        check("--author-type", &self.author_type, &AUTHOR_TYPES)?;
        check("--embed-type", &self.embed_type, &EMBED_TYPES)?;
        for id in self
            .author_id
            .iter()
            .chain(&self.mentions)
            .chain(&self.mentions_role_id)
            .chain(&self.channel_id)
            .chain(&self.replied_to_user_id)
            .chain(&self.replied_to_message_id)
        {
            crate::selection::validate_id(id)?;
        }
        if let (Some(min), Some(max)) = (self.min_id, self.max_id) {
            anyhow::ensure!(
                min < max,
                "You set an empty time range. Set --after earlier than --before."
            );
        }
        Ok(())
    }

    /// The query parameters, in the desktop client's order: filters, then
    /// sorting. The walker adds `offset`.
    pub fn to_pairs(&self) -> Vec<(String, String)> {
        let mut pairs: Vec<(String, String)> = Vec::new();
        let mut push = |key: &str, values: &[String]| {
            pairs.extend(values.iter().map(|value| (key.to_string(), value.clone())));
        };
        push("content", self.content.as_slice());
        push("author_id", &self.author_id);
        push("author_type", &self.author_type);
        push("mentions", &self.mentions);
        push("mentions_role_id", &self.mentions_role_id);
        if self.mention_everyone {
            push("mention_everyone", &["true".into()]);
        }
        push("has", &self.has);
        push("channel_id", &self.channel_id);
        if let Some(pinned) = self.pinned {
            push("pinned", &[pinned.to_string()]);
        }
        push("link_hostname", &self.link_hostname);
        push("embed_type", &self.embed_type);
        push("embed_provider", &self.embed_provider);
        push("attachment_filename", &self.attachment_filename);
        push("attachment_extension", &self.attachment_extension);
        push("replied_to_user_id", &self.replied_to_user_id);
        push("replied_to_message_id", &self.replied_to_message_id);
        if let Some(min) = self.min_id {
            push("min_id", &[min.to_string()]);
        }
        if let Some(max) = self.max_id {
            push("max_id", &[max.to_string()]);
        }
        let (by, order) = match self.sort {
            Sort::Newest => ("timestamp", "desc"),
            Sort::Oldest => ("timestamp", "asc"),
            Sort::Relevance => ("relevance", "desc"),
        };
        push("sort_by", &[by.into()]);
        push("sort_order", &[order.into()]);
        pairs
    }
}

/// The smallest snowflake at this time.
pub fn snowflake_at(time: DateTime<Utc>) -> u64 {
    ((time.timestamp_millis() - DISCORD_EPOCH_MS).max(0) as u64) << 22
}

/// A time bound as a snowflake: a decimal ID, a date (YYYY-MM-DD, the start of
/// that day in UTC), or an RFC 3339 time such as 2025-01-31T18:00:00Z.
pub fn date_or_id(text: &str) -> anyhow::Result<u64> {
    let text = text.trim();
    if let Some(id) = crate::selection::parse_id(text) {
        return Ok(id);
    }
    if let Ok(date) = NaiveDate::parse_from_str(text, "%Y-%m-%d") {
        return Ok(snowflake_at(
            date.and_time(chrono::NaiveTime::MIN).and_utc(),
        ));
    }
    if let Ok(time) = DateTime::parse_from_rfc3339(text) {
        return Ok(snowflake_at(time.with_timezone(&Utc)));
    }
    anyhow::bail!(
        "You entered {text:?} as a time. Use a date (2025-01-31), a time (2025-01-31T18:00:00Z), or a message ID."
    )
}

/// The snowflakes just before and just after one UTC day, for `during:`.
pub fn day_range(text: &str) -> anyhow::Result<(u64, u64)> {
    let date = NaiveDate::parse_from_str(text.trim(), "%Y-%m-%d").map_err(|_| {
        anyhow::anyhow!("You entered {text:?} for --during. Use a date such as 2025-01-31.")
    })?;
    let start = snowflake_at(date.and_time(chrono::NaiveTime::MIN).and_utc());
    let end = snowflake_at(
        (date + chrono::Days::new(1))
            .and_time(chrono::NaiveTime::MIN)
            .and_utc(),
    );
    Ok((start.saturating_sub(1), end))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dates_and_ids_become_snowflakes() {
        let jan = (1_735_689_600_000u64 - 1_420_070_400_000) << 22;
        assert_eq!(date_or_id("2025-01-01").unwrap(), jan);
        assert_eq!(date_or_id("2025-01-01T00:00:00Z").unwrap(), jan);
        assert_eq!(date_or_id("123456").unwrap(), 123456);
        assert!(date_or_id("yesterday").is_err());
        let (after, before) = day_range("2025-01-01").unwrap();
        assert_eq!(after, jan - 1);
        assert_eq!(before, (1_735_776_000_000u64 - 1_420_070_400_000) << 22);
    }

    #[test]
    fn lists_repeat_their_parameter_and_sorting_comes_last() {
        let query = SearchQuery {
            content: Some("hello world".into()),
            has: vec!["image".into(), "-link".into()],
            pinned: Some(false),
            sort: Sort::Oldest,
            ..Default::default()
        };
        query.validate().unwrap();
        assert_eq!(
            query.to_pairs(),
            [
                ("content", "hello world"),
                ("has", "image"),
                ("has", "-link"),
                ("pinned", "false"),
                ("sort_by", "timestamp"),
                ("sort_order", "asc"),
            ]
            .map(|(k, v)| (k.to_string(), v.to_string()))
        );
        let bad = SearchQuery {
            has: vec!["pictures".into()],
            ..Default::default()
        };
        assert!(bad.validate().unwrap_err().to_string().contains("image"));
    }
}
