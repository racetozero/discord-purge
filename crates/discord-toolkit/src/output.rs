//! How `discord` prints results and errors.
//!
//! Agent mode (`--agent` or `DISCORD_AGENT=1`) prints exactly one compact JSON
//! document per command on stdout: `{"ok":true,"command":...,"data":...}` on
//! success and `{"ok":false,"command":...,"error":{...}}` on failure, so an
//! agent reads one stream. People get text tables on a terminal and JSON when
//! stdout is a pipe.

use std::io::{IsTerminal, Write};
use std::sync::OnceLock;

use serde_json::{Map, Value, json};

use discord_toolkit_core::api::{HttpError, ReadOnlyRefused, TokenRejected};

/// Process exit codes. Scripts and agents can branch on them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum Exit {
    Ok = 0,
    /// Discord answered with an error status.
    Api = 1,
    /// No token, or Discord rejected it.
    Auth = 2,
    /// Invalid input, a read-only refusal, or a missing confirmation.
    Invalid = 3,
    /// Unknown command.
    Unknown = 4,
    /// Network, file system, or other failures.
    Internal = 5,
}

macro_rules! message_error {
    ($($(#[$doc:meta])* $name:ident;)*) => {$(
        $(#[$doc])*
        #[derive(Debug)]
        pub struct $name(pub String);
        impl std::fmt::Display for $name {
            fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str(&self.0)
            }
        }
        impl std::error::Error for $name {}
    )*};
}

message_error! {
    /// The user gave a value that the command cannot use.
    Invalid;
    /// No token was found, or the token did not verify.
    NoToken;
    /// A destructive command ran without `--yes` where nobody can be asked.
    NeedsConfirmation;
    /// The command does not exist.
    Unknown;
}

static AGENT: OnceLock<bool> = OnceLock::new();
static COMMAND: OnceLock<String> = OnceLock::new();

/// Decided from argv and DISCORD_AGENT before parsing, so every error in agent
/// mode becomes an envelope.
pub fn set_agent(agent: bool) {
    let _ = AGENT.set(agent);
}

pub fn agent_mode() -> bool {
    AGENT.get().copied().unwrap_or(false)
}

/// The subcommand path, such as `message send`, known once clap has parsed.
pub fn set_command(command: String) {
    let _ = COMMAND.set(command);
}

fn command_name() -> &'static str {
    COMMAND.get().map_or("", String::as_str)
}

/// True for `1`, `true`, `yes`, or `on` (any case).
pub fn env_flag(name: &str) -> bool {
    std::env::var(name).is_ok_and(|value| {
        matches!(
            value.trim().to_ascii_lowercase().as_str(),
            "1" | "true" | "yes" | "on"
        )
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, clap::ValueEnum)]
pub enum Format {
    /// Text on a terminal, JSON when piped.
    Auto,
    Json,
    /// One JSON document per line; a list prints one row per line.
    Ndjson,
    Text,
}

pub struct Out {
    pub agent: bool,
    pub format: Format,
    /// Keep only these fields (dot paths allowed: author.id).
    pub select: Vec<String>,
    /// The user agreed in advance to destructive actions.
    pub yes: bool,
}

impl Out {
    fn text(&self) -> bool {
        !self.agent
            && match self.format {
                Format::Text => true,
                Format::Auto => std::io::stdout().is_terminal(),
                _ => false,
            }
    }

    fn envelope(&self, data: Value, meta: Value) -> anyhow::Result<()> {
        let mut out = json!({ "ok": true, "command": command_name(), "data": data });
        if meta.as_object().is_some_and(|m| !m.is_empty()) {
            out["meta"] = meta;
        }
        print_line(&serde_json::to_string(&out)?);
        Ok(())
    }

    /// One record. `text` renders it for people.
    pub fn item(&self, data: Value, text: impl FnOnce(&Value) -> String) -> anyhow::Result<()> {
        let data = select(data, &self.select);
        if self.agent {
            return self.envelope(data, Value::Null);
        }
        if self.text() && self.select.is_empty() {
            print_line(text(&data).trim_end());
            return Ok(());
        }
        match self.format {
            Format::Ndjson => print_line(&serde_json::to_string(&data)?),
            _ => print_line(&serde_json::to_string_pretty(&data)?),
        }
        Ok(())
    }

    /// Many records. `columns` are (header, dot path) pairs for the text table.
    pub fn list(
        &self,
        rows: Vec<Value>,
        columns: &[(&str, &str)],
        meta: Value,
    ) -> anyhow::Result<()> {
        let rows: Vec<Value> = rows
            .into_iter()
            .map(|row| select(row, &self.select))
            .collect();
        if self.agent {
            let mut meta = match meta {
                Value::Object(map) => map,
                _ => Map::new(),
            };
            meta.insert("count".into(), rows.len().into());
            return self.envelope(Value::Array(rows), Value::Object(meta));
        }
        if self.text() {
            let selected: Vec<(&str, &str)>;
            let columns = if self.select.is_empty() {
                columns
            } else {
                selected = self
                    .select
                    .iter()
                    .map(|key| (key.as_str(), key.as_str()))
                    .collect();
                &selected
            };
            print_table(&rows, columns);
            if let Some(hint) = meta.get("hint").and_then(Value::as_str) {
                eprintln!("{hint}");
            }
            return Ok(());
        }
        match self.format {
            Format::Ndjson => {
                for row in &rows {
                    print_line(&serde_json::to_string(row)?);
                }
            }
            _ => print_line(&serde_json::to_string_pretty(&rows)?),
        }
        Ok(())
    }

    /// Allow a destructive action: `--yes`, or a y/N question on a terminal.
    pub fn confirm(&self, what: &str) -> anyhow::Result<()> {
        if self.yes {
            return Ok(());
        }
        if self.agent || !std::io::stdin().is_terminal() || !std::io::stderr().is_terminal() {
            anyhow::bail!(NeedsConfirmation(format!(
                "{what} cannot be undone, and nobody can confirm it here. Run the command again with --yes only if the user asked for this change."
            )));
        }
        eprint!("{what}. This cannot be undone. Continue? [y/N] ");
        let _ = std::io::stderr().flush();
        let mut answer = String::new();
        std::io::stdin().read_line(&mut answer)?;
        if matches!(answer.trim().to_ascii_lowercase().as_str(), "y" | "yes") {
            Ok(())
        } else {
            anyhow::bail!(Invalid(
                "You cancelled the change. Nothing was sent. Run the command again and answer y to continue.".into()
            ))
        }
    }
}

/// Print a line to stdout. A closed pipe (`discord ... | head`) ends quietly.
pub fn print_line(text: &str) {
    let mut stdout = std::io::stdout().lock();
    if writeln!(stdout, "{text}")
        .and_then(|()| stdout.flush())
        .is_err()
    {
        std::process::exit(0);
    }
}

/// The value at a dot path such as `author.username`, or `0` for an array index.
pub fn path<'a>(value: &'a Value, path: &str) -> Option<&'a Value> {
    path.split('.').try_fold(value, |value, key| match value {
        Value::Array(items) => key.parse::<usize>().ok().and_then(|at| items.get(at)),
        other => other.get(key),
    })
}

/// Keep only the fields at `paths`, nested as in the input.
fn select(value: Value, paths: &[String]) -> Value {
    if paths.is_empty() || !value.is_object() {
        return value;
    }
    let mut out = Value::Object(Map::new());
    for key in paths {
        let Some(found) = path(&value, key) else {
            continue;
        };
        let mut slot = &mut out;
        let mut parts = key.split('.').peekable();
        while let Some(part) = parts.next() {
            if parts.peek().is_none() {
                slot[part] = found.clone();
            } else {
                if !slot[part].is_object() {
                    slot[part] = Value::Object(Map::new());
                }
                slot = &mut slot[part];
            }
        }
    }
    out
}

fn cell(row: &Value, key: &str) -> String {
    let text = match path(row, key) {
        None | Some(Value::Null) => String::new(),
        Some(Value::String(text)) => text.clone(),
        Some(Value::Array(items)) => items
            .iter()
            .map(|item| match item {
                Value::String(text) => text.clone(),
                other => other.to_string(),
            })
            .collect::<Vec<_>>()
            .join(", "),
        Some(other) => other.to_string(),
    };
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn print_table(rows: &[Value], columns: &[(&str, &str)]) {
    if rows.is_empty() {
        eprintln!("No results.");
        return;
    }
    let cells: Vec<Vec<String>> = rows
        .iter()
        .map(|row| columns.iter().map(|(_, key)| cell(row, key)).collect())
        .collect();
    let mut widths: Vec<usize> = columns
        .iter()
        .map(|(header, _)| header.chars().count())
        .collect();
    for row in &cells {
        for (width, text) in widths.iter_mut().zip(row) {
            *width = (*width).max(text.chars().count());
        }
    }
    // The last column takes what is left of the terminal width.
    let terminal = crossterm::terminal::size().map_or(120, |(w, _)| w as usize);
    let used: usize = widths.iter().rev().skip(1).map(|w| w + 2).sum();
    if let Some(last) = widths.last_mut() {
        *last = (*last).min(terminal.saturating_sub(used).max(10));
    }
    let line = |texts: Vec<&str>| {
        let mut line = String::new();
        for (index, (text, width)) in texts.iter().zip(&widths).enumerate() {
            let shown: String = if text.chars().count() > *width {
                text.chars()
                    .take(width.saturating_sub(1))
                    .chain(['…'])
                    .collect()
            } else {
                text.to_string()
            };
            if index + 1 == widths.len() {
                line.push_str(&shown);
            } else {
                line.push_str(&format!("{shown:<width$}  "));
            }
        }
        print_line(line.trim_end());
    };
    line(columns.iter().map(|(header, _)| *header).collect());
    for row in &cells {
        line(row.iter().map(String::as_str).collect());
    }
}

/// Print an error and return its exit code: an envelope on stdout in agent
/// mode, one line on stderr otherwise.
pub fn report(error: &anyhow::Error) -> Exit {
    let find = |error: &anyhow::Error| {
        let mut details = Map::new();
        for cause in error.chain() {
            if cause.is::<ReadOnlyRefused>() {
                return ("read_only", Exit::Invalid, details);
            }
            if cause.is::<TokenRejected>() || cause.is::<NoToken>() {
                return ("auth", Exit::Auth, details);
            }
            if cause.is::<NeedsConfirmation>() {
                return ("confirmation_required", Exit::Invalid, details);
            }
            if cause.is::<Invalid>() {
                return ("invalid", Exit::Invalid, details);
            }
            if cause.is::<Unknown>() {
                return ("unknown", Exit::Unknown, details);
            }
            if let Some(http) = cause.downcast_ref::<HttpError>() {
                details.insert("status".into(), http.status.into());
                if let Some(code) = http.code {
                    details.insert("discord_code".into(), code.into());
                }
                if !http.errors.is_null() {
                    details.insert("errors".into(), http.errors.clone());
                }
                if let Some(wait) = http.retry_after {
                    details.insert("retry_after".into(), wait.into());
                }
                return ("api", Exit::Api, details);
            }
        }
        ("internal", Exit::Internal, details)
    };
    let (code, exit, mut details) = find(error);
    if agent_mode() {
        details.insert("code".into(), code.into());
        details.insert("message".into(), format!("{error:#}").into());
        let envelope = json!({ "ok": false, "command": command_name(), "error": details });
        print_line(&envelope.to_string());
    } else {
        let _ = writeln!(std::io::stderr(), "error: {error:#}");
    }
    exit
}
