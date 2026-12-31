//! `discord search` and `discord export`: find messages with Discord's search
//! filters, print them, or save them (and their files) to a folder.

use std::io::Write;
use std::ops::ControlFlow;
use std::path::{Path, PathBuf};
use std::time::Duration;

use reqwest::Method;
use serde_json::{Value, json};

use discord_toolkit_core::api::{Body, DiscordClient, HttpError, SearchIn};
use discord_toolkit_core::filter::{Filter, Kind, attachment_kind, classify};
use discord_toolkit_core::query::{SearchQuery, Sort, date_or_id, day_range};
use discord_toolkit_core::search::walk;
use discord_toolkit_core::selection::parse_id;

use crate::cli::Ctx;
use crate::output::Invalid;
use crate::resources::{lean_message, snowflake};

#[derive(Debug, Clone, Copy, clap::ValueEnum)]
pub enum SortArg {
    Newest,
    Oldest,
    Relevance,
}

/// Discord's search filters, plus two local ones (`--match`, `--type`).
#[derive(clap::Args, Debug)]
pub struct Filters {
    /// Words in the message text (Discord's word matching).
    #[arg(long, help_heading = "Filters")]
    content: Option<String>,
    /// Written by this user ID, or me (repeat for more).
    #[arg(long, value_name = "USER_ID|me", help_heading = "Filters")]
    from: Vec<String>,
    /// Written by a user, bot, or webhook; prefix - to exclude (--author-type=-bot).
    #[arg(long, allow_hyphen_values = true, help_heading = "Filters")]
    author_type: Vec<String>,
    /// Mentions this user ID, or me (repeat for more).
    #[arg(long, value_name = "USER_ID|me", help_heading = "Filters")]
    mentions: Vec<String>,
    /// Mentions this role ID.
    #[arg(long, value_parser = snowflake, help_heading = "Filters")]
    mentions_role: Vec<String>,
    /// Mentions @everyone or @here.
    #[arg(long, help_heading = "Filters")]
    mention_everyone: bool,
    /// Has a link, embed, file, image, video, sound, sticker, poll, or snapshot; prefix - to exclude (--has=-link).
    #[arg(long, allow_hyphen_values = true, help_heading = "Filters")]
    has: Vec<String>,
    /// In this channel ID, inside a --guild search (repeat for more).
    #[arg(long = "in", value_name = "CHANNEL_ID", value_parser = snowflake, help_heading = "Filters")]
    in_channel: Vec<String>,
    /// Only pinned messages.
    #[arg(long, conflicts_with = "not_pinned", help_heading = "Filters")]
    pinned: bool,
    /// Only messages that are not pinned.
    #[arg(long, help_heading = "Filters")]
    not_pinned: bool,
    /// Before this date (2025-01-31), time (2025-01-31T18:00:00Z), or message ID.
    #[arg(long, help_heading = "Filters")]
    before: Option<String>,
    /// After this date, time, or message ID.
    #[arg(long, help_heading = "Filters")]
    after: Option<String>,
    /// On this UTC day (2025-01-31).
    #[arg(long, conflicts_with_all = ["before", "after"], help_heading = "Filters")]
    during: Option<String>,
    /// Links to this host name, such as github.com.
    #[arg(long, help_heading = "Filters")]
    link_hostname: Vec<String>,
    /// Has an embed of this type: image, video, gif, sound, or article.
    #[arg(long, help_heading = "Filters")]
    embed_type: Vec<String>,
    /// Has an embed from this provider, such as YouTube.
    #[arg(long, help_heading = "Filters")]
    embed_provider: Vec<String>,
    /// Has an attachment with this file name.
    #[arg(long, help_heading = "Filters")]
    attachment_filename: Vec<String>,
    /// Has an attachment with this extension, such as pdf.
    #[arg(long, help_heading = "Filters")]
    attachment_extension: Vec<String>,
    /// Replies to this user ID.
    #[arg(long, value_parser = snowflake, help_heading = "Filters")]
    replied_to_user: Vec<String>,
    /// Replies to this message ID.
    #[arg(long, value_parser = snowflake, help_heading = "Filters")]
    replied_to_message: Vec<String>,
    /// Result order.
    #[arg(long, value_enum, default_value_t = SortArg::Newest, help_heading = "Filters")]
    sort: SortArg,
    /// Leave out age-restricted channels.
    #[arg(long, help_heading = "Filters")]
    no_nsfw: bool,
    /// Local filter after Discord answers: text contains this, or a regex in slashes (/pattern/i).
    #[arg(long = "match", value_name = "TEXT|/REGEX/", help_heading = "Filters")]
    matches: Option<String>,
    /// Local filter: comma-separated types text,media,image,video,audio,voice,file,link.
    #[arg(long = "type", value_name = "TYPES", help_heading = "Filters")]
    types: Option<String>,
}

impl Filters {
    /// The search query, with `me` replaced by the signed-in user's ID.
    async fn query(&self, client: &DiscordClient) -> anyhow::Result<SearchQuery> {
        let needs_me = self.from.iter().chain(&self.mentions).any(|id| id == "me");
        let me = if needs_me {
            Some(client.current_user().await?.id)
        } else {
            None
        };
        let ids = |values: &[String]| -> Vec<String> {
            values
                .iter()
                .map(|v| {
                    if v == "me" {
                        me.clone().unwrap_or_default()
                    } else {
                        v.clone()
                    }
                })
                .collect()
        };
        let invalid = |error: anyhow::Error| Invalid(error.to_string());
        let (mut min_id, mut max_id) = (None, None);
        if let Some(day) = &self.during {
            let (after, before) = day_range(day).map_err(invalid)?;
            (min_id, max_id) = (Some(after), Some(before));
        }
        if let Some(after) = &self.after {
            min_id = Some(date_or_id(after).map_err(invalid)?);
        }
        if let Some(before) = &self.before {
            max_id = Some(date_or_id(before).map_err(invalid)?);
        }
        let query = SearchQuery {
            content: self.content.clone().filter(|c| !c.trim().is_empty()),
            author_id: ids(&self.from),
            author_type: self.author_type.clone(),
            mentions: ids(&self.mentions),
            mentions_role_id: self.mentions_role.clone(),
            mention_everyone: self.mention_everyone,
            has: self.has.clone(),
            channel_id: self.in_channel.clone(),
            pinned: match (self.pinned, self.not_pinned) {
                (true, _) => Some(true),
                (_, true) => Some(false),
                _ => None,
            },
            min_id,
            max_id,
            link_hostname: self.link_hostname.clone(),
            embed_type: self.embed_type.clone(),
            embed_provider: self.embed_provider.clone(),
            attachment_filename: self.attachment_filename.clone(),
            attachment_extension: self.attachment_extension.clone(),
            replied_to_user_id: self.replied_to_user.clone(),
            replied_to_message_id: self.replied_to_message.clone(),
            sort: match self.sort {
                SortArg::Newest => Sort::Newest,
                SortArg::Oldest => Sort::Oldest,
                SortArg::Relevance => Sort::Relevance,
            },
            include_nsfw: !self.no_nsfw,
        };
        query.validate().map_err(invalid)?;
        Ok(query)
    }

    fn local(&self) -> anyhow::Result<Filter> {
        Filter::default()
            .with_inputs(self.matches.as_deref(), self.types.as_deref(), None, None)
            .map_err(|error| Invalid(error.to_string()).into())
    }
}

fn keep(filter: &Filter, message: &Value) -> bool {
    let content = message["content"].as_str().unwrap_or_default();
    let names = message["attachments"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|a| a["filename"].as_str());
    let id = message["id"].as_str().and_then(parse_id).unwrap_or(0);
    filter.keep(id, content, classify(content, names))
}

/// Where to search: a server (optionally one channel), or one channel or DM.
fn search_in(
    guild: Option<&String>,
    channel: Option<&String>,
    query: &mut SearchQuery,
) -> anyhow::Result<SearchIn> {
    match (guild, channel) {
        (Some(guild), channel) => {
            query.channel_id.extend(channel.cloned());
            Ok(SearchIn::Guild(guild.clone()))
        }
        (None, Some(channel)) => {
            if !query.channel_id.is_empty() {
                anyhow::bail!(Invalid(
                    "You used --in without --guild. --in narrows a server search; use --channel alone, or add --guild.".into()
                ));
            }
            Ok(SearchIn::Channel(channel.clone()))
        }
        (None, None) => anyhow::bail!(Invalid(
            "You gave no place to search. Add --guild SERVER_ID (optionally with --in CHANNEL_ID), or --channel CHANNEL_ID for a DM or one channel.".into()
        )),
    }
}

/// The message with its jump link, lean unless `raw`.
fn shaped(message: Value, guild: Option<&str>, raw: bool) -> Value {
    let guild = message["guild_id"]
        .as_str()
        .or(guild)
        .unwrap_or("@me")
        .to_string();
    let url = format!(
        "https://discord.com/channels/{guild}/{}/{}",
        message["channel_id"].as_str().unwrap_or_default(),
        message["id"].as_str().unwrap_or_default()
    );
    let mut out = if raw { message } else { lean_message(&message) };
    out["url"] = url.into();
    out
}

#[derive(clap::Args, Debug)]
pub struct SearchArgs {
    /// Search this server.
    #[arg(long, value_parser = snowflake)]
    guild: Option<String>,
    /// Search this channel or DM (with --guild: one channel of that server).
    #[arg(long, value_parser = snowflake)]
    channel: Option<String>,
    #[command(flatten)]
    filters: Filters,
    /// The most messages to return.
    #[arg(long, default_value_t = 25)]
    limit: usize,
    /// Return every match (Discord serves 25 per page, about one page a second).
    #[arg(long, conflicts_with = "limit")]
    all: bool,
    /// Typical seconds between search pages.
    #[arg(long, default_value_t = 1.0)]
    page_delay: f64,
    /// Also return the N messages before and after each match, from every author (0 to 49).
    #[arg(long, default_value_t = 0, value_parser = clap::value_parser!(u8).range(0..=49))]
    context: u8,
}

/// The `n` messages before and after each hit, from every author, oldest
/// first. Each message gets `hit` and `context_of` (the hit IDs it surrounds).
/// Returns the messages and the number of `around` requests sent.
///
/// Hits are visited oldest first in each channel. A hit that an earlier window
/// already holds with `n` messages on each side needs no request. The
/// neighbors come from the sorted union of a channel's windows: each hit's own
/// window holds all its true neighbors, so the union cannot hide one.
async fn surround(
    client: &DiscordClient,
    hits: &[MessageRef],
    n: usize,
) -> anyhow::Result<(Vec<Value>, usize)> {
    use std::collections::{BTreeMap, BTreeSet};
    let mut by_channel: BTreeMap<&str, BTreeSet<u64>> = BTreeMap::new();
    for (channel, id) in hits {
        by_channel.entry(channel).or_default().insert(*id);
    }
    let mut out = Vec::new();
    let mut requests = 0;
    for (channel, hit_ids) in by_channel {
        let mut fetched: BTreeMap<u64, Value> = BTreeMap::new();
        let mut windows: Vec<(u64, u64)> = Vec::new();
        for &hit in &hit_ids {
            let covered = windows.iter().any(|&(low, high)| {
                (low..=high).contains(&hit)
                    && fetched.range(low..hit).count() >= n
                    && fetched.range(hit + 1..=high).count() >= n
            });
            if covered {
                continue;
            }
            let page = client
                .call(
                    Method::GET,
                    &format!("channels/{channel}/messages"),
                    &[
                        ("around".to_string(), hit.to_string()),
                        ("limit".to_string(), (2 * n + 1).to_string()),
                    ],
                    &Body::None,
                )
                .await?;
            requests += 1;
            let ids: Vec<u64> = page
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|m| Some((m["id"].as_str().and_then(parse_id)?, m.clone())))
                .map(|(id, message)| {
                    fetched.insert(id, message);
                    id
                })
                .collect();
            if let (Some(&low), Some(&high)) = (ids.iter().min(), ids.iter().max()) {
                windows.push((low, high));
            }
        }
        let order: Vec<u64> = fetched.keys().copied().collect();
        let mut context_of: BTreeMap<u64, Vec<String>> = BTreeMap::new();
        for &hit in &hit_ids {
            let Ok(at) = order.binary_search(&hit) else {
                continue;
            };
            for &id in &order[at.saturating_sub(n)..(at + n + 1).min(order.len())] {
                context_of.entry(id).or_default().push(hit.to_string());
            }
        }
        for (id, hits_around) in context_of {
            let mut message = fetched.remove(&id).unwrap_or_default();
            message["hit"] = hit_ids.contains(&id).into();
            message["context_of"] = hits_around.into();
            out.push(message);
        }
    }
    out.sort_by_key(|m| m["id"].as_str().and_then(parse_id));
    Ok((out, requests))
}

/// The (channel ID, message ID) of each message.
fn hit_refs(messages: &[Value]) -> Vec<MessageRef> {
    messages
        .iter()
        .filter_map(|m| {
            Some((
                m["channel_id"].as_str()?.to_string(),
                m["id"].as_str().and_then(parse_id)?,
            ))
        })
        .collect()
}

fn delay(seconds: f64) -> anyhow::Result<Duration> {
    Duration::try_from_secs_f64(seconds).map_err(|_| {
        Invalid(format!(
            "--page-delay {seconds} is not a time. Use seconds from 0, such as 1.0."
        ))
        .into()
    })
}

pub async fn search(args: SearchArgs, ctx: &Ctx) -> anyhow::Result<()> {
    let delay = delay(args.page_delay)?;
    let local = args.filters.local()?;
    let client = ctx.client().await?;
    let mut query = args.filters.query(&client).await?;
    let within = search_in(args.guild.as_ref(), args.channel.as_ref(), &mut query)?;
    let limit = if args.all {
        usize::MAX
    } else {
        args.limit.max(1)
    };
    let mut found = Vec::new();
    let mut total = 0;
    let complete = walk(&client, &within, &query, delay, |hits, reported| {
        total = reported;
        for hit in hits.into_iter().filter(|hit| keep(&local, hit)) {
            found.push(hit);
            if found.len() >= limit {
                return ControlFlow::Break(());
            }
        }
        ControlFlow::Continue(())
    })
    .await?;
    let hits = found.len();
    let mut meta = json!({
        "total_results": total,
        "complete": complete,
        "hint": (!complete).then(|| format!("Showing {hits} of about {total} result(s). Use --limit N or --all for more.")),
    });
    let rows: Vec<Value> = if args.context > 0 {
        let (messages, requests) =
            surround(&client, &hit_refs(&found), args.context.into()).await?;
        meta["hits"] = hits.into();
        meta["context_requests"] = requests.into();
        messages
            .into_iter()
            .map(|message| {
                let (hit, around) = (message["hit"].clone(), message["context_of"].clone());
                let mut row = shaped(message, args.guild.as_deref(), ctx.raw);
                row["hit"] = hit;
                row["context_of"] = around;
                row
            })
            .collect()
    } else {
        found
            .into_iter()
            .map(|hit| shaped(hit, args.guild.as_deref(), ctx.raw))
            .collect()
    };
    ctx.out.list(
        rows,
        &[
            ("ID", "id"),
            ("TIME", "timestamp"),
            ("AUTHOR", "author.username"),
            ("CONTENT", "content"),
        ],
        meta,
    )
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, clap::ValueEnum)]
pub enum ExportFormat {
    /// One JSON message per line (messages.ndjson).
    Ndjson,
    /// One JSON array (messages.json).
    Json,
    /// A table (messages.csv).
    Csv,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, clap::ValueEnum)]
pub enum Download {
    None,
    Images,
    Attachments,
}

#[derive(clap::Args, Debug)]
pub struct ExportArgs {
    /// Export from this server: its search results, or with no Discord filter
    /// the history of every text channel you can read.
    #[arg(long, value_parser = snowflake)]
    guild: Option<String>,
    /// Export this channel or DM (repeat for more; with --guild, only these channels).
    #[arg(long, value_parser = snowflake)]
    channel: Vec<String>,
    #[command(flatten)]
    filters: Filters,
    /// The folder to write to; created when missing.
    #[arg(long, short = 'o')]
    out: PathBuf,
    /// The message file format.
    #[arg(long = "as", value_enum, default_value_t = ExportFormat::Ndjson)]
    file_format: ExportFormat,
    /// Also save attached files: images only, or all attachments.
    #[arg(long, value_enum, default_value_t = Download::None)]
    download: Download,
    /// The most messages to save.
    #[arg(long)]
    limit: Option<usize>,
    /// Typical seconds between search pages.
    #[arg(long, default_value_t = 1.0)]
    page_delay: f64,
    /// Also save the N messages before and after each match, from every
    /// author, to context.<format> (0 to 49; needs a search filter).
    #[arg(long, default_value_t = 0, value_parser = clap::value_parser!(u8).range(0..=49))]
    context: u8,
}

/// A message by (channel ID, message ID).
type MessageRef = (String, u64);

/// One file to fetch: its URL, where to save it, and its size when known.
type FileJob = (String, PathBuf, Option<u64>);

const CSV_HEADERS: [&str; 10] = [
    "id",
    "channel_id",
    "timestamp",
    "author_id",
    "author",
    "content",
    "attachments",
    "url",
    "hit",
    "context_of",
];

/// Writes messages as they arrive, and remembers the files to fetch.
struct Sink {
    format: ExportFormat,
    writer: std::io::BufWriter<std::fs::File>,
    all: Vec<Value>,
    count: usize,
    download: Download,
    files: Vec<FileJob>,
    root: PathBuf,
    guild: Option<String>,
    agent: bool,
    /// (channel ID, message ID) of every message written.
    written: Vec<MessageRef>,
}

impl Sink {
    fn create(file: &Path, args: &ExportArgs, agent: bool) -> anyhow::Result<Self> {
        Ok(Self {
            format: args.file_format,
            writer: std::io::BufWriter::new(std::fs::File::create(file)?),
            all: Vec::new(),
            count: 0,
            download: args.download,
            files: Vec::new(),
            root: args.out.clone(),
            guild: args.guild.clone(),
            agent,
            written: Vec::new(),
        })
    }

    fn push(&mut self, message: Value) -> anyhow::Result<()> {
        self.written
            .extend(hit_refs(std::slice::from_ref(&message)));
        let (hit, around) = (message["hit"].clone(), message["context_of"].clone());
        let mut message = shaped(message, self.guild.as_deref(), true);
        if !hit.is_null() {
            message["hit"] = hit;
            message["context_of"] = around;
        }
        self.plan_files(&message);
        match self.format {
            ExportFormat::Ndjson => writeln!(self.writer, "{}", serde_json::to_string(&message)?)?,
            ExportFormat::Json => self.all.push(message),
            ExportFormat::Csv => {
                let mut csv = csv::WriterBuilder::new().from_writer(&mut self.writer);
                if self.count == 0 {
                    csv.write_record(CSV_HEADERS)?;
                }
                let text = |key: &str| {
                    crate::output::path(&message, key)
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .to_string()
                };
                let attachments = message["attachments"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|a| a["url"].as_str())
                    .collect::<Vec<_>>()
                    .join(" ");
                csv.write_record([
                    text("id"),
                    text("channel_id"),
                    text("timestamp"),
                    text("author.id"),
                    text("author.username"),
                    text("content"),
                    attachments,
                    text("url"),
                    message["hit"]
                        .as_bool()
                        .map(|hit| hit.to_string())
                        .unwrap_or_default(),
                    message["context_of"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(Value::as_str)
                        .collect::<Vec<_>>()
                        .join(" "),
                ])?;
                csv.flush()?;
            }
        }
        self.count += 1;
        if !self.agent && self.count.is_multiple_of(100) {
            eprint!("\rSaved {} message(s)…", self.count);
        }
        Ok(())
    }

    fn plan_files(&mut self, message: &Value) {
        if self.download == Download::None {
            return;
        }
        let channel = message["channel_id"].as_str().unwrap_or("unknown");
        let id = message["id"].as_str().unwrap_or("unknown");
        for (index, attachment) in message["attachments"]
            .as_array()
            .into_iter()
            .flatten()
            .enumerate()
        {
            let (Some(url), Some(name)) =
                (attachment["url"].as_str(), attachment["filename"].as_str())
            else {
                continue;
            };
            let image = attachment["content_type"]
                .as_str()
                .is_some_and(|t| t.starts_with("image/"))
                || attachment_kind(name) == Kind::IMAGE;
            if self.download == Download::Images && !image {
                continue;
            }
            let safe: String = name
                .chars()
                .map(|c| {
                    if c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_') {
                        c
                    } else {
                        '_'
                    }
                })
                .take(100)
                .collect();
            let path = self
                .root
                .join("files")
                .join(channel)
                .join(format!("{id}-{index}-{safe}"));
            self.files
                .push((url.to_string(), path, attachment["size"].as_u64()));
        }
    }

    fn finish(mut self) -> anyhow::Result<(usize, Vec<FileJob>, Vec<MessageRef>)> {
        if self.format == ExportFormat::Json {
            serde_json::to_writer_pretty(&mut self.writer, &self.all)?;
            writeln!(self.writer)?;
        }
        if self.format == ExportFormat::Csv && self.count == 0 {
            writeln!(self.writer, "{}", CSV_HEADERS.join(","))?;
        }
        self.writer.flush()?;
        if !self.agent && self.count >= 100 {
            eprintln!();
        }
        Ok((self.count, self.files, self.written))
    }
}

/// Only Discord's file hosts (or a loopback test server) receive download requests.
fn file_url(url: &str) -> Option<reqwest::Url> {
    let url = reqwest::Url::parse(url).ok()?;
    let host = url.host_str()?;
    let discord =
        url.scheme() == "https" && matches!(host, "cdn.discordapp.com" | "media.discordapp.net");
    let loopback = url.scheme() == "http"
        && (host == "localhost"
            || host
                .parse::<std::net::IpAddr>()
                .is_ok_and(|ip| ip.is_loopback()));
    (discord || loopback).then_some(url)
}

/// Fetch the files with a plain client: no token and no client headers.
async fn download(files: Vec<FileJob>, agent: bool) -> (usize, usize, Vec<Value>) {
    let client = match reqwest::Client::builder()
        .timeout(Duration::from_secs(120))
        .build()
    {
        Ok(client) => client,
        Err(error) => return (0, 0, vec![json!({"error": error.to_string()})]),
    };
    let (mut saved, mut skipped, mut failed) = (0, 0, Vec::new());
    let total = files.len();
    for (index, (url, path, size)) in files.into_iter().enumerate() {
        if let (Ok(meta), Some(size)) = (std::fs::metadata(&path), size)
            && meta.len() == size
        {
            skipped += 1;
            continue;
        }
        let result = async {
            let target = file_url(&url).ok_or_else(|| anyhow::anyhow!("not a Discord file URL"))?;
            let bytes = client
                .get(target)
                .send()
                .await?
                .error_for_status()?
                .bytes()
                .await?;
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent)?;
            }
            let partial = path.with_extension("part");
            std::fs::write(&partial, &bytes)?;
            std::fs::rename(&partial, &path)?;
            anyhow::Ok(())
        }
        .await;
        match result {
            Ok(()) => saved += 1,
            Err(error) => failed.push(json!({"url": url, "error": error.to_string()})),
        }
        if !agent {
            eprint!("\rFiles {}/{total}…", index + 1);
        }
    }
    if !agent && total > 0 {
        eprintln!();
    }
    (saved, skipped, failed)
}

/// The channels of a server whose history holds messages.
async fn text_channels(client: &DiscordClient, guild: &str) -> anyhow::Result<Vec<String>> {
    let channels = client
        .call(
            Method::GET,
            &format!("guilds/{guild}/channels"),
            &[],
            &Body::None,
        )
        .await?;
    // Text, voice (text in voice), announcement, and stage channels.
    Ok(channels
        .as_array()
        .into_iter()
        .flatten()
        .filter(|c| matches!(c["type"].as_u64(), Some(0 | 2 | 5 | 13)))
        .filter_map(|c| c["id"].as_str().map(String::from))
        .collect())
}

pub async fn export(args: ExportArgs, ctx: &Ctx) -> anyhow::Result<()> {
    let delay = delay(args.page_delay)?;
    let local = args.filters.local()?;
    let client = ctx.client().await?;
    let mut query = args.filters.query(&client).await?;
    let limit = args.limit.unwrap_or(usize::MAX);
    std::fs::create_dir_all(&args.out).map_err(|error| {
        Invalid(format!(
            "Cannot create --out {}: {error}. Give a folder you can write to.",
            args.out.display()
        ))
    })?;
    let use_search = query.filters();
    if args.context > 0 && !use_search {
        anyhow::bail!(Invalid(
            "You used --context without a search filter. Without a filter, export saves full history, which already holds every surrounding message. Add a filter such as --from or --content, or remove --context.".into()
        ));
    }
    let extension = match args.file_format {
        ExportFormat::Ndjson => "ndjson",
        ExportFormat::Json => "json",
        ExportFormat::Csv => "csv",
    };
    let file = args.out.join(format!("messages.{extension}"));
    let mut sink = Sink::create(&file, &args, ctx.out.agent)?;
    let mut skipped_channels = Vec::new();
    let complete = if use_search {
        // Discord's index: one search per place.
        let places: Vec<SearchIn> = match (&args.guild, args.channel.as_slice()) {
            (Some(guild), channels) => {
                query.channel_id.extend(channels.iter().cloned());
                vec![SearchIn::Guild(guild.clone())]
            }
            (None, []) => vec![search_in(None, None, &mut query)?],
            (None, channels) => channels
                .iter()
                .map(|c| SearchIn::Channel(c.clone()))
                .collect(),
        };
        let mut complete = true;
        let mut failure = None;
        for within in places {
            complete &= walk(&client, &within, &query, delay, |hits, _| {
                for hit in hits.into_iter().filter(|hit| keep(&local, hit)) {
                    if sink.count >= limit {
                        return ControlFlow::Break(());
                    }
                    if let Err(error) = sink.push(hit) {
                        failure = Some(error);
                        return ControlFlow::Break(());
                    }
                }
                ControlFlow::Continue(())
            })
            .await?;
            if let Some(error) = failure.take() {
                return Err(error);
            }
        }
        complete
    } else {
        // Exact history, channel by channel, newest first.
        let channels = match (&args.guild, args.channel.is_empty()) {
            (Some(guild), true) => text_channels(&client, guild).await?,
            (None, true) => {
                search_in(None, None, &mut query)?;
                Vec::new()
            }
            (_, false) => args.channel.clone(),
        };
        let mut complete = true;
        'channels: for channel in channels {
            let mut before: Option<String> = None;
            loop {
                let mut params = vec![("limit".to_string(), "100".to_string())];
                params.extend(before.clone().map(|id| ("before".to_string(), id)));
                let page = match client
                    .call(
                        Method::GET,
                        &format!("channels/{channel}/messages"),
                        &params,
                        &Body::None,
                    )
                    .await
                {
                    Ok(page) => page,
                    // A server can hold channels that this account cannot read.
                    Err(error)
                        if args.guild.is_some()
                            && args.channel.is_empty()
                            && error
                                .downcast_ref::<HttpError>()
                                .is_some_and(|e| e.status == 403) =>
                    {
                        skipped_channels.push(channel.clone());
                        continue 'channels;
                    }
                    Err(error) => return Err(error),
                };
                let page = page.as_array().cloned().unwrap_or_default();
                before = page
                    .iter()
                    .filter_map(|m| m["id"].as_str().and_then(parse_id))
                    .min()
                    .map(|id| id.to_string());
                let count = page.len();
                for message in page.into_iter().filter(|m| keep(&local, m)) {
                    if sink.count >= limit {
                        complete = false;
                        break 'channels;
                    }
                    sink.push(message)?;
                }
                if count < 100 {
                    break;
                }
            }
        }
        complete
    };
    let (messages, mut files, hits) = sink.finish()?;
    let mut context = Value::Null;
    if args.context > 0 {
        let (around, requests) = surround(&client, &hits, args.context.into()).await?;
        let context_file = args.out.join(format!("context.{extension}"));
        let mut context_sink = Sink::create(&context_file, &args, ctx.out.agent)?;
        for message in around {
            context_sink.push(message)?;
        }
        let (count, context_files, _) = context_sink.finish()?;
        // The hits' files are already planned.
        let mut planned: std::collections::HashSet<PathBuf> =
            files.iter().map(|(_, path, _)| path.clone()).collect();
        files.extend(
            context_files
                .into_iter()
                .filter(|(_, path, _)| planned.insert(path.clone())),
        );
        context = json!({"messages": count, "file": context_file, "requests": requests});
    }
    let (saved, skipped, failed) = download(files, ctx.out.agent).await;
    let summary = json!({
        "context": context,
        "messages": messages,
        "file": file,
        "files": saved,
        "skipped_files": skipped,
        "failed_files": failed,
        "out": args.out,
        "source": if use_search { "search" } else { "history" },
        "complete": complete,
        "skipped_channels": skipped_channels,
    });
    ctx.out.item(summary, |s| {
        let mut text = format!("Saved {messages} message(s) to {}", Path::new(s["file"].as_str().unwrap_or_default()).display());
        if args.download != Download::None {
            text.push_str(&format!(
                " and {saved} file(s) to {}",
                args.out.join("files").display()
            ));
            if skipped > 0 {
                text.push_str(&format!(" ({skipped} already saved)"));
            }
        }
        text.push('.');
        if let Some(count) = s["context"]["messages"].as_u64() {
            text.push_str(&format!(
                "\nSaved {count} message(s) with their surroundings to {}.",
                Path::new(s["context"]["file"].as_str().unwrap_or_default()).display()
            ));
        }
        if let Some(failed) = s["failed_files"].as_array().filter(|f| !f.is_empty()) {
            text.push_str(&format!("\n{} file(s) failed; run the export again to retry them.", failed.len()));
        }
        if !skipped_channels.is_empty() {
            text.push_str(&format!("\nSkipped {} channel(s) that your account cannot read.", skipped_channels.len()));
        }
        if !complete {
            text.push_str("\nThe export stopped early (limit reached, or Discord's search stopped); some messages can be missing.");
        }
        text
    })
}
