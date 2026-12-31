//! Live-search discovery.
//!
//! When the user has no data package, this finds their messages through
//! Discord's authenticated search API (the approach of `undiscord` and
//! `detcord`). It walks pages newest-first by `offset` in steps of 25, as the
//! desktop client does, and pauses about one second between pages. Past
//! Discord's 9,975 offset limit it continues below the oldest ID seen with
//! `max_id`. It keeps only the real `hit` of each result group, drops system
//! messages, applies the same offline filters as the package path, and groups
//! the survivors into `ChannelJob`s the engine can run.
//!
//! Discord's search index lags live data: a fresh target can answer 202
//! ("indexing, retry after N"), and pages can hold fewer than 25 results or
//! none, so the walk ends at `total_results`, not at a short page. We wait out
//! 202s and 429s for the time Discord states and stop after a few empty pages
//! in a row.

use std::collections::{BTreeMap, HashSet};
use std::ops::ControlFlow;
use std::time::Duration;

use anyhow::Context;

use crate::api::{DiscordClient, SearchIn, SearchMessage, is_deletable_type};
use crate::engine::ChannelJob;
use crate::filter::{Filter, classify};
use crate::query::{SearchQuery, Sort};
use crate::selection::validate_id;

#[derive(Debug, Clone, serde::Deserialize, serde::Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Target {
    Guild {
        guild_id: String,
        channel: Option<String>,
    },
    Dm {
        channel_id: String,
    },
}

#[derive(Debug, Clone)]
pub struct DiscoverConfig {
    pub author_id: String,
    /// The server to search. `None` searches the one DM in `channel_ids`.
    pub guild_id: Option<String>,
    /// In a server, the channels to search (empty: all of them). For a DM,
    /// exactly one channel.
    pub channel_ids: Vec<String>,
    pub include_pinned: bool,
    /// Typical pause between search pages. Each pause is random, from half to
    /// one and a half times this value, so the cadence is not machine-regular.
    pub search_delay: Duration,
}

impl Default for DiscoverConfig {
    fn default() -> Self {
        Self {
            author_id: String::new(),
            guild_id: None,
            channel_ids: Vec::new(),
            include_pinned: false,
            search_delay: Duration::from_secs(1),
        }
    }
}

/// The jobs that a discovery found. `complete` is false when a search stopped on
/// empty pages before it reached Discord's reported total, so more messages can
/// exist.
#[derive(Debug, Clone)]
pub struct Discovered {
    pub jobs: Vec<ChannelJob>,
    pub complete: bool,
}

/// What a front end shows when a preview is not complete.
pub const INCOMPLETE_NOTICE: &str = "Discord's search stopped early, so this count can be too low. Preview again later to find the remaining messages.";

/// How many empty pages in a row to tolerate (stale index) before stopping.
const MAX_EMPTY_PAGES: u32 = 5;
const EMPTY_BACKOFF: f64 = 1.3;
/// Discord's page size. The client advances `offset` by this even on a short page.
const PAGE_SIZE: usize = 25;
/// The largest `offset` Discord accepts.
const MAX_OFFSET: usize = 9975;
/// The most `channel_id` values Discord accepts in one server search.
pub const MAX_CHANNELS: usize = 500;

/// Walk every page of a search and hand each page of matches to `on_page`,
/// with Discord's reported total. Newest-first and oldest-first walks continue
/// past Discord's offset limit from the last ID seen; a relevance walk stops
/// there. Returns false when the walk stopped before the reported total
/// (empty pages from a stale index, the offset limit of a relevance walk, or
/// `on_page` asked to stop). It sends only GET search requests.
pub async fn walk(
    client: &DiscordClient,
    within: &SearchIn,
    query: &SearchQuery,
    delay: Duration,
    mut on_page: impl FnMut(Vec<serde_json::Value>, i64) -> ControlFlow<()>,
) -> anyhow::Result<bool> {
    let newest_first = query.sort != Sort::Oldest;
    let mut query = query.clone();
    let mut offset = 0usize;
    // The last ID seen: the oldest for a newest-first walk, else the newest.
    let mut last: Option<String> = None;
    let mut empty_pages = 0u32;
    let mut wait_count = 0usize;

    loop {
        let mut pairs = query.to_pairs();
        pairs.push(("offset".into(), offset.to_string()));
        if query.include_nsfw {
            pairs.push(("include_nsfw".into(), "true".into()));
        }
        let page = client.search(within, &pairs).await?;

        if let Some(wait) = page.indexing {
            // 202 (indexing) or a search 429: wait and retry the same page.
            wait_count += 1;
            anyhow::ensure!(
                wait_count <= 12,
                "Search did not become available after 12 waits. Retry later or use a data package."
            );
            tokio::time::sleep(wait).await;
            continue;
        }
        wait_count = 0;
        empty_pages = if page.messages.is_empty() {
            empty_pages + 1
        } else {
            0
        };

        // Each page must go strictly past the last one, or paging is stuck.
        if query.sort != Sort::Relevance {
            let ids = page.messages.iter().filter_map(|m| m["id"].as_str());
            let edge = if newest_first {
                ids.min_by(|a, b| crate::filter::cmp_snowflake(a, b))
            } else {
                ids.max_by(|a, b| crate::filter::cmp_snowflake(a, b))
            };
            if let Some(edge) = edge {
                anyhow::ensure!(
                    last.as_deref().is_none_or(|last| {
                        let order = crate::filter::cmp_snowflake(edge, last);
                        if newest_first {
                            order.is_lt()
                        } else {
                            order.is_gt()
                        }
                    }),
                    "Search repeated a page. Retry later or use a data package to avoid an incomplete result."
                );
                last = Some(edge.to_string());
            }
        }
        let total = page.total_results;
        if on_page(page.messages, total).is_break() {
            return Ok(false);
        }

        offset += PAGE_SIZE;
        if offset as i64 >= total {
            return Ok(true);
        }
        if empty_pages >= MAX_EMPTY_PAGES {
            return Ok(false);
        }
        if offset > MAX_OFFSET {
            if query.sort == Sort::Relevance {
                return Ok(false);
            }
            // Discord's bounds are exclusive: continue from the last ID itself
            // so an adjacent numeric ID is not skipped.
            let cursor: u64 = last
                .as_deref()
                .and_then(crate::selection::parse_id)
                .context(
                    "Search reached Discord's offset limit with no message ID to continue from. Narrow the search with a date range or use a data package.",
                )?;
            if newest_first {
                query.max_id = Some(cursor);
            } else {
                query.min_id = Some(cursor);
            }
            offset = 0;
        }
        let pace = (0.5 + rand::random::<f64>()) * EMPTY_BACKOFF.powi(empty_pages as i32);
        tokio::time::sleep(delay.mul_f64(pace)).await;
    }
}

/// Walk the target and return the deletable, filtered messages as per-channel
/// jobs. It is read-only against Discord: it sends only GET search requests.
pub async fn discover(
    client: &DiscordClient,
    config: &DiscoverConfig,
    filter: &Filter,
) -> anyhow::Result<Discovered> {
    anyhow::ensure!(
        config.guild_id.is_some() || config.channel_ids.len() == 1,
        "A DM search needs exactly one channel ID, but {} were given. Search one DM at a time, or add a server ID.",
        config.channel_ids.len()
    );
    anyhow::ensure!(
        config.channel_ids.len() <= MAX_CHANNELS,
        "You selected {} channels in one server search. Use at most {MAX_CHANNELS} channels per search.",
        config.channel_ids.len()
    );
    for id in std::iter::once(&config.author_id)
        .chain(&config.guild_id)
        .chain(&config.channel_ids)
    {
        validate_id(id)?;
    }

    let within = match &config.guild_id {
        Some(guild) => SearchIn::Guild(guild.clone()),
        None => SearchIn::Channel(config.channel_ids[0].clone()),
    };
    // Search only the signed-in user's messages, newest first.
    let query = SearchQuery {
        author_id: vec![config.author_id.clone()],
        channel_id: if config.guild_id.is_some() {
            config.channel_ids.clone()
        } else {
            Vec::new()
        },
        min_id: filter.after_id,
        max_id: filter.before_id,
        include_nsfw: true,
        ..Default::default()
    };

    let mut by_channel: BTreeMap<String, Vec<u64>> = BTreeMap::new();
    let mut seen = HashSet::new();
    let mut invalid = None;
    let complete = walk(
        client,
        &within,
        &query,
        config.search_delay,
        |messages, _| {
            for value in messages {
                let message: SearchMessage = match serde_json::from_value(value) {
                    Ok(message) => message,
                    Err(error) => {
                        invalid = Some(error);
                        return ControlFlow::Break(());
                    }
                };
                // The search asked for this author, but a run must never touch
                // another account's message, so check each hit again.
                if message.author.id != config.author_id
                    || !is_deletable_type(message.kind, message.pinned, config.include_pinned)
                    || !seen.insert(message.id.clone())
                {
                    continue;
                }
                // Text, type, and date filters are local, so they work the same as
                // for a package. Discord search token matching would be different.
                let kind = classify(
                    &message.content,
                    message.attachments.iter().map(|a| a.filename.as_str()),
                );
                let Some(id) =
                    (message.id.parse().ok()).filter(|&id| filter.keep(id, &message.content, kind))
                else {
                    continue;
                };
                by_channel
                    .entry(message.channel_id.clone())
                    .or_default()
                    .push(id);
            }
            ControlFlow::Continue(())
        },
    )
    .await?;
    if let Some(error) = invalid {
        anyhow::bail!("could not parse search response: {error}");
    }

    let jobs = by_channel
        .into_iter()
        .map(|(channel_id, items)| ChannelJob {
            label: format!("channel {channel_id}"),
            channel_id,
            items,
            verified: true,
        })
        .collect();
    Ok(Discovered { jobs, complete })
}
