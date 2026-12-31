//! Resource commands: `user`, `guild`, `channel`, `dm`, `message`, and the raw
//! `api` command. Each command is one or a few `DiscordClient::call`s.

use std::path::PathBuf;

use clap::Subcommand;
use reqwest::Method;
use serde_json::{Map, Value, json};

use discord_toolkit_core::api::{Body, Upload};
use discord_toolkit_core::selection::parse_id;

use crate::cli::Ctx;
use crate::output::Invalid;

/// A clap value parser for Discord IDs (snowflakes).
pub fn snowflake(text: &str) -> Result<String, String> {
    parse_id(text).map(|_| text.to_string()).ok_or_else(|| {
        format!("{text:?} is not a Discord ID. Use the decimal ID (enable Developer Mode in Discord, then right-click and Copy ID).")
    })
}

#[derive(Subcommand, Debug)]
pub enum UserCommand {
    /// Your own account.
    Me,
    /// A user by ID.
    Get {
        #[arg(value_parser = snowflake)]
        id: String,
    },
    /// A user's profile: bio, connected accounts, and mutual servers.
    Profile {
        #[arg(value_parser = snowflake)]
        id: String,
    },
}

#[derive(Subcommand, Debug)]
pub enum GuildCommand {
    /// The servers you are in.
    #[command(visible_alias = "ls")]
    List,
    /// One server, with member counts.
    Get {
        #[arg(value_parser = snowflake)]
        id: String,
    },
    /// A server's channels.
    Channels {
        #[arg(value_parser = snowflake)]
        id: String,
    },
    /// A server's roles.
    Roles {
        #[arg(value_parser = snowflake)]
        id: String,
    },
    /// Leave a server (needs --yes).
    Leave {
        #[arg(value_parser = snowflake)]
        id: String,
    },
}

#[derive(Debug, Clone, Copy, clap::ValueEnum)]
pub enum ChannelKind {
    Text,
    Voice,
    Category,
    Announcement,
    Stage,
    Forum,
}

impl ChannelKind {
    fn code(self) -> u8 {
        match self {
            Self::Text => 0,
            Self::Voice => 2,
            Self::Category => 4,
            Self::Announcement => 5,
            Self::Stage => 13,
            Self::Forum => 15,
        }
    }
}

#[derive(Subcommand, Debug)]
pub enum ChannelCommand {
    /// One channel, thread, or DM.
    Get {
        #[arg(value_parser = snowflake)]
        id: String,
    },
    /// Create a channel in a server.
    Create {
        /// The server.
        #[arg(long, value_parser = snowflake)]
        guild: String,
        #[arg(long)]
        name: String,
        #[arg(long, value_enum, default_value_t = ChannelKind::Text)]
        r#type: ChannelKind,
        #[arg(long)]
        topic: Option<String>,
        /// The category to put the channel in.
        #[arg(long, value_parser = snowflake)]
        parent: Option<String>,
        #[arg(long)]
        nsfw: bool,
    },
    /// Change a channel's name, topic, category, age restriction, or slow mode.
    Edit {
        #[arg(value_parser = snowflake)]
        id: String,
        #[arg(long)]
        name: Option<String>,
        #[arg(long)]
        topic: Option<String>,
        #[arg(long, value_parser = snowflake)]
        parent: Option<String>,
        #[arg(long)]
        nsfw: Option<bool>,
        /// Seconds between messages per user (0 to 21600).
        #[arg(long)]
        slowmode: Option<u32>,
    },
    /// Delete a channel, or close a DM (needs --yes).
    Delete {
        #[arg(value_parser = snowflake)]
        id: String,
    },
    /// The archived public threads of a channel.
    Threads {
        #[arg(value_parser = snowflake)]
        id: String,
    },
    /// Start a thread in a channel, optionally from a message.
    ThreadCreate {
        #[arg(value_parser = snowflake)]
        id: String,
        #[arg(long)]
        name: String,
        /// Start the thread from this message.
        #[arg(long, value_parser = snowflake)]
        message: Option<String>,
    },
}

#[derive(Subcommand, Debug)]
pub enum DmCommand {
    /// Your DMs and group DMs.
    #[command(visible_alias = "ls")]
    List,
    /// Open (or find) the DM with a user.
    Open {
        #[arg(value_parser = snowflake)]
        user: String,
    },
}

#[derive(Subcommand, Debug)]
pub enum MessageCommand {
    /// A channel's messages, newest first.
    #[command(visible_alias = "ls")]
    List {
        #[arg(value_parser = snowflake)]
        channel: String,
        /// How many messages to return; more than 100 reads several pages.
        #[arg(long, default_value_t = 50)]
        limit: usize,
        /// Only messages older than this message ID.
        #[arg(long, value_parser = snowflake, conflicts_with_all = ["after", "around"])]
        before: Option<String>,
        /// Only messages newer than this message ID.
        #[arg(long, value_parser = snowflake, conflicts_with = "around")]
        after: Option<String>,
        /// Messages around this message ID (at most 100).
        #[arg(long, value_parser = snowflake)]
        around: Option<String>,
    },
    /// One message.
    Get {
        #[arg(value_parser = snowflake)]
        channel: String,
        #[arg(value_parser = snowflake)]
        id: String,
    },
    /// Send a message, with optional files and reply.
    Send {
        #[arg(value_parser = snowflake)]
        channel: String,
        #[command(flatten)]
        text: Text,
        /// Reply to this message ID.
        #[arg(long, value_parser = snowflake)]
        reply_to: Option<String>,
        /// Attach a file (repeat for more files).
        #[arg(long)]
        file: Vec<PathBuf>,
        /// Do not notify the people the message mentions.
        #[arg(long)]
        silent: bool,
    },
    /// Replace a message's text.
    Edit {
        #[arg(value_parser = snowflake)]
        channel: String,
        #[arg(value_parser = snowflake)]
        id: String,
        #[command(flatten)]
        text: Text,
    },
    /// Delete a message (needs --yes).
    Delete {
        #[arg(value_parser = snowflake)]
        channel: String,
        #[arg(value_parser = snowflake)]
        id: String,
    },
    /// Pin a message.
    Pin {
        #[arg(value_parser = snowflake)]
        channel: String,
        #[arg(value_parser = snowflake)]
        id: String,
    },
    /// Unpin a message.
    Unpin {
        #[arg(value_parser = snowflake)]
        channel: String,
        #[arg(value_parser = snowflake)]
        id: String,
    },
    /// A channel's pinned messages.
    Pins {
        #[arg(value_parser = snowflake)]
        channel: String,
    },
    /// Add your reaction: a Unicode emoji, or a custom one as name:id.
    React {
        #[arg(value_parser = snowflake)]
        channel: String,
        #[arg(value_parser = snowflake)]
        id: String,
        emoji: String,
    },
    /// Remove your reaction.
    Unreact {
        #[arg(value_parser = snowflake)]
        channel: String,
        #[arg(value_parser = snowflake)]
        id: String,
        emoji: String,
    },
    /// The users who reacted with an emoji.
    Reactions {
        #[arg(value_parser = snowflake)]
        channel: String,
        #[arg(value_parser = snowflake)]
        id: String,
        emoji: String,
        #[arg(long, default_value_t = 25)]
        limit: u8,
    },
    /// Show "typing..." in a channel for a few seconds.
    Typing {
        #[arg(value_parser = snowflake)]
        channel: String,
    },
}

/// Message text: inline, or from a file (`-` for stdin).
#[derive(clap::Args, Debug)]
pub struct Text {
    /// The message text.
    #[arg(long, conflicts_with = "content_file")]
    content: Option<String>,
    /// Read the message text from a file, or - for stdin.
    #[arg(long)]
    content_file: Option<PathBuf>,
}

impl Text {
    fn read(&self) -> anyhow::Result<Option<String>> {
        Ok(match (&self.content, &self.content_file) {
            (Some(text), _) => Some(text.clone()),
            (None, Some(path)) if path.as_os_str() == "-" => {
                let mut text = String::new();
                std::io::Read::read_to_string(&mut std::io::stdin(), &mut text)?;
                Some(text)
            }
            (None, Some(path)) => Some(std::fs::read_to_string(path).map_err(|error| {
                Invalid(format!(
                    "Cannot read --content-file {}: {error}. Give a readable text file, or - for stdin.",
                    path.display()
                ))
            })?),
            (None, None) => None,
        })
    }
}

/// The message fields that matter, without avatars, flags, and nulls. `--raw`
/// keeps Discord's full object.
pub fn lean_message(message: &Value) -> Value {
    let author = &message["author"];
    let mut out = json!({
        "id": message["id"],
        "channel_id": message["channel_id"],
        "author": {
            "id": author["id"],
            "username": author["username"],
            "global_name": author["global_name"],
        },
        "timestamp": message["timestamp"],
        "content": message["content"],
    });
    let mut put = |key: &str, value: Value| {
        let empty = match &value {
            Value::Null | Value::Bool(false) => true,
            Value::Array(items) => items.is_empty(),
            _ => false,
        };
        if !empty {
            out[key] = value;
        }
    };
    put(
        "type",
        message["type"]
            .clone()
            .as_i64()
            .filter(|&kind| kind != 0)
            .into(),
    );
    put("bot", author["bot"].clone());
    put("edited_timestamp", message["edited_timestamp"].clone());
    put("pinned", message["pinned"].clone());
    put(
        "reply_to",
        message["message_reference"]["message_id"].clone(),
    );
    put(
        "attachments",
        message["attachments"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|a| json!({"filename": a["filename"], "url": a["url"], "content_type": a["content_type"], "size": a["size"]}))
            .collect(),
    );
    put(
        "embeds",
        message["embeds"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|e| {
                let mut embed = Map::new();
                for key in ["type", "url", "title", "description"] {
                    if !e[key].is_null() {
                        embed.insert(key.into(), e[key].clone());
                    }
                }
                Value::Object(embed)
            })
            .collect(),
    );
    put(
        "mentions",
        message["mentions"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|user| user["id"].clone())
            .collect(),
    );
    put(
        "reactions",
        message["reactions"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|r| json!({"emoji": emoji_label(&r["emoji"]), "count": r["count"]}))
            .collect(),
    );
    put("thread_id", message["thread"]["id"].clone());
    out
}

fn emoji_label(emoji: &Value) -> String {
    match (emoji["name"].as_str(), emoji["id"].as_str()) {
        (Some(name), Some(id)) => format!("{name}:{id}"),
        (Some(name), None) => name.to_string(),
        _ => String::new(),
    }
}

const MESSAGE_COLUMNS: &[(&str, &str)] = &[
    ("ID", "id"),
    ("TIME", "timestamp"),
    ("AUTHOR", "author.username"),
    ("CONTENT", "content"),
];

/// A message as text: the header line, the text, and the attachments.
pub fn message_text(message: &Value) -> String {
    let mut text = format!(
        "{} {} in {} at {}\n{}",
        message["author"]["username"].as_str().unwrap_or("?"),
        message["id"].as_str().unwrap_or_default(),
        message["channel_id"].as_str().unwrap_or_default(),
        message["timestamp"].as_str().unwrap_or_default(),
        message["content"].as_str().unwrap_or_default()
    );
    for attachment in message["attachments"].as_array().into_iter().flatten() {
        text.push_str(&format!(
            "\n[file] {}",
            attachment["url"].as_str().unwrap_or_default()
        ));
    }
    text
}

fn pretty(value: &Value) -> String {
    serde_json::to_string_pretty(value).unwrap_or_default()
}

/// Percent-encode a path segment (everything except unreserved characters).
fn encode_segment(text: &str) -> String {
    text.bytes()
        .map(|byte| match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => {
                (byte as char).to_string()
            }
            _ => format!("%{byte:02X}"),
        })
        .collect()
}

/// A reaction path segment: a Unicode emoji, `name:id`, or `<:name:id>` as Discord shows it.
fn emoji_segment(emoji: &str) -> anyhow::Result<String> {
    let emoji = emoji.trim();
    let emoji = emoji
        .strip_prefix('<')
        .and_then(|e| e.strip_suffix('>'))
        .map(|e| e.trim_start_matches("a:").trim_start_matches(':'))
        .unwrap_or(emoji);
    if emoji.is_empty() {
        anyhow::bail!(Invalid(
            "You gave an empty emoji. Use a Unicode emoji such as 👍, or a custom emoji as name:id.".into()
        ));
    }
    Ok(encode_segment(emoji))
}

impl Ctx {
    async fn get(&self, path: &str, query: &[(&str, String)]) -> anyhow::Result<Value> {
        let query: Vec<(String, String)> = query
            .iter()
            .map(|(k, v)| (k.to_string(), v.clone()))
            .collect();
        self.client()
            .await?
            .call(Method::GET, path, &query, &Body::None)
            .await
    }

    async fn write(&self, method: Method, path: &str, body: Body) -> anyhow::Result<Value> {
        self.client().await?.call(method, path, &[], &body).await
    }

    fn messages(&self, messages: Vec<Value>) -> Vec<Value> {
        if self.raw {
            messages
        } else {
            messages.iter().map(lean_message).collect()
        }
    }

    fn message(&self, message: Value) -> Value {
        if self.raw {
            message
        } else {
            lean_message(&message)
        }
    }
}

fn array(value: Value) -> Vec<Value> {
    match value {
        Value::Array(items) => items,
        Value::Null => Vec::new(),
        other => vec![other],
    }
}

pub async fn user(command: UserCommand, ctx: &Ctx) -> anyhow::Result<()> {
    let data = match command {
        UserCommand::Me => ctx.get("users/@me", &[]).await?,
        UserCommand::Get { id } => ctx.get(&format!("users/{id}"), &[]).await?,
        UserCommand::Profile { id } => {
            ctx.get(
                &format!("users/{id}/profile"),
                &[("with_mutual_guilds", "true".into())],
            )
            .await?
        }
    };
    ctx.out.item(data, |user| {
        let user = if user["user"].is_object() {
            &user["user"]
        } else {
            user
        };
        format!(
            "{} (@{}) id {}",
            user["global_name"].as_str().unwrap_or_default(),
            user["username"].as_str().unwrap_or_default(),
            user["id"].as_str().unwrap_or_default()
        )
    })
}

pub async fn guild(command: GuildCommand, ctx: &Ctx) -> anyhow::Result<()> {
    let out = &ctx.out;
    match command {
        GuildCommand::List => {
            let guilds = ctx.client().await?.guilds().await?;
            let rows = guilds.into_iter().map(|g| json!(g)).collect();
            out.list(rows, &[("ID", "id"), ("NAME", "name")], Value::Null)
        }
        GuildCommand::Get { id } => {
            let guild = ctx
                .get(&format!("guilds/{id}"), &[("with_counts", "true".into())])
                .await?;
            out.item(guild, |g| {
                format!(
                    "{} (id {})\nmembers: {} (online {})",
                    g["name"].as_str().unwrap_or_default(),
                    g["id"].as_str().unwrap_or_default(),
                    g["approximate_member_count"],
                    g["approximate_presence_count"]
                )
            })
        }
        GuildCommand::Channels { id } => {
            let channels = array(ctx.get(&format!("guilds/{id}/channels"), &[]).await?);
            out.list(
                channels,
                &[
                    ("ID", "id"),
                    ("TYPE", "type"),
                    ("PARENT", "parent_id"),
                    ("NAME", "name"),
                ],
                Value::Null,
            )
        }
        GuildCommand::Roles { id } => {
            let roles = array(ctx.get(&format!("guilds/{id}/roles"), &[]).await?);
            out.list(
                roles,
                &[("ID", "id"), ("POSITION", "position"), ("NAME", "name")],
                Value::Null,
            )
        }
        GuildCommand::Leave { id } => {
            out.confirm(&format!("Leaving server {id}"))?;
            ctx.write(
                Method::DELETE,
                &format!("users/@me/guilds/{id}"),
                Body::Json(json!({"lurking": false})),
            )
            .await?;
            out.item(json!({"left": id}), |_| format!("Left server {id}."))
        }
    }
}

pub async fn channel(command: ChannelCommand, ctx: &Ctx) -> anyhow::Result<()> {
    let out = &ctx.out;
    let channel_text = |c: &Value| {
        format!(
            "{} (id {}, type {})\n{}",
            c["name"].as_str().unwrap_or("(no name)"),
            c["id"].as_str().unwrap_or_default(),
            c["type"],
            c["topic"].as_str().unwrap_or_default()
        )
    };
    match command {
        ChannelCommand::Get { id } => {
            out.item(ctx.get(&format!("channels/{id}"), &[]).await?, channel_text)
        }
        ChannelCommand::Create {
            guild,
            name,
            r#type,
            topic,
            parent,
            nsfw,
        } => {
            let mut body = json!({"name": name, "type": r#type.code()});
            if let Some(topic) = topic {
                body["topic"] = topic.into();
            }
            if let Some(parent) = parent {
                body["parent_id"] = parent.into();
            }
            if nsfw {
                body["nsfw"] = true.into();
            }
            let created = ctx
                .write(
                    Method::POST,
                    &format!("guilds/{guild}/channels"),
                    Body::Json(body),
                )
                .await?;
            out.item(created, channel_text)
        }
        ChannelCommand::Edit {
            id,
            name,
            topic,
            parent,
            nsfw,
            slowmode,
        } => {
            let mut body = Map::new();
            if let Some(name) = name {
                body.insert("name".into(), name.into());
            }
            if let Some(topic) = topic {
                body.insert("topic".into(), topic.into());
            }
            if let Some(parent) = parent {
                body.insert("parent_id".into(), parent.into());
            }
            if let Some(nsfw) = nsfw {
                body.insert("nsfw".into(), nsfw.into());
            }
            if let Some(slowmode) = slowmode {
                body.insert("rate_limit_per_user".into(), slowmode.into());
            }
            if body.is_empty() {
                anyhow::bail!(Invalid(
                    "You gave nothing to change. Add at least one of --name, --topic, --parent, --nsfw, or --slowmode.".into()
                ));
            }
            let edited = ctx
                .write(
                    Method::PATCH,
                    &format!("channels/{id}"),
                    Body::Json(Value::Object(body)),
                )
                .await?;
            out.item(edited, channel_text)
        }
        ChannelCommand::Delete { id } => {
            out.confirm(&format!("Deleting channel {id}"))?;
            let deleted = ctx
                .write(Method::DELETE, &format!("channels/{id}"), Body::None)
                .await?;
            out.item(deleted, |_| format!("Deleted channel {id}."))
        }
        ChannelCommand::Threads { id } => {
            let page = ctx
                .get(&format!("channels/{id}/threads/archived/public"), &[])
                .await?;
            out.list(
                array(page["threads"].clone()),
                &[
                    ("ID", "id"),
                    ("MESSAGES", "message_count"),
                    ("NAME", "name"),
                ],
                json!({"has_more": page["has_more"]}),
            )
        }
        ChannelCommand::ThreadCreate { id, name, message } => {
            let (path, body) = match message {
                Some(message) => (
                    format!("channels/{id}/messages/{message}/threads"),
                    json!({"name": name}),
                ),
                // 11 is a public thread.
                None => (
                    format!("channels/{id}/threads"),
                    json!({"name": name, "type": 11}),
                ),
            };
            out.item(
                ctx.write(Method::POST, &path, Body::Json(body)).await?,
                channel_text,
            )
        }
    }
}

pub async fn dm(command: DmCommand, ctx: &Ctx) -> anyhow::Result<()> {
    let out = &ctx.out;
    match command {
        DmCommand::List => {
            let dms = ctx.client().await?.dms().await?;
            let rows = dms
                .into_iter()
                .map(|c| {
                    let label = c.label();
                    let mut row = json!(c);
                    row["label"] = label.into();
                    row
                })
                .collect();
            out.list(
                rows,
                &[("ID", "id"), ("TYPE", "type"), ("WITH", "label")],
                Value::Null,
            )
        }
        DmCommand::Open { user } => {
            let channel = ctx
                .write(
                    Method::POST,
                    "users/@me/channels",
                    Body::Json(json!({"recipients": [user]})),
                )
                .await?;
            out.item(channel, |c| {
                format!("DM channel {}", c["id"].as_str().unwrap_or_default())
            })
        }
    }
}

/// Read up to `limit` messages of a channel, 100 per request: backward from
/// `before` (or the newest), or forward from `after`.
pub async fn history(
    ctx: &Ctx,
    channel: &str,
    limit: usize,
    before: Option<String>,
    after: Option<String>,
) -> anyhow::Result<Vec<Value>> {
    let client = ctx.client().await?;
    let mut messages: Vec<Value> = Vec::new();
    let (mut before, mut after) = (before, after);
    while messages.len() < limit {
        let page_size = (limit - messages.len()).min(100);
        let mut query = vec![("limit".to_string(), page_size.to_string())];
        if let Some(id) = &before {
            query.push(("before".into(), id.clone()));
        }
        if let Some(id) = &after {
            query.push(("after".into(), id.clone()));
        }
        let page = array(
            client
                .call(
                    Method::GET,
                    &format!("channels/{channel}/messages"),
                    &query,
                    &Body::None,
                )
                .await?,
        );
        let count = page.len();
        let ids = page
            .iter()
            .filter_map(|m| m["id"].as_str().and_then(parse_id));
        if after.is_some() {
            after = ids.max().map(|id| id.to_string());
        } else {
            before = ids.min().map(|id| id.to_string());
        }
        messages.extend(page);
        if count < page_size {
            break;
        }
    }
    // Newest first, whichever way the pages were read.
    messages.sort_by_key(|m| std::cmp::Reverse(m["id"].as_str().and_then(parse_id)));
    Ok(messages)
}

pub async fn message(command: MessageCommand, ctx: &Ctx) -> anyhow::Result<()> {
    let out = &ctx.out;
    // Pin and React add; Unpin and Unreact remove.
    let adds = matches!(
        command,
        MessageCommand::Pin { .. } | MessageCommand::React { .. }
    );
    match command {
        MessageCommand::List {
            channel,
            limit,
            before,
            after,
            around,
        } => {
            let messages = match around {
                Some(id) => array(
                    ctx.get(
                        &format!("channels/{channel}/messages"),
                        &[("around", id), ("limit", limit.clamp(1, 100).to_string())],
                    )
                    .await?,
                ),
                None => history(ctx, &channel, limit, before, after).await?,
            };
            out.list(ctx.messages(messages), MESSAGE_COLUMNS, Value::Null)
        }
        MessageCommand::Get { channel, id } => {
            // Users read one message through history centred on it.
            let page = array(
                ctx.get(
                    &format!("channels/{channel}/messages"),
                    &[("around", id.clone()), ("limit", "1".into())],
                )
                .await?,
            );
            let message = page.into_iter().find(|m| m["id"] == id.as_str()).ok_or_else(|| {
                anyhow::anyhow!(
                    "Message {id} is not in channel {channel}. Check both IDs, and that your account can read the channel's history."
                )
            })?;
            out.item(ctx.message(message), message_text)
        }
        MessageCommand::Send {
            channel,
            text,
            reply_to,
            file,
            silent,
        } => {
            let content = text.read()?;
            if content.as_deref().is_none_or(str::is_empty) && file.is_empty() {
                anyhow::bail!(Invalid(
                    "You gave nothing to send. Add --content TEXT, --content-file PATH, or --file PATH.".into()
                ));
            }
            let mut payload = json!({});
            if let Some(content) = content {
                payload["content"] = content.into();
            }
            if let Some(reply_to) = reply_to {
                payload["message_reference"] =
                    json!({"message_id": reply_to, "channel_id": channel});
            }
            if silent {
                // SUPPRESS_NOTIFICATIONS.
                payload["flags"] = (1 << 12).into();
            }
            let body = if file.is_empty() {
                Body::Json(payload)
            } else {
                let mut files = Vec::new();
                for path in &file {
                    let bytes = std::fs::read(path).map_err(|error| {
                        Invalid(format!(
                            "Cannot read --file {}: {error}. Give a readable file path.",
                            path.display()
                        ))
                    })?;
                    let name = path
                        .file_name()
                        .map_or("file".into(), |n| n.to_string_lossy().into_owned());
                    files.push(Upload { name, bytes });
                }
                payload["attachments"] = (0..files.len())
                    .map(|index| json!({"id": index, "filename": files[index].name}))
                    .collect();
                Body::Multipart { payload, files }
            };
            let sent = ctx
                .write(Method::POST, &format!("channels/{channel}/messages"), body)
                .await?;
            out.item(ctx.message(sent), message_text)
        }
        MessageCommand::Edit { channel, id, text } => {
            let Some(content) = text.read()? else {
                anyhow::bail!(Invalid(
                    "You gave no new text. Add --content TEXT or --content-file PATH.".into()
                ));
            };
            let edited = ctx
                .write(
                    Method::PATCH,
                    &format!("channels/{channel}/messages/{id}"),
                    Body::Json(json!({"content": content})),
                )
                .await?;
            out.item(ctx.message(edited), message_text)
        }
        MessageCommand::Delete { channel, id } => {
            out.confirm(&format!("Deleting message {id} in channel {channel}"))?;
            ctx.write(
                Method::DELETE,
                &format!("channels/{channel}/messages/{id}"),
                Body::None,
            )
            .await?;
            out.item(json!({"deleted": id, "channel_id": channel}), |_| {
                format!("Deleted message {id}.")
            })
        }
        MessageCommand::Pin { channel, id } | MessageCommand::Unpin { channel, id } => {
            let pin = adds;
            let method = if pin { Method::PUT } else { Method::DELETE };
            ctx.write(method, &format!("channels/{channel}/pins/{id}"), Body::None)
                .await?;
            out.item(
                json!({"pinned": pin, "id": id, "channel_id": channel}),
                |_| format!("{} message {id}.", if pin { "Pinned" } else { "Unpinned" }),
            )
        }
        MessageCommand::Pins { channel } => {
            let pins = array(ctx.get(&format!("channels/{channel}/pins"), &[]).await?);
            out.list(ctx.messages(pins), MESSAGE_COLUMNS, Value::Null)
        }
        MessageCommand::React { channel, id, emoji }
        | MessageCommand::Unreact { channel, id, emoji } => {
            let add = adds;
            let method = if add { Method::PUT } else { Method::DELETE };
            let path = format!(
                "channels/{channel}/messages/{id}/reactions/{}/@me",
                emoji_segment(&emoji)?
            );
            ctx.write(method, &path, Body::None).await?;
            out.item(json!({"reacted": add, "emoji": emoji, "id": id}), |_| {
                format!(
                    "{} {emoji} on message {id}.",
                    if add { "Added" } else { "Removed" }
                )
            })
        }
        MessageCommand::Reactions {
            channel,
            id,
            emoji,
            limit,
        } => {
            let path = format!(
                "channels/{channel}/messages/{id}/reactions/{}",
                emoji_segment(&emoji)?
            );
            let users = array(
                ctx.get(&path, &[("limit", limit.clamp(1, 100).to_string())])
                    .await?,
            );
            out.list(
                users,
                &[
                    ("ID", "id"),
                    ("USERNAME", "username"),
                    ("NAME", "global_name"),
                ],
                Value::Null,
            )
        }
        MessageCommand::Typing { channel } => {
            ctx.write(
                Method::POST,
                &format!("channels/{channel}/typing"),
                Body::None,
            )
            .await?;
            out.item(json!({"typing": channel}), |_| {
                format!("Typing in {channel}.")
            })
        }
    }
}

/// `discord api METHOD PATH`: any request to the API version root.
#[derive(clap::Args, Debug)]
pub struct ApiArgs {
    /// get, post, put, patch, or delete.
    method: String,
    /// A path under the API version root, such as /users/@me or channels/123/messages.
    path: String,
    /// A query parameter as key=value (repeat for more).
    #[arg(long = "query", short = 'q', value_name = "KEY=VALUE")]
    query: Vec<String>,
    /// The JSON body: inline, @FILE, or - for stdin.
    #[arg(long, value_name = "BODY")]
    json: Option<String>,
}

pub async fn api(args: ApiArgs, ctx: &Ctx) -> anyhow::Result<()> {
    let method = match args.method.to_ascii_lowercase().as_str() {
        "get" => Method::GET,
        "post" => Method::POST,
        "put" => Method::PUT,
        "patch" => Method::PATCH,
        "delete" => Method::DELETE,
        other => anyhow::bail!(Invalid(format!(
            "{other:?} is not a supported method. Use get, post, put, patch, or delete."
        ))),
    };
    let path = args.path.trim();
    if path.contains("://")
        || path.starts_with("//")
        || path.split(['/', '?']).any(|part| part == "..")
    {
        anyhow::bail!(Invalid(format!(
            "{path:?} is not an API path. Give a path under the API root such as /users/@me; the token is sent only to Discord's API."
        )));
    }
    let path = path.trim_start_matches('/');
    let path = path.strip_prefix("api/").unwrap_or(path);
    let path = path.strip_prefix("v9/").unwrap_or(path);
    let query = args
        .query
        .iter()
        .map(|pair| {
            pair.split_once('=')
                .map(|(k, v)| (k.to_string(), v.to_string()))
                .ok_or_else(|| {
                    Invalid(format!(
                        "--query {pair:?} has no '='. Write it as key=value."
                    ))
                })
        })
        .collect::<Result<Vec<_>, _>>()?;
    let body = match args.json.as_deref() {
        None => Body::None,
        Some(text) => {
            let text = match text {
                "-" => {
                    let mut text = String::new();
                    std::io::Read::read_to_string(&mut std::io::stdin(), &mut text)?;
                    text
                }
                file if file.starts_with('@') => {
                    std::fs::read_to_string(&file[1..]).map_err(|error| {
                        Invalid(format!(
                            "Cannot read --json {file}: {error}. Give a readable JSON file after @."
                        ))
                    })?
                }
                inline => inline.to_string(),
            };
            Body::Json(serde_json::from_str(&text).map_err(|error| {
                Invalid(format!("--json is not valid JSON ({error}). Give one JSON value, @FILE, or - for stdin."))
            })?)
        }
    };
    if method == Method::DELETE {
        ctx.out.confirm(&format!("DELETE /{path}"))?;
    }
    let data = ctx
        .client()
        .await?
        .call(method, path, &query, &body)
        .await?;
    ctx.out.item(data, pretty)
}
