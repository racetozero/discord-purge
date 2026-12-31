//! The `discord` command: parsing, global flags, and dispatch.

use clap::{CommandFactory, FromArgMatches, Parser, Subcommand};
use serde_json::json;

use discord_toolkit_core::api::{self, DiscordClient};
use discord_toolkit_core::resume;

use crate::output::{self, Exit, Format, Invalid, NoToken, Out, Unknown};
use crate::purge::PurgeArgs;

#[derive(Parser, Debug)]
#[command(
    name = "discord",
    version,
    about = "Use your Discord account from the shell: read, send, search, export, and purge messages.",
    long_about = "Use your Discord account from the shell with your own token.\n\n\
        Start with `discord auth login`. Agents: add --agent (or set DISCORD_AGENT=1) and read `discord skill`.\n\
        Add --read-only (or DISCORD_READ_ONLY=1) to refuse every change to Discord.\n\
        Output: text on a terminal, JSON when piped, one JSON envelope per command with --agent.\n\
        Exit codes: 0 ok, 1 Discord API error, 2 auth error, 3 invalid input, refused by read-only mode, or not confirmed, 4 unknown command, 5 other failure.\n\n\
        Automating a user account breaks Discord's Terms of Service and can get it banned.",
    subcommand_required = true,
    arg_required_else_help = true
)]
struct Cli {
    #[command(flatten)]
    global: GlobalArgs,
    #[command(subcommand)]
    command: Command,
}

#[derive(clap::Args, Debug)]
struct GlobalArgs {
    /// Your user token. Also read from DISCORD_TOKEN. Without it, the token
    /// saved by `discord auth login` is used.
    #[arg(long, global = true, env = "DISCORD_TOKEN", hide_env_values = true)]
    token: Option<String>,
    /// Agent mode: one compact JSON envelope on stdout (errors too), no prompts, no TUI.
    #[arg(long, global = true, env = "DISCORD_AGENT", value_parser = clap::builder::BoolishValueParser::new(), num_args = 0, default_missing_value = "true", default_value = "false")]
    agent: bool,
    /// Refuse every request that would change data on Discord (send, edit, delete, react, purge).
    #[arg(long, global = true, env = "DISCORD_READ_ONLY", value_parser = clap::builder::BoolishValueParser::new(), num_args = 0, default_missing_value = "true", default_value = "false")]
    read_only: bool,
    /// Output format.
    #[arg(long, global = true, value_enum, default_value_t = Format::Auto)]
    format: Format,
    /// Keep only these fields (comma-separated, dot paths allowed: id,author.username).
    #[arg(long, global = true, value_delimiter = ',', value_name = "FIELDS")]
    select: Vec<String>,
    /// Return Discord's objects unchanged instead of the lean form of messages.
    #[arg(long, global = true)]
    raw: bool,
    /// Confirm destructive actions in advance (required outside a terminal and in agent mode).
    #[arg(long, short = 'y', global = true)]
    yes: bool,
}

#[allow(clippy::large_enum_variant)]
#[derive(Subcommand, Debug)]
enum Command {
    /// Delete your own messages: terminal UI by default, --web for the browser panel, --no-tui for a plain run.
    Purge(PurgeArgs),
    /// Save, check, and forget your token.
    #[command(subcommand)]
    Auth(AuthCommand),
    /// Read users: yourself, another user, a profile.
    #[command(subcommand)]
    User(crate::resources::UserCommand),
    /// Servers: list, get, channels, roles, leave.
    #[command(subcommand)]
    Guild(crate::resources::GuildCommand),
    /// Channels and threads: get, create, edit, delete, threads, thread-create.
    #[command(subcommand)]
    Channel(crate::resources::ChannelCommand),
    /// Direct messages: list, open.
    #[command(subcommand)]
    Dm(crate::resources::DmCommand),
    /// Messages: list, get, send, edit, delete, pin, unpin, pins, react, unreact, reactions, typing.
    #[command(subcommand)]
    Message(crate::resources::MessageCommand),
    /// Find messages with Discord's search filters: words, author, mentions, has, pinned, channel, dates, and more.
    Search(crate::search_cmd::SearchArgs),
    /// Save messages (and their files) from a channel, DM, or server to a folder.
    Export(crate::search_cmd::ExportArgs),
    /// Send any request to the Discord API: discord api get /users/@me
    Api(crate::resources::ApiArgs),
    /// Print the agent skill (how an agent uses this command), or install it.
    Skill {
        /// Write DIR/discord/SKILL.md (default .claude/skills).
        #[arg(long, num_args = 0..=1, default_missing_value = ".claude/skills", value_name = "DIR")]
        install: Option<std::path::PathBuf>,
    },
    /// Prepare process headers in the private identity cache.
    Identity {
        /// Fetch public build metadata, bootstrap installation, and verify HTTP/3.
        #[arg(long)]
        check: bool,
    },
    /// Update discord and discord-purge to the latest release.
    Update,
}

#[derive(Subcommand, Debug)]
enum AuthCommand {
    /// Verify a token and save it for later runs (pass --token, set DISCORD_TOKEN, or paste it).
    Login,
    /// Forget the saved token.
    Logout,
    /// Show the account that the token signs in as.
    Status,
}

/// What every command needs: the output settings and the token.
pub struct Ctx {
    pub out: Out,
    /// Keep Discord's objects unchanged (`--raw`).
    pub raw: bool,
    token: Option<String>,
}

impl Ctx {
    /// `--token`, DISCORD_TOKEN, or the saved token.
    pub fn token(&self) -> anyhow::Result<String> {
        self.token
            .clone()
            .filter(|token| !token.trim().is_empty())
            .or_else(resume::load_token)
            .ok_or_else(|| {
                NoToken(
                    "You did not supply a token. Run `discord auth login`, pass --token <token>, or set DISCORD_TOKEN.".into(),
                )
                .into()
            })
    }

    pub async fn client(&self) -> anyhow::Result<DiscordClient> {
        let token = self.token()?;
        discord_toolkit_core::identity::initialize().await?;
        DiscordClient::new(token)
    }
}

pub async fn run(argv: Vec<String>) -> Exit {
    let agent = argv
        .iter()
        .skip(1)
        .take_while(|arg| *arg != "--")
        .any(|arg| arg == "--agent" || arg == "--agent=true")
        || output::env_flag("DISCORD_AGENT");
    output::set_agent(agent);
    match dispatch(argv).await {
        Ok(exit) => exit,
        Err(error) => output::report(&error),
    }
}

async fn dispatch(argv: Vec<String>) -> anyhow::Result<Exit> {
    let mut command = Cli::command();
    let matches = match command.try_get_matches_from_mut(&argv) {
        Ok(matches) => matches,
        // --help and --version.
        Err(error) if !error.use_stderr() => {
            let _ = error.print();
            return Ok(Exit::Ok);
        }
        // `discord` or `discord auth` alone: people asked for the help.
        Err(error)
            if error.kind() == clap::error::ErrorKind::DisplayHelpOnMissingArgumentOrSubcommand
                && !output::agent_mode() =>
        {
            let _ = error.print();
            return Ok(Exit::Ok);
        }
        Err(error) => {
            let unknown = error.kind() == clap::error::ErrorKind::InvalidSubcommand;
            if output::agent_mode() {
                let rendered = error.render().to_string();
                let message = rendered.trim().trim_start_matches("error: ").to_string();
                return Err(if unknown {
                    Unknown(message).into()
                } else {
                    Invalid(message).into()
                });
            }
            let _ = error.print();
            return Ok(if unknown {
                Exit::Unknown
            } else {
                Exit::Invalid
            });
        }
    };
    let mut path = Vec::new();
    let mut cursor = &matches;
    while let Some((name, sub)) = cursor.subcommand() {
        path.push(name);
        cursor = sub;
    }
    output::set_command(path.join(" "));
    let cli = Cli::from_arg_matches(&matches)?;
    let global = cli.global;
    if global.read_only {
        api::set_read_only(true);
    }
    let ctx = Ctx {
        out: Out {
            agent: global.agent || output::agent_mode(),
            format: global.format,
            select: global.select,
            yes: global.yes,
        },
        raw: global.raw,
        token: global.token,
    };
    let out = &ctx.out;

    match cli.command {
        Command::Purge(args) => {
            let summary = crate::purge::run(args, ctx.token.clone(), out.agent).await?;
            if out.agent {
                out.item(summary, |_| String::new())?;
            }
        }
        Command::Auth(AuthCommand::Login) => {
            let result = crate::auth::login(ctx.token.clone(), false, out.agent).await?;
            if out.agent {
                out.item(result, |_| String::new())?;
            }
        }
        Command::Auth(AuthCommand::Logout) => {
            let result = crate::auth::login(None, true, out.agent).await?;
            if out.agent {
                out.item(result, |_| String::new())?;
            }
        }
        Command::Auth(AuthCommand::Status) => {
            let client = ctx.client().await?;
            let me = client.current_user().await?;
            let saved = resume::load_token();
            let source = match (&ctx.token, saved) {
                (Some(token), _) if !token.trim().is_empty() => "flag or DISCORD_TOKEN",
                _ => "saved token",
            };
            out.item(
                json!({
                    "user": me,
                    "label": me.label(),
                    "token_source": source,
                    "read_only": api::read_only(),
                }),
                |data| {
                    format!(
                        "Signed in as {} (id {}).\nToken: {source}.{}",
                        me.label(),
                        me.id,
                        if data["read_only"] == true {
                            "\nRead-only mode is on."
                        } else {
                            ""
                        }
                    )
                },
            )?;
        }
        Command::User(command) => crate::resources::user(command, &ctx).await?,
        Command::Guild(command) => crate::resources::guild(command, &ctx).await?,
        Command::Channel(command) => crate::resources::channel(command, &ctx).await?,
        Command::Dm(command) => crate::resources::dm(command, &ctx).await?,
        Command::Message(command) => crate::resources::message(command, &ctx).await?,
        Command::Search(args) => crate::search_cmd::search(args, &ctx).await?,
        Command::Export(args) => crate::search_cmd::export(args, &ctx).await?,
        Command::Api(args) => crate::resources::api(args, &ctx).await?,
        Command::Skill { install } => crate::skill::run(out, install)?,
        Command::Identity { check } => {
            let path = crate::legacy::identity(check).await?;
            out.item(json!({ "path": path, "http3_checked": check }), |_| {
                crate::legacy::identity_text(&path, check)
            })?;
        }
        Command::Update => {
            let version = crate::update::run("discord", out.agent).await?;
            if out.agent {
                out.item(json!({ "version": version }), |_| String::new())?;
            }
        }
    }
    Ok(Exit::Ok)
}
