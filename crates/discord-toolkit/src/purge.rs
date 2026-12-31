//! `purge`: delete your own messages. Shared by `discord purge` and the
//! `discord-purge` command, so both take the same flags and print the same text.
//!
//! Three modes: a terminal UI (default), a headless run (`--no-tui`), and a
//! local web panel (`--web`). Every mode shares the same engine and defaults to
//! a dry run; a real deletion needs `--execute` (headless) or an explicit
//! confirmation (TUI/web).

use std::path::PathBuf;
use std::time::Duration;

use serde_json::{Value, json};

use discord_toolkit_core::api::{self, DiscordClient};
use discord_toolkit_core::engine::EngineConfig;
use discord_toolkit_core::filter::Filter;
use discord_toolkit_core::resume::{self, format_duration};
use discord_toolkit_core::{Options, Source, prepare};

#[derive(clap::Args, Debug, Clone)]
pub struct PurgeArgs {
    /// Keep a new token in memory only. The saved token is still used when no
    /// token is given.
    #[arg(long)]
    pub no_save_token: bool,

    /// Path to a data package .zip or an extracted folder. When set, the
    /// package is the source and no search happens.
    #[arg(long)]
    pub package: Option<PathBuf>,

    /// Live-search a server by guild id (instead of a package).
    #[arg(long)]
    pub guild: Option<String>,

    /// Live-search a DM or group DM by channel id (instead of a package).
    #[arg(long)]
    pub channel: Option<String>,

    /// Only messages whose text contains this substring, or a regex in slashes:
    /// /pattern/ or /pattern/i
    #[arg(long)]
    pub content: Option<String>,

    /// Comma-separated types to keep: text,media,image,video,audio,voice,file,link
    #[arg(long)]
    pub r#type: Option<String>,

    /// Only messages after this date (YYYY-MM-DD).
    #[arg(long)]
    pub after_date: Option<String>,

    /// Only messages before this date (YYYY-MM-DD).
    #[arg(long)]
    pub before_date: Option<String>,

    /// Also delete pinned messages (off by default).
    #[arg(long)]
    pub include_pinned: bool,

    /// Run the local web panel at http://127.0.0.1:8787 instead of the TUI.
    #[arg(long)]
    pub web: bool,

    /// Port for the web panel.
    #[arg(long, default_value_t = 8787)]
    pub port: u16,

    /// Plain non-interactive run (no TUI).
    #[arg(long)]
    pub no_tui: bool,

    /// Start a real deletion instead of a dry run (headless only).
    #[arg(long)]
    pub execute: bool,

    /// Channels deleted in parallel.
    #[arg(long, default_value_t = 4)]
    pub workers: usize,

    /// Base seconds between deletes within one channel.
    #[arg(long, default_value_t = 1.1)]
    pub delay: f64,

    /// +/- jitter fraction on the delay.
    #[arg(long, default_value_t = 0.4)]
    pub jitter: f64,

    /// Write the end-of-run report to this path.
    #[arg(long)]
    pub report: Option<PathBuf>,
}

/// Run a purge. `token` is `--token` or DISCORD_TOKEN. In agent mode nothing
/// is printed and the run is always headless; the summary is returned instead.
pub async fn run(args: PurgeArgs, token: Option<String>, agent: bool) -> anyhow::Result<Value> {
    let settings = EngineConfig::new(args.workers, args.delay, args.jitter)?;
    anyhow::ensure!(
        args.package.is_none() || (args.guild.is_none() && args.channel.is_none()),
        "You combined a package with live search. Use --package, or use --guild and/or --channel."
    );
    let filter = Filter::default().with_inputs(
        args.content.as_deref(),
        args.r#type.as_deref(),
        args.after_date.as_deref(),
        args.before_date.as_deref(),
    )?;
    if agent && args.web {
        anyhow::bail!(crate::output::Invalid(
            "You used --web in agent mode. Agent mode runs headless: remove --web, and add --execute only when the user asked for deletion.".into()
        ));
    }
    let no_tui = args.no_tui || agent;

    anyhow::ensure!(
        !(args.web && no_tui),
        "You combined --web and --no-tui. Use --web for the panel, or --no-tui for a plain run."
    );
    anyhow::ensure!(
        no_tui || !args.execute,
        "You used --execute without --no-tui. --execute applies only to a plain run. Add --no-tui, or remove --execute and confirm the deletion in the terminal UI or web panel."
    );
    anyhow::ensure!(
        no_tui || args.report.is_none(),
        "You used --report without --no-tui. --report applies only to a plain run. Add --no-tui, or remove --report to save the report in the state directory."
    );
    if args.execute && api::read_only() {
        return Err(api::ReadOnlyRefused {
            method: "DELETE".into(),
            path: "/channels/{channel}/messages/{message}".into(),
        }
        .into());
    }

    // Prepare one launch identity before online frontends start. Offline package
    // previews keep their no-network, no-state behavior.
    if args.web || args.package.is_none() || args.execute {
        discord_toolkit_core::identity::initialize().await?;
    }

    let token_store = if args.no_save_token {
        resume::TokenStore::Read
    } else {
        resume::TokenStore::ReadWrite
    };
    let cli_token = token.filter(|t| !t.trim().is_empty());

    if !no_tui {
        // The front ends read the saved token when they need it, so a token
        // that another front end saves while this one runs is used too.
        let options = Options {
            token: cli_token,
            token_store,
            package: args.package.clone(),
            guild: args.guild.clone(),
            channel: args.channel.clone(),
            filter,
            settings,
            include_pinned: args.include_pinned,
        };
        if args.web {
            discord_toolkit_web::serve(options, args.port).await?;
        } else {
            discord_toolkit_tui::run(options).await?;
        }
        return Ok(Value::Null);
    }

    // Print only for people; an agent reads the returned summary.
    macro_rules! say {
        ($($arg:tt)*) => { if !agent { println!($($arg)*); } };
    }

    // Headless: an explicit --token or DISCORD_TOKEN wins over the saved token.
    let token = cli_token.or_else(|| token_store.load());
    // Save the token once Discord accepts it, so the TUI and web panel use it.
    // A failed save only warns: it must not stop a preview or a run.
    let remember = |token: &Option<String>| match token.as_deref().map(|t| token_store.remember(t))
    {
        Some(Ok(true)) => say!(
            "Token saved to {}. The TUI and web panel use it too.",
            resume::token_path().display()
        ),
        Some(Err(e)) => eprintln!("warning: {e}"),
        _ => {}
    };

    // A dry-run preview of a package works with no token (nothing is
    // deleted and no account is needed). A real run, or any live search, needs
    // one.
    if token.is_none() && (args.execute || args.package.is_none()) {
        anyhow::bail!(crate::output::NoToken(
            "no token. Pass --token <token> or set DISCORD_TOKEN. A token-free run is allowed only for a --package dry run (no --execute).".into()
        ));
    }
    let client =
        DiscordClient::new(token.clone().unwrap_or_default())?.include_pinned(args.include_pinned);
    let source = Source::from_inputs(
        args.package.clone(),
        args.guild.clone(),
        args.channel.clone(),
        args.include_pinned,
    )?;

    let preview = prepare(&client, &source, &filter).await?;
    if matches!(source, Source::Search(_)) {
        remember(&token);
    }
    say!(
        "Matched {} message(s) across {} channel(s).",
        preview.total(),
        preview.jobs.len()
    );
    for job in preview.jobs.iter().take(50) {
        say!("  {:<40} {}", job.label, job.items.len());
    }
    if preview.jobs.len() > 50 {
        say!("  … and {} more channel(s)", preview.jobs.len() - 50);
    }
    if !preview.complete {
        say!("{}", discord_toolkit_core::search::INCOMPLETE_NOTICE);
    }
    let mut summary = json!({
        "dry_run": !args.execute,
        "account": preview.account_label,
        "matched": preview.total(),
        "complete": preview.complete,
        "channels": preview.jobs.iter().map(|job| json!({
            "channel_id": job.channel_id,
            "label": job.label,
            "count": job.items.len(),
        })).collect::<Vec<_>>(),
    });

    if !args.execute {
        say!("\nDry run: nothing was deleted. Re-run with --execute to delete.");
        return Ok(summary);
    }
    if preview.total() == 0 {
        say!("Nothing to delete.");
        return Ok(summary);
    }

    let run = preview.confirm(&client).await?;
    remember(&token);
    if run.already_done > 0 {
        say!(
            "Skipping {} already-deleted message(s) from the resume log.",
            run.already_done
        );
    }
    say!("Deleting {} message(s)…", run.total);
    summary["already_done"] = run.already_done.into();

    let handle = run.start(settings, client, args.report.clone())?;
    let stats = handle.controls.stats().clone();
    let controls = handle.controls;
    let signal = tokio::spawn(async move {
        match tokio::signal::ctrl_c().await {
            Ok(()) => controls.stop(),
            Err(error) => eprintln!("warning: Ctrl-C cannot stop this run: {error}."),
        }
    });

    let printer = tokio::spawn({
        let stats = stats.clone();
        async move {
            use std::io::Write;
            if agent {
                return;
            }
            loop {
                tokio::time::sleep(Duration::from_secs(1)).await;
                let snapshot = stats.snapshot();
                let mut stderr = std::io::stderr();
                // A closed pipe ends only the progress line. It must not stop the deletion run.
                let written = write!(
                    stderr,
                    "\r  {}/{}  deleted {}  skipped {}  deferred {}  failed {}  {:.2}/s   ",
                    snapshot.processed,
                    snapshot.total,
                    snapshot.deleted,
                    snapshot.skipped,
                    snapshot.deferred,
                    snapshot.failed,
                    snapshot.rate
                )
                .and_then(|()| stderr.flush());
                if written.is_err() || snapshot.phase.is_finished() {
                    break;
                }
            }
        }
    });

    // The task writes the report before it ends, so a closed pipe that stops
    // the printing below cannot lose the report.
    let report = handle.task.await??;
    printer.abort();
    signal.abort();

    let snap = stats.snapshot();
    if !agent {
        eprintln!();
    }
    say!(
        "{}. deleted {} | skipped {} | deferred {} | failed {} in {}.",
        snap.phase.label(),
        snap.deleted,
        snap.skipped,
        snap.deferred,
        snap.failed,
        format_duration(snap.elapsed)
    );
    if let Some(notice) = snap.limit_notice() {
        say!("{notice}");
    }
    say!("Report: {}", report.display());
    anyhow::ensure!(
        snap.complete(),
        "Deletion did not complete. Read the report at {} and retry the remaining messages after you correct the error.",
        report.display()
    );
    summary["phase"] = snap.phase.label().into();
    summary["deleted"] = snap.deleted.into();
    summary["skipped"] = snap.skipped.into();
    summary["deferred"] = snap.deferred.into();
    summary["failed"] = snap.failed.into();
    summary["report"] = report.display().to_string().into();
    Ok(summary)
}
