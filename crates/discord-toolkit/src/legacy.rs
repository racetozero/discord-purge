//! The `discord-purge` command. Its flags and output stay as they were before
//! `discord purge` existed, so scripts that call it keep working.

use clap::{Parser, Subcommand};

use discord_toolkit_core::api::DiscordClient;

use crate::purge::PurgeArgs;

#[derive(Parser, Debug)]
#[command(
    name = "discord-purge",
    version,
    about = "Delete your own Discord messages (TUI + web panel).",
    long_about = "Delete your own Discord messages from a data package or live search.\n\
    Deletes ONLY the token owner's own messages. Automating a user account breaks\n\
    Discord's Terms of Service and can get it banned. Dry run is the default.\n\
    The same tool is also `discord purge`, part of the `discord` command."
)]
struct Cli {
    #[command(subcommand)]
    command: Option<Command>,

    /// Your user token. Also read from the DISCORD_TOKEN environment variable.
    /// Without it, the saved token is used. A token that Discord accepts in the
    /// CLI, the TUI, or the web panel is saved for all of them.
    #[arg(long, env = "DISCORD_TOKEN", hide_env_values = true)]
    token: Option<String>,

    #[command(flatten)]
    purge: PurgeArgs,
}

#[derive(Subcommand, Debug)]
enum Command {
    /// Prepare process headers in the private identity cache.
    Identity {
        /// Fetch public build metadata, bootstrap installation, and verify HTTP/3.
        #[arg(long)]
        check: bool,
    },
    /// Save your Discord token for later runs, and show how to find it.
    Login {
        /// Provide the token directly instead of pasting it when asked. Also
        /// read from DISCORD_TOKEN.
        #[arg(long, env = "DISCORD_TOKEN", hide_env_values = true)]
        token: Option<String>,

        /// Forget the saved token instead of saving one.
        #[arg(long)]
        forget: bool,
    },
    /// Update to the latest release.
    Update,
}

pub async fn main() -> anyhow::Result<()> {
    let cli = Cli::parse();
    match cli.command {
        Some(Command::Login { token, forget }) => {
            crate::auth::login(token, forget, false).await?;
        }
        Some(Command::Update) => {
            crate::update::run("discord-purge", false).await?;
        }
        Some(Command::Identity { check }) => {
            let path = identity(check).await?;
            println!("{}", identity_text(&path, check));
        }
        None => {
            crate::purge::run(cli.purge, cli.token, false).await?;
        }
    }
    Ok(())
}

/// Prepare the identity cache, and with `check` verify the HTTP/3 transport.
pub async fn identity(check: bool) -> anyhow::Result<std::path::PathBuf> {
    let path = discord_toolkit_core::identity::initialize().await?;
    if check {
        DiscordClient::new("")?.check_connection().await?;
    }
    Ok(path)
}

pub fn identity_text(path: &std::path::Path, check: bool) -> String {
    let mut text = format!("Process identity cache: {}", path.display());
    if check {
        text.push_str("\nIdentity cache prepared. HTTP/3 check passed. No account token was sent.");
    }
    text
}
