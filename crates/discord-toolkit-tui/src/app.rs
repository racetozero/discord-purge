//! Workspace state, background tasks, and key handling for the terminal UI.
//!
//! One screen holds three things the user decides: where (servers, channels,
//! DMs), which messages (all, older or newer than a boundary, or marked ones),
//! and how (filters and speed). A preview counts the exact IDs; only a
//! confirmed preview is deleted.
use std::collections::BTreeSet;
use std::path::PathBuf;

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use discord_toolkit_core::api::{
    BrowseMessage, Channel, DiscordClient, TokenRejected, is_deletable_type,
};
use discord_toolkit_core::engine::{Controls, EngineConfig};
use discord_toolkit_core::filter::{Filter, TYPE_NAMES, type_mask};
use discord_toolkit_core::search::Target;
use discord_toolkit_core::selection::{
    self, Catalog, MessageRange, MessageRef, Selection, parse_id,
};
use discord_toolkit_core::{ConfirmedRun, Options, PreparedRun, RunHandle, Source, prepare};
use tokio::task::{JoinHandle, JoinSet};

use crate::input::{TextInput, clean_path};
use crate::keys::{self, Action, Binding, Ctx};

const JOB_BUSY: &str = "A preview or start check is running. Wait, or press Esc to cancel it.";
/// Ticks that a notice stays on the status line: about six seconds.
const NOTICE_TICKS: usize = 50;
/// Rate samples kept for the run sparkline: one each second.
const RATE_SAMPLES: usize = 240;

pub(crate) struct Server {
    pub id: String,
    pub name: String,
    /// The whole server, including threads that are not listed.
    pub all: bool,
    pub picked: BTreeSet<String>,
    pub expanded: bool,
    pub channels: Option<Vec<Channel>>,
    pub loading: bool,
}

pub(crate) struct Dm {
    pub channel: Channel,
    pub checked: bool,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Row {
    ServersHeader,
    Server(usize),
    Channel(usize, usize),
    DmsHeader,
    Dm(usize),
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Focus {
    Where,
    Messages,
}

/// The workspace, or a run and its controls. Only a finished run has a report.
pub(crate) enum Screen {
    Workspace,
    Running(RunHandle),
    Done { controls: Controls, report: String },
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Range {
    All,
    Older(MessageRef),
    Newer(MessageRef),
    Only(BTreeSet<MessageRef>),
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum HistoryLoad {
    Idle,
    Loading,
    /// The first page failed. A failed older page keeps the shown messages, so
    /// it stays `Idle` and the next key press retries it.
    Failed(String),
}

pub(crate) struct History {
    pub channel: Channel,
    pub messages: Vec<BrowseMessage>,
    pub more: bool,
    pub load: HistoryLoad,
    pub cursor: usize,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum SourceField {
    Kind,
    Token,
    Package,
}

pub(crate) struct SourceForm {
    pub package_mode: bool,
    pub token: TextInput,
    pub package: TextInput,
    pub field: SourceField,
    /// Asked for a token to delete an offline preview; keep the lists.
    pub for_delete: bool,
    pub error: Option<String>,
}

impl SourceForm {
    /// The fields that this form shows, in order. The delete form shows only
    /// the token, so focus can never reach a hidden field.
    fn fields(&self) -> &'static [SourceField] {
        if self.for_delete {
            &[SourceField::Token]
        } else {
            &[SourceField::Kind, SourceField::Token, SourceField::Package]
        }
    }

    fn text_field(&mut self) -> Option<&mut TextInput> {
        match self.field {
            SourceField::Kind => None,
            SourceField::Token => Some(&mut self.token),
            SourceField::Package => Some(&mut self.package),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum FilterField {
    Content,
    Types,
    After,
    Before,
    Pinned,
    Workers,
    Delay,
    Jitter,
}

const FILTER_FIELDS: [FilterField; 8] = [
    FilterField::Content,
    FilterField::Types,
    FilterField::After,
    FilterField::Before,
    FilterField::Pinned,
    FilterField::Workers,
    FilterField::Delay,
    FilterField::Jitter,
];

/// The field before or after `field` in `order`. The ends do not wrap.
fn step_field<T: Copy + PartialEq>(order: &[T], field: T, code: KeyCode) -> T {
    let index = order.iter().position(|f| *f == field).unwrap_or(0);
    order[match code {
        KeyCode::Up | KeyCode::BackTab => index.saturating_sub(1),
        _ => (index + 1).min(order.len() - 1),
    }]
}

pub(crate) struct FilterForm {
    pub field: FilterField,
    pub content: TextInput,
    pub types: [bool; 7],
    pub type_cursor: usize,
    pub after: TextInput,
    pub before: TextInput,
    pub pinned: bool,
    pub workers: TextInput,
    pub delay: TextInput,
    pub jitter: TextInput,
}

impl FilterForm {
    /// The filter and speed that the form holds, or why they are not valid.
    /// The form calls this as the user types, so an error shows at once.
    pub fn parse(&self) -> anyhow::Result<(Filter, EngineConfig)> {
        let types: Vec<&str> = TYPE_NAMES
            .iter()
            .zip(self.types)
            .filter(|(_, on)| *on)
            .map(|(t, _)| *t)
            .collect();
        let filter = Filter::default().with_inputs(
            Some(&self.content.text),
            Some(&types.join(",")),
            Some(self.after.text.trim()),
            Some(self.before.text.trim()),
        )?;
        let number = |name: &str, value: &str, accepted: &str| {
            value
                .trim()
                .parse::<f64>()
                .map_err(|_| anyhow::anyhow!("You entered {value:?} for {name}. Use {accepted}."))
        };
        let workers = self.workers.text.trim().parse::<usize>().map_err(|_| {
            anyhow::anyhow!(
                "You entered {:?} for workers. Use a whole number from 1 to 16.",
                self.workers.text
            )
        })?;
        let settings = EngineConfig::new(
            workers,
            number(
                "delay",
                &self.delay.text,
                "seconds from 0 to 3600, such as 1.1",
            )?,
            number(
                "jitter",
                &self.jitter.text,
                "a fraction from 0 to 1, such as 0.4",
            )?,
        )?;
        Ok((filter, settings))
    }

    fn text_field(&mut self) -> Option<&mut TextInput> {
        match self.field {
            FilterField::Content => Some(&mut self.content),
            FilterField::After => Some(&mut self.after),
            FilterField::Before => Some(&mut self.before),
            FilterField::Workers => Some(&mut self.workers),
            FilterField::Delay => Some(&mut self.delay),
            FilterField::Jitter => Some(&mut self.jitter),
            FilterField::Types | FilterField::Pinned => None,
        }
    }
}

pub(crate) enum Modal {
    Source(SourceForm),
    Filters(FilterForm),
    Preview {
        cursor: usize,
    },
    Confirm,
    Link {
        input: TextInput,
        error: Option<String>,
    },
    LinkRange(MessageRef),
    Help,
    /// Run any action by name.
    Palette {
        input: TextInput,
        cursor: usize,
    },
}

#[derive(Debug, PartialEq)]
pub(crate) struct Link {
    pub guild_id: Option<String>,
    pub channel_id: String,
    pub message_id: Option<String>,
}

pub(crate) fn parse_link(input: &str) -> anyhow::Result<Link> {
    let input = input.trim();
    let bad = || {
        anyhow::anyhow!(
            "You entered {input:?}, which is not a Discord link or channel ID. Paste a link from Discord's Copy Link, such as https://discord.com/channels/@me/123, or a DM channel ID."
        )
    };
    if parse_id(input).is_some() {
        return Ok(Link {
            guild_id: None,
            channel_id: input.into(),
            message_id: None,
        });
    }
    let rest = input.split_once("://").map_or(input, |(_, rest)| rest);
    let (host, path) = rest.split_once('/').ok_or_else(bad)?;
    let host = host.strip_prefix("www.").unwrap_or(host);
    if ![
        "discord.com",
        "ptb.discord.com",
        "canary.discord.com",
        "discordapp.com",
    ]
    .contains(&host)
    {
        return Err(bad());
    }
    let path = path.split(['?', '#']).next().unwrap_or_default();
    let parts: Vec<&str> = path.split('/').filter(|p| !p.is_empty()).collect();
    let ["channels", guild, channel, message @ ..] = parts.as_slice() else {
        return Err(bad());
    };
    let message = match message {
        [] => None,
        [id] => Some(id.to_string()),
        _ => return Err(bad()),
    };
    let guild = (*guild != "@me").then(|| guild.to_string());
    for id in guild
        .iter()
        .chain([channel.to_string()].iter())
        .chain(message.iter())
    {
        parse_id(id).ok_or_else(bad)?;
    }
    Ok(Link {
        guild_id: guild,
        channel_id: channel.to_string(),
        message_id: message,
    })
}

pub(crate) fn move_cursor(cursor: &mut usize, last: usize, code: KeyCode) -> bool {
    *cursor = match code {
        KeyCode::Up => cursor.saturating_sub(1),
        KeyCode::Down => (*cursor + 1).min(last),
        KeyCode::PageUp => cursor.saturating_sub(10),
        KeyCode::PageDown => (*cursor + 10).min(last),
        KeyCode::Home => 0,
        KeyCode::End => last,
        _ => return false,
    };
    true
}

/// The arrow key for a Vim-style key, so j and k move like Down and Up.
fn motion(code: KeyCode) -> KeyCode {
    match code {
        KeyCode::Char('j') => KeyCode::Down,
        KeyCode::Char('k') => KeyCode::Up,
        code => code,
    }
}

pub(crate) fn message_ref(message: &BrowseMessage) -> MessageRef {
    MessageRef {
        channel_id: message.channel_id.clone(),
        message_id: message.id.clone(),
    }
}

/// A finished background task. Each result names what it belongs to, so a
/// result for an old source or an old selection is dropped.
pub(crate) enum Loaded {
    Catalog {
        generation: u64,
        result: anyhow::Result<(Catalog, DiscordClient)>,
    },
    Channels {
        generation: u64,
        guild_id: String,
        result: anyhow::Result<Vec<Channel>>,
    },
    Messages {
        generation: u64,
        channel_id: String,
        older: bool,
        result: anyhow::Result<Vec<BrowseMessage>>,
    },
    Preview {
        revision: u64,
        result: anyhow::Result<PreparedRun>,
    },
    Confirmed {
        revision: u64,
        result: anyhow::Result<(ConfirmedRun, DiscordClient)>,
    },
}

pub(crate) struct App {
    pub config: Options,
    pub token: Option<String>,
    /// The token that Discord last rejected, so a reload does not read the same
    /// saved token again.
    rejected_token: Option<String>,
    pub package: Option<PathBuf>,
    generation: u64,
    pub listed: bool,
    pub account: String,
    pub account_id: String,
    pub servers: Vec<Server>,
    pub dms: Vec<Dm>,
    pub query: TextInput,
    pub typing_query: bool,
    pub cursor: usize,
    pub focus: Focus,
    pub history: Option<History>,
    pub range: Range,
    pub revision: u64,
    pub preview: Option<(PreparedRun, u64)>,
    pub modal: Option<Modal>,
    pub screen: Screen,
    /// A short success or info line. It goes away after a few seconds.
    pub notice: Option<String>,
    /// The notice as the last tick saw it, and that tick, so it can expire.
    notice_seen: (Option<String>, usize),
    /// A problem. It stays until the next action or Esc.
    pub error: Option<String>,
    pub activity: String,
    /// Messages deleted in each second of the run, for the rate chart.
    pub rates: Vec<u64>,
    /// The deleted count at the last rate sample.
    last_deleted: i64,
    loads: JoinSet<Loaded>,
    job: Option<JoinHandle<Loaded>>,
    pub should_quit: bool,
    pub frame: usize,
}

impl App {
    pub fn new(config: Options) -> Self {
        // `--token` wins over the token saved by the CLI, TUI, or web panel.
        let token = config
            .token
            .clone()
            .filter(|token| !token.trim().is_empty())
            .or_else(|| config.token_store.load());
        let package = config.package.clone();
        Self {
            config,
            token,
            rejected_token: None,
            package,
            generation: 0,
            listed: false,
            account: String::new(),
            account_id: String::new(),
            servers: Vec::new(),
            dms: Vec::new(),
            query: TextInput::default(),
            typing_query: false,
            cursor: 0,
            focus: Focus::Where,
            history: None,
            range: Range::All,
            revision: 0,
            preview: None,
            modal: None,
            screen: Screen::Workspace,
            notice: None,
            notice_seen: (None, 0),
            error: None,
            activity: String::new(),
            rates: Vec::new(),
            last_deleted: 0,
            loads: JoinSet::new(),
            job: None,
            should_quit: false,
            frame: 0,
        }
    }

    pub fn start(&mut self) {
        if self.package.is_some() || self.token.is_some() {
            self.load_catalog();
        } else {
            self.open_source(false);
        }
    }

    pub fn busy(&self) -> bool {
        !self.loads.is_empty() || self.job.is_some()
    }

    /// Whether a preview or a start check runs now.
    pub fn job_running(&self) -> bool {
        self.job.is_some()
    }

    pub fn preview_ready(&self) -> Option<&PreparedRun> {
        self.preview
            .as_ref()
            .filter(|(_, revision)| *revision == self.revision)
            .map(|(run, _)| run)
    }

    pub fn cancel_tasks(&mut self) {
        self.loads.abort_all();
        if let Some(job) = self.job.take() {
            job.abort();
        }
    }

    fn changed(&mut self) {
        self.revision += 1;
    }

    fn new_client(&self) -> anyhow::Result<DiscordClient> {
        Ok(DiscordClient::new(self.token.clone().unwrap_or_default())?
            .include_pinned(self.config.include_pinned))
    }

    fn open_source(&mut self, for_delete: bool) {
        self.modal = Some(Modal::Source(SourceForm {
            package_mode: self.package.is_some() && !for_delete,
            token: TextInput::default(),
            package: TextInput::new(
                self.package
                    .as_ref()
                    .map(|p| p.display().to_string())
                    .unwrap_or_default(),
            ),
            field: if for_delete || self.package.is_none() {
                SourceField::Token
            } else {
                SourceField::Package
            },
            for_delete,
            error: None,
        }));
    }

    fn open_filters(&mut self) {
        let inputs = self.config.filter.inputs();
        let settings = &self.config.settings;
        self.modal = Some(Modal::Filters(FilterForm {
            field: FilterField::Content,
            content: TextInput::new(inputs.content),
            types: TYPE_NAMES.map(|name| self.config.filter.types.contains(type_mask(name))),
            type_cursor: 0,
            after: TextInput::new(inputs.after_date),
            before: TextInput::new(inputs.before_date),
            pinned: self.config.include_pinned,
            workers: TextInput::new(settings.workers.to_string()),
            delay: TextInput::new(settings.delay.as_secs_f64().to_string()),
            jitter: TextInput::new(settings.jitter.to_string()),
        }));
    }

    pub fn load_catalog(&mut self) {
        self.cancel_tasks();
        self.generation += 1;
        self.listed = false;
        self.servers.clear();
        self.dms.clear();
        self.history = None;
        self.range = Range::All;
        self.preview = None;
        self.cursor = 0;
        self.focus = Focus::Where;
        self.changed();
        // Pick up a token that another front end saved while this one ran.
        if self.token.is_none() {
            self.token = self
                .config
                .token_store
                .load()
                .filter(|saved| Some(saved) != self.rejected_token.as_ref());
        }
        let Some(client) = self.client_or_error() else {
            return;
        };
        let generation = self.generation;
        self.activity = "Loading servers and DMs".into();
        self.loads.spawn({
            let package = self.package.clone();
            async move {
                let result = selection::catalog(&client, package.as_deref())
                    .await
                    .map(|catalog| (catalog, client));
                Loaded::Catalog { generation, result }
            }
        });
    }

    fn client_or_error(&mut self) -> Option<DiscordClient> {
        match self.new_client() {
            Ok(client) => Some(client),
            Err(error) => {
                self.error = Some(error.to_string());
                None
            }
        }
    }

    fn load_channels(&mut self, index: usize) {
        let Some(client) = self.client_or_error() else {
            return;
        };
        let server = &mut self.servers[index];
        if server.loading || server.channels.is_some() {
            return;
        }
        server.loading = true;
        let generation = self.generation;
        self.activity = format!("Loading channels of {}", server.name);
        self.loads.spawn({
            let guild_id = server.id.clone();
            let package = self.package.clone();
            async move {
                let result = selection::channels(
                    &client,
                    package.as_deref(),
                    std::slice::from_ref(&guild_id),
                )
                .await;
                Loaded::Channels {
                    generation,
                    guild_id,
                    result,
                }
            }
        });
    }

    fn load_messages(&mut self, older: bool) {
        let Some(client) = self.client_or_error() else {
            return;
        };
        let Some(history) = &mut self.history else {
            return;
        };
        if history.load == HistoryLoad::Loading || (older && !history.more) {
            return;
        }
        history.load = HistoryLoad::Loading;
        let channel_id = history.channel.id.clone();
        let before = older
            .then(|| history.messages.last().map(|message| message.id.clone()))
            .flatten();
        let package = self.package.clone();
        let generation = self.generation;
        self.activity = format!("Loading messages of {}", history.channel.label());
        self.loads.spawn(async move {
            let result =
                selection::messages(&client, package.as_deref(), &channel_id, before.as_deref())
                    .await;
            Loaded::Messages {
                generation,
                channel_id,
                older,
                result,
            }
        });
    }

    fn open_history(&mut self, channel: Channel) {
        self.focus = Focus::Messages;
        if self.history.as_ref().is_some_and(|history| {
            history.channel.id == channel.id && !matches!(history.load, HistoryLoad::Failed(_))
        }) {
            return;
        }
        self.history = Some(History {
            channel,
            messages: Vec::new(),
            more: false,
            load: HistoryLoad::Idle,
            cursor: 0,
        });
        self.load_messages(false);
    }

    pub fn selection(&self) -> Selection {
        let mut targets = Vec::new();
        for server in &self.servers {
            if server.all {
                targets.push(Target::Guild {
                    guild_id: server.id.clone(),
                    channel: None,
                });
            } else {
                targets.extend(server.picked.iter().map(|c| Target::Guild {
                    guild_id: server.id.clone(),
                    channel: Some(c.clone()),
                }));
            }
        }
        targets.extend(
            self.dms
                .iter()
                .filter(|dm| dm.checked)
                .map(|dm| Target::Dm {
                    channel_id: dm.channel.id.clone(),
                }),
        );
        let range = match &self.range {
            Range::All => MessageRange::All,
            Range::Older(anchor) => MessageRange::Older {
                anchor: anchor.clone(),
            },
            Range::Newer(anchor) => MessageRange::Newer {
                anchor: anchor.clone(),
            },
            Range::Only(set) => MessageRange::Only {
                messages: set.iter().cloned().collect(),
            },
        };
        Selection {
            targets,
            range,
            include_pinned: self.config.include_pinned,
        }
    }

    pub fn rows(&self) -> Vec<Row> {
        let query = self.query.text.to_lowercase();
        let hit = |s: &str| query.is_empty() || s.to_lowercase().contains(&query);
        let mut rows = vec![Row::ServersHeader];
        for (index, server) in self.servers.iter().enumerate() {
            let channels = server.channels.as_deref().unwrap_or_default();
            let name_hit = hit(&server.name);
            let shown: Vec<usize> = (0..channels.len())
                .filter(|&channel_index| name_hit || hit(&channels[channel_index].label()))
                .collect();
            if !name_hit && shown.is_empty() {
                continue;
            }
            rows.push(Row::Server(index));
            if server.expanded {
                rows.extend(
                    shown
                        .into_iter()
                        .map(|channel_index| Row::Channel(index, channel_index)),
                );
            }
        }
        rows.push(Row::DmsHeader);
        rows.extend(
            (0..self.dms.len())
                .filter(|&index| hit(&self.dms[index].channel.label()))
                .map(Row::Dm),
        );
        rows
    }

    pub fn own(&self, message: &BrowseMessage) -> bool {
        message.author.id == self.account_id
            && is_deletable_type(message.kind, message.pinned, self.config.include_pinned)
    }

    /// Whether the scope covers the open channel. One draw calls this once,
    /// because a large selection is slow to rebuild for each message.
    pub fn history_in_scope(&self) -> bool {
        self.history
            .as_ref()
            .is_some_and(|history| self.selection().contains_channel(&history.channel))
    }

    pub fn in_range(&self, message: &BrowseMessage, history_in_scope: bool) -> bool {
        if !history_in_scope || !self.own(message) {
            return false;
        }
        let id = parse_id(&message.id).unwrap_or_default();
        match &self.range {
            Range::All => true,
            Range::Older(a) => id < parse_id(&a.message_id).unwrap_or_default(),
            Range::Newer(a) => id > parse_id(&a.message_id).unwrap_or_default(),
            Range::Only(set) => set.contains(&message_ref(message)),
        }
    }

    fn ensure_in_scope(&mut self, channel: &Channel) {
        if self.selection().contains_channel(channel) {
            return;
        }
        match &channel.guild_id {
            Some(guild_id) => {
                let index = match self
                    .servers
                    .iter()
                    .position(|server| &server.id == guild_id)
                {
                    Some(i) => i,
                    None => {
                        self.servers.push(Server {
                            id: guild_id.clone(),
                            name: format!("Server {guild_id}"),
                            all: false,
                            picked: BTreeSet::new(),
                            expanded: false,
                            channels: None,
                            loading: false,
                        });
                        self.servers.len() - 1
                    }
                };
                self.servers[index].picked.insert(channel.id.clone());
            }
            None => match self.dms.iter_mut().find(|d| d.channel.id == channel.id) {
                Some(dm) => dm.checked = true,
                None => self.dms.push(Dm {
                    channel: channel.clone(),
                    checked: true,
                }),
            },
        }
        self.notice = Some(format!("Added {} to the scope.", channel.label()));
    }

    fn set_range(&mut self, range: Range, channel: &Channel) {
        self.ensure_in_scope(channel);
        self.range = range;
        self.changed();
    }

    fn start_preview(&mut self) {
        if self.job.is_some() {
            self.notice = Some(JOB_BUSY.into());
            return;
        }
        let selection = self.selection();
        if let Err(error) = selection.validate() {
            self.error = Some(error.to_string());
            return;
        }
        let Some(client) = self.client_or_error() else {
            return;
        };
        let revision = self.revision;
        self.activity = "Counting the exact messages. Nothing is deleted".into();
        self.job = Some(tokio::spawn({
            let source = Source::Selected {
                selection,
                package: self.package.clone(),
            };
            let filter = self.config.filter.clone();
            async move {
                let result = prepare(&client, &source, &filter).await;
                Loaded::Preview { revision, result }
            }
        }));
    }

    fn ask_delete(&mut self) {
        match self.preview_ready() {
            None => self.start_preview(),
            Some(run) if run.total() == 0 => {
                self.notice = Some("The preview found no messages. Change the scope, range, or filters and preview again.".into());
                self.modal = None;
            }
            Some(_) if self.token.is_none() => self.open_source(true),
            Some(_) => self.modal = Some(Modal::Confirm),
        }
    }

    fn start_run(&mut self) {
        if self.job.is_some() {
            self.notice = Some(JOB_BUSY.into());
            return;
        }
        let Some(preview) = self.preview_ready().cloned() else {
            self.error = Some(
                "The preview is out of date. Press p to preview again before you delete.".into(),
            );
            return;
        };
        let Some(client) = self.client_or_error() else {
            return;
        };
        let revision = self.revision;
        self.activity = "Checking the account and saved progress".into();
        self.job = Some(tokio::spawn(async move {
            let result = preview.confirm(&client).await.map(|run| (run, client));
            Loaded::Confirmed { revision, result }
        }));
    }

    /// After a 401, stop using the token, so that the next delete asks for one.
    fn forget_if_rejected(&mut self, error: &anyhow::Error) {
        if error.is::<TokenRejected>() {
            self.rejected_token = self.token.take();
        }
    }

    fn begin_run(&mut self, run: ConfirmedRun, client: DiscordClient) -> anyhow::Result<()> {
        let (already_done, account) = (run.already_done, run.account_label.clone());
        let handle = run.start(self.config.settings.clone(), client, None)?;
        if already_done > 0 {
            self.notice = Some(format!(
                "Skipped {} message(s) that an earlier run already deleted.",
                already_done
            ));
        }
        self.account = account;
        self.rates.clear();
        self.last_deleted = 0;
        // The run screen draws no modal, so a form must not wait behind it.
        self.modal = None;
        self.screen = Screen::Running(handle);
        Ok(())
    }

    fn apply(&mut self, loaded: Loaded) {
        match loaded {
            Loaded::Catalog { generation, .. }
            | Loaded::Channels { generation, .. }
            | Loaded::Messages { generation, .. }
                if generation != self.generation => {}
            Loaded::Catalog { result, .. } => match result {
                Ok((catalog, _)) => {
                    self.listed = true;
                    self.account = if self.package.is_some() {
                        "offline package".into()
                    } else {
                        catalog.account.label()
                    };
                    self.account_id = catalog.account.id.clone();
                    let guild = self.config.guild.take();
                    let channel = self.config.channel.take();
                    self.servers = catalog
                        .guilds
                        .into_iter()
                        .map(|g| {
                            let preset = guild.as_ref() == Some(&g.id);
                            Server {
                                all: preset && channel.is_none(),
                                picked: channel.iter().filter(|_| preset).cloned().collect(),
                                id: g.id,
                                name: g.name,
                                expanded: false,
                                channels: None,
                                loading: false,
                            }
                        })
                        .collect();
                    self.dms = catalog
                        .dms
                        .into_iter()
                        .map(|c| Dm {
                            checked: guild.is_none() && channel.as_ref() == Some(&c.id),
                            channel: c,
                        })
                        .collect();
                    if let (None, Some(id)) = (&guild, &channel)
                        && !self.dms.iter().any(|dm| &dm.channel.id == id)
                    {
                        self.dms.push(Dm {
                            channel: Channel {
                                id: id.clone(),
                                name: Some(format!("DM {id}")),
                                kind: 1,
                                guild_id: None,
                                recipients: Vec::new(),
                            },
                            checked: true,
                        });
                    }
                    self.notice = Some(format!(
                        "Loaded {} server(s) and {} DM(s). Space selects; Enter opens.",
                        self.servers.len(),
                        self.dms.len()
                    ));
                    // Without a package, the lists came from Discord, so it
                    // accepted the token.
                    if self.package.is_none() {
                        self.remember_token();
                    }
                }
                Err(error) => {
                    self.forget_if_rejected(&error);
                    self.error = Some(format!(
                        "{error} Press s to change the token or package, or r to retry."
                    ))
                }
            },
            Loaded::Channels {
                guild_id, result, ..
            } => {
                let Some(server) = self.servers.iter_mut().find(|s| s.id == guild_id) else {
                    return;
                };
                server.loading = false;
                match result {
                    Ok(channels) => server.channels = Some(channels),
                    Err(error) => {
                        server.expanded = false;
                        self.error = Some(error.to_string());
                    }
                }
            }
            Loaded::Messages {
                channel_id,
                older,
                result,
                ..
            } => {
                let Some(history) = self.history.as_mut().filter(|h| h.channel.id == channel_id)
                else {
                    return;
                };
                history.load = HistoryLoad::Idle;
                match result {
                    Ok(messages) => {
                        history.more = messages.len() == discord_toolkit_core::api::HISTORY_PAGE;
                        if older {
                            history.messages.extend(messages);
                        } else {
                            history.messages = messages;
                            history.cursor = 0;
                        }
                    }
                    Err(error) if older => self.error = Some(error.to_string()),
                    Err(error) => history.load = HistoryLoad::Failed(error.to_string()),
                }
            }
            Loaded::Preview { revision, result } => match result {
                Ok(_) if revision != self.revision => {
                    self.notice = Some(
                        "The selection changed during the preview. Press p to preview again."
                            .into(),
                    )
                }
                Ok(run) => {
                    if self.package.is_none() {
                        self.account = run.account_label.clone();
                    }
                    self.preview = Some((run, revision));
                    // Do not replace a form that the user opened while this ran.
                    // The plan shows the new count.
                    if self.modal.is_none() {
                        self.modal = Some(Modal::Preview { cursor: 0 });
                    }
                }
                Err(error) => {
                    self.forget_if_rejected(&error);
                    self.error = Some(error.to_string());
                }
            },
            Loaded::Confirmed { revision, result } => {
                let accepted = result.is_ok();
                match result {
                    Ok(_) if revision != self.revision => {
                        self.notice = Some(
                            "The selection changed during the start check. Nothing was deleted. Press p to preview again."
                                .into(),
                        );
                    }
                    result => {
                        if let Err(error) =
                            result.and_then(|(run, client)| self.begin_run(run, client))
                        {
                            self.forget_if_rejected(&error);
                            self.error = Some(format!(
                                "The run did not start: {error} Correct the problem and press d again."
                            ));
                        }
                    }
                }
                if accepted {
                    self.remember_token();
                }
            }
        }
    }

    /// Save the token that Discord accepted, so the CLI and web panel use it.
    /// A failed save does not stop the work; it only shows the reason.
    fn remember_token(&mut self) {
        let Some(token) = self.token.as_deref() else {
            return;
        };
        let note = match self.config.token_store.remember(token) {
            Ok(true) => "Token saved for the CLI and web panel.".to_string(),
            Ok(false) => return,
            Err(error) => error.to_string(),
        };
        self.notice = Some(match self.notice.take() {
            Some(notice) => format!("{notice} {note}"),
            None => note,
        });
    }

    pub async fn tick(&mut self) {
        self.frame = self.frame.wrapping_add(1);
        // A notice on the run or its summary stays, so the summary keeps it.
        if self.notice != self.notice_seen.0 {
            self.notice_seen = (self.notice.clone(), self.frame);
        } else if self.notice.is_some()
            && matches!(self.screen, Screen::Workspace)
            && self.frame.wrapping_sub(self.notice_seen.1) > NOTICE_TICKS
        {
            self.notice = None;
        }
        if let Screen::Running(run) = &self.screen
            && self.frame.is_multiple_of(8)
        {
            let deleted = run.controls.stats().snapshot().deleted;
            self.rates
                .push(deleted.saturating_sub(self.last_deleted).max(0) as u64);
            self.last_deleted = deleted;
            let extra = self.rates.len().saturating_sub(RATE_SAMPLES);
            self.rates.drain(..extra);
        }
        while let Some(result) = self.loads.try_join_next() {
            match result {
                Ok(loaded) => self.apply(loaded),
                Err(error) if error.is_cancelled() => {}
                Err(error) => {
                    self.error = Some(format!("A list load stopped: {error}. Press r to reload."))
                }
            }
        }
        if let Some(job) = self.job.take_if(|job| job.is_finished()) {
            match job.await {
                Ok(loaded) => self.apply(loaded),
                Err(error) if error.is_cancelled() => {}
                Err(error) => {
                    self.error = Some(format!("The task stopped: {error}. Press p to retry."))
                }
            }
        }
        if matches!(&self.screen, Screen::Running(run) if run.task.is_finished())
            && let Screen::Running(run) = std::mem::replace(&mut self.screen, Screen::Workspace)
        {
            let report = match run.task.await {
                Ok(Ok(path)) => path.display().to_string(),
                Ok(Err(error)) => format!("Report failed: {error}. Check directory permissions."),
                Err(error) => format!("The run stopped: {error}. Run the app again to retry."),
            };
            self.screen = Screen::Done {
                controls: run.controls,
                report,
            };
        }
    }

    pub fn paste(&mut self, text: &str) {
        let mut text: String = text.chars().filter(|c| !c.is_control()).collect();
        let field = match &mut self.modal {
            Some(Modal::Source(form)) => {
                if form.field == SourceField::Package {
                    text = clean_path(&text);
                    form.package_mode = true;
                }
                form.text_field()
            }
            Some(Modal::Link { input, .. }) | Some(Modal::Palette { input, .. }) => Some(input),
            Some(Modal::Filters(form)) => form.text_field(),
            None if self.typing_query => Some(&mut self.query),
            _ => None,
        };
        if let Some(field) = field {
            field.insert(&text);
        }
    }

    /// The context of the focused pane, then the workspace.
    pub fn contexts(&self) -> [Ctx; 2] {
        match self.focus {
            Focus::Where => [Ctx::Where, Ctx::Workspace],
            Focus::Messages => [Ctx::Messages, Ctx::Workspace],
        }
    }

    /// The actions that the palette offers for `query`. Each word of the query
    /// must be in the description or the short label.
    pub fn palette_items(&self, query: &str) -> Vec<&'static Binding> {
        let ctxs = self.contexts();
        let words: Vec<String> = query.split_whitespace().map(str::to_lowercase).collect();
        let mut items: Vec<&'static Binding> = keys::BINDINGS
            .iter()
            .filter(|b| {
                ctxs.contains(&b.ctx) && !matches!(b.action, Action::Move | Action::Palette)
            })
            .filter(|b| {
                let text = format!("{} {}", b.short, b.long).to_lowercase();
                words.iter().all(|word| text.contains(word.as_str()))
            })
            .collect();
        // Actions whose short label starts with the query come first.
        let first = words.first().map(String::as_str).unwrap_or_default();
        items.sort_by_key(|b| !b.short.starts_with(first));
        items
    }

    pub fn key(&mut self, event: impl Into<KeyEvent>) {
        let event: KeyEvent = event.into();
        match &self.screen {
            Screen::Running(run) => {
                match keys::lookup(&[Ctx::Run], event) {
                    Some(Action::PauseResume) => run.controls.toggle_pause(),
                    Some(Action::Stop) => run.controls.stop(),
                    _ => {}
                }
                return;
            }
            Screen::Done { .. } => {
                match keys::lookup(&[Ctx::Done], event) {
                    Some(Action::NewSelection) => {
                        // Deleted messages are gone, so start from fresh history
                        // and a range that names no deleted message.
                        self.screen = Screen::Workspace;
                        self.history = None;
                        self.range = Range::All;
                        self.preview = None;
                        self.focus = Focus::Where;
                        self.changed();
                    }
                    Some(Action::Quit) => self.should_quit = true,
                    _ => {}
                }
                return;
            }
            Screen::Workspace => {}
        }
        if self.modal.is_some() {
            self.error = None;
            self.notice = None;
            self.modal_key(event);
            return;
        }
        if self.typing_query {
            match event.code {
                KeyCode::Esc => {
                    self.typing_query = false;
                    self.query.clear();
                }
                KeyCode::Enter | KeyCode::Down => self.typing_query = false,
                _ => {
                    let before = self.query.text.clone();
                    self.query.handle(event);
                    if self.query.text != before {
                        self.cursor = 0;
                    }
                }
            }
            return;
        }
        // Esc undoes the newest thing first: a running job, then an error.
        if event.code == KeyCode::Esc {
            if let Some(job) = self.job.take() {
                job.abort();
                self.error = None;
                self.notice = Some("Cancelled. Nothing was deleted.".into());
                return;
            }
            if self.error.take().is_some() {
                return;
            }
        }
        match keys::lookup(&self.contexts(), event) {
            Some(action) => self.act(action, event.code),
            None if event.code == KeyCode::Esc && self.focus == Focus::Where => self.query.clear(),
            None => {}
        }
    }

    /// Do `action`. `code` is the key that asked for it, for actions such as
    /// Move and Open that use the key.
    fn act(&mut self, action: Action, code: KeyCode) {
        // Moving keeps the status line; any other action replaces it.
        if action != Action::Move {
            self.error = None;
            self.notice = None;
        }
        match action {
            Action::Quit => self.should_quit = true,
            Action::Help => self.modal = Some(Modal::Help),
            Action::Palette => {
                self.modal = Some(Modal::Palette {
                    input: TextInput::default(),
                    cursor: 0,
                })
            }
            Action::Source => self.open_source(false),
            Action::Filters => self.open_filters(),
            Action::Link => {
                self.modal = Some(Modal::Link {
                    input: TextInput::default(),
                    error: None,
                })
            }
            Action::Reload => self.load_catalog(),
            Action::Preview => self.start_preview(),
            Action::Delete => self.ask_delete(),
            Action::SwitchPane => {
                self.focus = match self.focus {
                    Focus::Where if self.history.is_some() => Focus::Messages,
                    _ => Focus::Where,
                }
            }
            Action::Find => {
                self.focus = Focus::Where;
                self.typing_query = true;
            }
            Action::PauseResume | Action::Stop | Action::NewSelection => {}
            action => match self.focus {
                Focus::Where => self.where_act(action, motion(code)),
                Focus::Messages => self.messages_act(action, motion(code)),
            },
        }
    }

    fn where_act(&mut self, action: Action, code: KeyCode) {
        let rows = self.rows();
        self.cursor = self.cursor.min(rows.len() - 1);
        if action == Action::Move {
            move_cursor(&mut self.cursor, rows.len() - 1, code);
            return;
        }
        let row = rows[self.cursor];
        match (action, row) {
            (Action::Select, _) => {
                self.toggle(row, &rows);
                self.changed();
            }
            (Action::Open, Row::Server(index)) => {
                if code == KeyCode::Enter && self.servers[index].expanded {
                    self.servers[index].expanded = false;
                } else {
                    self.servers[index].expanded = true;
                    self.load_channels(index);
                }
            }
            (Action::Open, Row::Channel(index, channel_index)) => {
                let channel = self.servers[index]
                    .channels
                    .as_deref()
                    .and_then(|channels| channels.get(channel_index))
                    .cloned();
                if let Some(channel) = channel {
                    self.open_history(channel);
                }
            }
            (Action::Open, Row::Dm(index)) => {
                let channel = self.dms[index].channel.clone();
                self.open_history(channel);
            }
            (Action::Back, Row::Server(index)) => self.servers[index].expanded = false,
            (Action::Back, Row::Channel(index, _)) => {
                self.cursor = rows
                    .iter()
                    .position(|r| *r == Row::Server(index))
                    .unwrap_or(0)
            }
            _ => {}
        }
    }

    fn toggle(&mut self, row: Row, rows: &[Row]) {
        match row {
            Row::ServersHeader => {
                let shown: Vec<usize> = rows
                    .iter()
                    .filter_map(|r| match r {
                        Row::Server(index) => Some(*index),
                        _ => None,
                    })
                    .collect();
                let on = !shown.iter().all(|&index| self.servers[index].all);
                for index in shown {
                    self.servers[index].all = on;
                    self.servers[index].picked.clear();
                }
            }
            Row::Server(index) => {
                let server = &mut self.servers[index];
                server.all = !server.all;
                server.picked.clear();
            }
            Row::Channel(index, channel_index) => {
                let server = &mut self.servers[index];
                let channels = server.channels.as_deref().unwrap_or_default();
                let id = channels[channel_index].id.clone();
                if server.all {
                    server.all = false;
                    server.picked = channels.iter().map(|c| c.id.clone()).collect();
                    server.picked.remove(&id);
                } else if !server.picked.remove(&id) {
                    server.picked.insert(id);
                }
            }
            Row::DmsHeader => {
                let shown: Vec<usize> = rows
                    .iter()
                    .filter_map(|r| match r {
                        Row::Dm(index) => Some(*index),
                        _ => None,
                    })
                    .collect();
                let on = !shown.iter().all(|&index| self.dms[index].checked);
                for index in shown {
                    self.dms[index].checked = on;
                }
            }
            Row::Dm(index) => self.dms[index].checked = !self.dms[index].checked,
        }
    }

    fn messages_act(&mut self, action: Action, code: KeyCode) {
        let Some(history) = &mut self.history else {
            self.focus = Focus::Where;
            return;
        };
        if action == Action::Open {
            if matches!(history.load, HistoryLoad::Failed(_)) {
                self.load_messages(false);
            }
            return;
        }
        let last = history.messages.len().saturating_sub(1);
        if action == Action::Move {
            if code == KeyCode::Down && history.cursor == last && history.more {
                self.load_messages(true);
            } else {
                move_cursor(&mut history.cursor, last, code);
            }
            return;
        }
        let channel = history.channel.clone();
        let message = history.messages.get(history.cursor).cloned();
        match (action, message) {
            (Action::Back, _) => self.focus = Focus::Where,
            (Action::ClearRange, _) => {
                self.range = Range::All;
                self.changed();
                self.notice = Some("Range cleared: all your messages in the scope.".into());
            }
            (Action::Mark, Some(m)) => {
                if !self.own(&m) {
                    self.error = Some("You can mark only your own messages. To mark pinned messages, turn on pinned messages in Filters (f).".into());
                    return;
                }
                let reference = message_ref(&m);
                let range = match std::mem::replace(&mut self.range, Range::All) {
                    Range::Only(mut set) => {
                        if !set.remove(&reference) {
                            set.insert(reference);
                        }
                        Range::Only(set)
                    }
                    _ => Range::Only(BTreeSet::from([reference])),
                };
                self.set_range(range, &channel);
                if let Some(h) = &mut self.history {
                    h.cursor = (h.cursor + 1).min(h.messages.len().saturating_sub(1));
                }
            }
            (Action::Older, Some(m)) => self.set_range(Range::Older(message_ref(&m)), &channel),
            (Action::Newer, Some(m)) => self.set_range(Range::Newer(message_ref(&m)), &channel),
            _ => {}
        }
    }

    fn modal_key(&mut self, event: KeyEvent) {
        let Some(modal) = self.modal.take() else {
            return;
        };
        let code = event.code;
        let plain = !event
            .modifiers
            .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT);
        self.modal = match modal {
            Modal::Help => None,
            Modal::Confirm => {
                if plain && code == KeyCode::Char('y') {
                    self.start_run();
                } else {
                    self.notice = Some("Deletion cancelled. Nothing was deleted.".into());
                }
                None
            }
            Modal::Preview { mut cursor } => {
                let last = self
                    .preview_ready()
                    .map_or(0, |p| p.jobs.len().saturating_sub(1));
                match code {
                    KeyCode::Char('d') => {
                        self.ask_delete();
                        return;
                    }
                    KeyCode::Char('p') => {
                        self.start_preview();
                        None
                    }
                    code if move_cursor(&mut cursor, last, motion(code)) => {
                        Some(Modal::Preview { cursor })
                    }
                    _ => None,
                }
            }
            Modal::Palette {
                mut input,
                mut cursor,
            } => {
                let count = self.palette_items(&input.text).len();
                match code {
                    KeyCode::Esc => None,
                    KeyCode::Enter => {
                        if let Some(binding) = self.palette_items(&input.text).get(cursor) {
                            self.act(binding.action, keys::first_key(binding).code);
                        }
                        // The action can open its own form.
                        return;
                    }
                    KeyCode::Up | KeyCode::Down => {
                        move_cursor(&mut cursor, count.saturating_sub(1), code);
                        Some(Modal::Palette { input, cursor })
                    }
                    _ => {
                        if input.handle(event) {
                            cursor = 0;
                        }
                        Some(Modal::Palette { input, cursor })
                    }
                }
            }
            Modal::LinkRange(reference) => {
                let channel_id = reference.channel_id.clone();
                let range = match code {
                    KeyCode::Char('o') => Some(Range::Older(reference)),
                    KeyCode::Char('n') => Some(Range::Newer(reference)),
                    KeyCode::Char(' ') => {
                        Some(match std::mem::replace(&mut self.range, Range::All) {
                            Range::Only(mut set) => {
                                set.insert(reference);
                                Range::Only(set)
                            }
                            _ => Range::Only(BTreeSet::from([reference])),
                        })
                    }
                    _ => None,
                };
                if let Some(range) = range {
                    // The link already added its channel to the scope.
                    self.range = range;
                    self.changed();
                    self.notice = Some(format!(
                        "Range set from the linked message in channel {channel_id}."
                    ));
                }
                None
            }
            Modal::Link { mut input, error } => match code {
                KeyCode::Esc => None,
                KeyCode::Enter => match parse_link(&input.text) {
                    Ok(link) => self.apply_link(link),
                    Err(e) => Some(Modal::Link {
                        input,
                        error: Some(e.to_string()),
                    }),
                },
                _ => {
                    input.handle(event);
                    Some(Modal::Link { input, error })
                }
            },
            Modal::Source(form) => self.source_key(form, event),
            Modal::Filters(form) => self.filters_key(form, event),
        };
    }

    fn apply_link(&mut self, link: Link) -> Option<Modal> {
        let channel = self
            .servers
            .iter()
            .flat_map(|server| server.channels.iter().flatten())
            .chain(self.dms.iter().map(|dm| &dm.channel))
            .find(|c| c.id == link.channel_id)
            .cloned()
            .unwrap_or_else(|| Channel {
                id: link.channel_id.clone(),
                name: Some(match &link.guild_id {
                    Some(_) => format!("channel {}", link.channel_id),
                    None => format!("DM {}", link.channel_id),
                }),
                kind: if link.guild_id.is_some() { 0 } else { 1 },
                guild_id: link.guild_id.clone(),
                recipients: Vec::new(),
            });
        self.ensure_in_scope(&channel);
        self.changed();
        if self.notice.is_none() {
            self.notice = Some(format!("{} is already in the scope.", channel.label()));
        }
        link.message_id.map(|message_id| {
            Modal::LinkRange(MessageRef {
                channel_id: link.channel_id,
                message_id,
            })
        })
    }

    fn source_key(&mut self, mut form: SourceForm, event: KeyEvent) -> Option<Modal> {
        match event.code {
            KeyCode::Esc => return None,
            KeyCode::Up | KeyCode::BackTab | KeyCode::Down | KeyCode::Tab => {
                form.field = step_field(form.fields(), form.field, event.code)
            }
            KeyCode::Left | KeyCode::Right | KeyCode::Char(' ')
                if form.field == SourceField::Kind =>
            {
                form.package_mode = !form.package_mode
            }
            KeyCode::Enter => {
                // Keep the app's token until this form passes its checks.
                let token = Some(form.token.text.trim().to_string())
                    .filter(|token| !token.is_empty())
                    .or_else(|| self.token.clone());
                if form.for_delete {
                    if token.is_none() {
                        form.error = Some("You entered no token. Paste your account token to delete, or press Esc to keep the preview only.".into());
                        return Some(Modal::Source(form));
                    }
                    self.token = token;
                    return Some(Modal::Confirm);
                }
                if form.package_mode {
                    let typed = form.package.text.trim();
                    let path = PathBuf::from(typed);
                    if typed.is_empty() || !path.exists() {
                        form.error = Some(format!(
                            "The package path {typed:?} does not exist. Enter the path of the Discord data package ZIP or its extracted folder."
                        ));
                        return Some(Modal::Source(form));
                    }
                    self.package = Some(path);
                } else {
                    if token.is_none() {
                        form.error = Some("You entered no token. Paste your account token, or choose Data package to browse offline.".into());
                        return Some(Modal::Source(form));
                    }
                    self.package = None;
                }
                self.token = token;
                self.load_catalog();
                return None;
            }
            _ => {
                if let Some(field) = form.text_field() {
                    field.handle(event);
                }
                // A typed path means the user wants the package.
                if form.field == SourceField::Package && !form.package.is_empty() {
                    form.package_mode = true;
                }
            }
        }
        Some(Modal::Source(form))
    }

    fn filters_key(&mut self, mut form: FilterForm, event: KeyEvent) -> Option<Modal> {
        match event.code {
            KeyCode::Esc => return None,
            KeyCode::Up | KeyCode::BackTab | KeyCode::Down | KeyCode::Tab => {
                form.field = step_field(&FILTER_FIELDS, form.field, event.code)
            }
            KeyCode::Left if form.field == FilterField::Types => {
                form.type_cursor = form.type_cursor.saturating_sub(1)
            }
            KeyCode::Right if form.field == FilterField::Types => {
                form.type_cursor = (form.type_cursor + 1).min(TYPE_NAMES.len() - 1)
            }
            KeyCode::Char(' ') if form.field == FilterField::Types => {
                form.types[form.type_cursor] = !form.types[form.type_cursor]
            }
            KeyCode::Char(' ') if form.field == FilterField::Pinned => form.pinned = !form.pinned,
            // An invalid form stays open; the status line shows why.
            KeyCode::Enter => {
                if self.apply_filters(&form).is_ok() {
                    return None;
                }
            }
            _ => {
                if let Some(field) = form.text_field() {
                    field.handle(event);
                }
            }
        }
        Some(Modal::Filters(form))
    }

    fn apply_filters(&mut self, form: &FilterForm) -> anyhow::Result<()> {
        let (filter, settings) = form.parse()?;
        self.config.filter = filter;
        self.config.settings = settings;
        self.config.include_pinned = form.pinned;
        self.changed();
        self.notice = Some("Filters and speed saved. Press p to preview.".into());
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn fixture() -> App {
        App::new(Options {
            token: None,
            package: Some(
                PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/package.zip"),
            ),
            guild: None,
            channel: None,
            settings: Default::default(),
            filter: Filter::default(),
            include_pinned: false,
            token_store: discord_toolkit_core::resume::TokenStore::Off,
        })
    }

    async fn settle(app: &mut App) {
        tokio::time::timeout(Duration::from_secs(5), async {
            while app.busy() {
                tokio::time::sleep(Duration::from_millis(1)).await;
                app.tick().await;
            }
        })
        .await
        .unwrap();
    }

    fn cursor_to(app: &mut App, row: Row) {
        app.cursor = app.rows().iter().position(|r| *r == row).unwrap();
    }

    #[tokio::test]
    async fn package_workspace_previews_exact_selection_and_needs_confirmation() {
        let mut app = fixture();
        app.start();
        settle(&mut app).await;
        assert!(
            app.listed && app.modal.is_none(),
            "lists load with no key press"
        );
        assert_eq!(app.servers[0].id, "900");
        assert_eq!(app.dms[0].channel.id, "222");

        // Everything: both section headers, then preview.
        cursor_to(&mut app, Row::ServersHeader);
        app.key(KeyCode::Char(' '));
        cursor_to(&mut app, Row::DmsHeader);
        app.key(KeyCode::Char(' '));
        app.key(KeyCode::Char('p'));
        settle(&mut app).await;
        assert_eq!(app.preview_ready().unwrap().total(), 50);
        assert!(matches!(app.modal, Some(Modal::Preview { .. })));
        app.key(KeyCode::Esc);
        assert!(app.modal.is_none() && matches!(app.screen, Screen::Workspace));

        // Marked messages across a server channel and a DM.
        cursor_to(&mut app, Row::Server(0));
        app.key(KeyCode::Right);
        settle(&mut app).await;
        cursor_to(&mut app, Row::Channel(0, 0));
        app.key(KeyCode::Enter);
        settle(&mut app).await;
        assert_eq!(app.focus, Focus::Messages);
        app.key(KeyCode::Char(' '));
        app.key(KeyCode::Char(' '));
        app.key(KeyCode::Left);
        cursor_to(&mut app, Row::Dm(0));
        app.key(KeyCode::Enter);
        settle(&mut app).await;
        app.key(KeyCode::Char(' '));
        assert!(
            app.preview_ready().is_none(),
            "a change makes the preview out of date"
        );
        app.key(KeyCode::Char('d'));
        settle(&mut app).await;
        let run = app.preview_ready().unwrap();
        assert_eq!(run.total(), 3);
        assert_eq!(run.jobs.len(), 2);

        // Delete needs a token, then y. Any other key cancels.
        app.key(KeyCode::Char('d'));
        assert!(matches!(
            app.modal,
            Some(Modal::Source(SourceForm {
                for_delete: true,
                ..
            }))
        ));
        app.paste("not-a-real-token");
        app.key(KeyCode::Enter);
        assert!(matches!(app.modal, Some(Modal::Confirm)));
        app.key(KeyCode::Char('n'));
        assert!(
            app.modal.is_none() && matches!(app.screen, Screen::Workspace) && app.job.is_none()
        );

        // Older than a boundary, in the DM history that is still open.
        assert_eq!(app.focus, Focus::Messages);
        app.key(KeyCode::Char('c'));
        app.key(KeyCode::Down);
        let boundary = app.history.as_ref().unwrap().messages[1]
            .id
            .parse::<u64>()
            .unwrap();
        app.key(KeyCode::Char('o'));
        app.key(KeyCode::Char('p'));
        settle(&mut app).await;
        let run = app.preview_ready().unwrap();
        assert!(run.total() > 0);
        assert!(
            run.jobs
                .iter()
                .flat_map(|job| &job.items)
                .all(|&message| message < boundary)
        );
        assert!(matches!(app.screen, Screen::Workspace));
    }

    #[tokio::test]
    async fn filters_form_validates_and_name_filter_narrows_rows() {
        let mut app = fixture();
        app.start();
        settle(&mut app).await;
        app.key(KeyCode::Char('f'));
        app.key(KeyCode::Tab);
        app.key(KeyCode::Tab);
        app.paste("2026-13-01");
        app.key(KeyCode::Enter);
        let Some(Modal::Filters(form)) = &app.modal else {
            panic!("an invalid date keeps the form open");
        };
        assert!(form.parse().unwrap_err().to_string().contains("YYYY-MM-DD"));
        app.key(KeyCode::Esc);
        assert!(app.config.filter.after.is_none());

        app.key(KeyCode::Char('/'));
        app.paste("no such name");
        assert_eq!(app.rows(), vec![Row::ServersHeader, Row::DmsHeader]);
        app.key(KeyCode::Esc);
        assert_eq!(app.rows().len(), 4);
    }

    #[tokio::test]
    async fn a_palette_action_opens_its_form() {
        let mut app = fixture();
        app.start();
        settle(&mut app).await;
        app.key(KeyCode::Char(':'));
        app.paste("filters");
        app.key(KeyCode::Enter);
        assert!(
            matches!(app.modal, Some(Modal::Filters(_))),
            "the palette must not close the form that its action opened"
        );
    }

    #[tokio::test]
    async fn pasted_dm_link_adds_scope_and_asks_for_the_range() {
        let mut app = fixture();
        app.start();
        settle(&mut app).await;
        app.key(KeyCode::Char('l'));
        app.paste("https://discord.com/channels/@me/333/444");
        app.key(KeyCode::Enter);
        assert!(
            app.dms
                .iter()
                .any(|dm| dm.channel.id == "333" && dm.checked)
        );
        assert!(matches!(app.modal, Some(Modal::LinkRange(_))));
        app.key(KeyCode::Char('n'));
        assert!(matches!(&app.range, Range::Newer(r) if r.message_id == "444"));
    }

    /// A confirm result as the job would deliver it, from a preview that a local
    /// address confirmed, so a test sends nothing to Discord.
    async fn confirmed_result() -> anyhow::Result<(ConfirmedRun, DiscordClient)> {
        let discord = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", discord.local_addr().unwrap());
        tokio::spawn(async move {
            let app = axum::Router::new().route(
                "/v9/users/@me",
                axum::routing::get(|| async {
                    axum::Json(serde_json::json!({"id":"7","username":"owner"}))
                }),
            );
            axum::serve(discord, app).await.unwrap();
        });
        let client = DiscordClient::with_base("token", base)?;
        let run = PreparedRun {
            account_id: "unknown".into(),
            account_label: String::new(),
            jobs: Vec::new(),
            complete: true,
        }
        .confirm(&client)
        .await?;
        Ok((run, client))
    }

    #[tokio::test]
    async fn a_confirm_for_an_old_selection_starts_no_run() {
        let mut app = fixture();
        app.start();
        settle(&mut app).await;
        let revision = app.revision;
        cursor_to(&mut app, Row::ServersHeader);
        app.key(KeyCode::Char(' '));
        app.apply(Loaded::Confirmed {
            revision,
            result: confirmed_result().await,
        });
        assert!(matches!(app.screen, Screen::Workspace));
        assert!(
            app.notice
                .as_deref()
                .unwrap()
                .contains("Nothing was deleted")
        );
    }

    #[tokio::test]
    async fn a_second_start_waits_for_the_running_job() {
        let mut app = fixture();
        app.start();
        settle(&mut app).await;
        cursor_to(&mut app, Row::ServersHeader);
        app.key(KeyCode::Char(' '));
        app.key(KeyCode::Char('p'));
        settle(&mut app).await;
        let held = tokio::spawn(std::future::pending::<Loaded>());
        let handle_id = held.id();
        app.job = Some(held);
        app.modal = Some(Modal::Confirm);
        app.key(KeyCode::Char('y'));
        assert_eq!(app.job.as_ref().unwrap().id(), handle_id);
        assert_eq!(app.notice.as_deref(), Some(JOB_BUSY));
        app.cancel_tasks();
    }

    #[tokio::test]
    async fn a_finished_preview_keeps_an_open_form() {
        let mut app = fixture();
        app.start();
        settle(&mut app).await;
        cursor_to(&mut app, Row::ServersHeader);
        app.key(KeyCode::Char(' '));
        app.key(KeyCode::Char('p'));
        app.key(KeyCode::Char('f'));
        app.paste("typed text");
        settle(&mut app).await;
        assert!(app.preview_ready().is_some(), "the plan shows the count");
        let Some(Modal::Filters(form)) = &app.modal else {
            panic!("the preview replaced the open form");
        };
        assert_eq!(form.content.text, "typed text");
    }

    #[tokio::test]
    async fn a_failed_history_load_can_retry() {
        let mut app = fixture();
        app.start();
        settle(&mut app).await;
        let missing = Channel {
            id: "999".into(),
            name: Some("gone".into()),
            kind: 1,
            guild_id: None,
            recipients: Vec::new(),
        };
        app.open_history(missing.clone());
        settle(&mut app).await;
        let load = |app: &App| app.history.as_ref().unwrap().load.clone();
        assert!(matches!(load(&app), HistoryLoad::Failed(_)));
        app.key(KeyCode::Enter);
        assert!(app.busy(), "Enter must load the channel again");
        settle(&mut app).await;
        assert!(matches!(load(&app), HistoryLoad::Failed(_)));
        app.open_history(missing);
        assert!(app.busy(), "opening the channel again must load it again");
        settle(&mut app).await;
    }

    #[tokio::test]
    async fn the_delete_form_keeps_focus_on_the_token() {
        let mut app = fixture();
        app.start();
        settle(&mut app).await;
        cursor_to(&mut app, Row::ServersHeader);
        app.key(KeyCode::Char(' '));
        app.key(KeyCode::Char('p'));
        settle(&mut app).await;
        app.key(KeyCode::Char('d'));
        for code in [KeyCode::Down, KeyCode::Tab, KeyCode::Up, KeyCode::Down] {
            app.key(code);
        }
        app.paste("pasted-token");
        app.key(KeyCode::Enter);
        assert!(matches!(app.modal, Some(Modal::Confirm)));
        assert_eq!(app.token.as_deref(), Some("pasted-token"));
    }

    #[tokio::test]
    async fn a_form_error_leaves_the_token_unchanged() {
        let mut app = fixture();
        app.start();
        settle(&mut app).await;
        app.key(KeyCode::Char('s'));
        app.key(KeyCode::Up);
        app.paste("new-token");
        app.key(KeyCode::Down);
        app.paste("/no/such/package");
        app.key(KeyCode::Enter);
        assert!(matches!(app.modal, Some(Modal::Source(_))));
        assert_eq!(app.token, None);
    }

    #[tokio::test]
    async fn a_rejected_token_makes_the_next_delete_ask_for_a_token() {
        let mut app = fixture();
        app.start();
        settle(&mut app).await;
        cursor_to(&mut app, Row::ServersHeader);
        app.key(KeyCode::Char(' '));
        app.key(KeyCode::Char('p'));
        settle(&mut app).await;
        app.token = Some("revoked".into());
        app.apply(Loaded::Confirmed {
            revision: app.revision,
            result: Err(TokenRejected.into()),
        });
        assert_eq!(app.token, None);
        assert!(app.error.as_deref().unwrap().contains("rejected"));
        app.modal = None;
        app.key(KeyCode::Char('d'));
        assert!(matches!(
            app.modal,
            Some(Modal::Source(SourceForm {
                for_delete: true,
                ..
            }))
        ));
    }

    #[test]
    fn links_parse_and_bad_input_names_the_fix() {
        assert_eq!(
            parse_link("https://ptb.discord.com/channels/900/111/12345").unwrap(),
            Link {
                guild_id: Some("900".into()),
                channel_id: "111".into(),
                message_id: Some("12345".into())
            }
        );
        assert_eq!(parse_link(" 222 ").unwrap().channel_id, "222");
        let error = parse_link("https://example.com/channels/@me/1").unwrap_err();
        assert!(error.to_string().contains("Copy Link"));
        assert!(parse_link("https://discord.com/channels/@me/01").is_err());
    }
}
