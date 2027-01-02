# discord-toolkit

[![CI](https://github.com/racetozero/discord-toolkit/actions/workflows/ci.yml/badge.svg)](https://github.com/racetozero/discord-toolkit/actions/workflows/ci.yml)
[![Release](https://img.shields.io/github/v/release/racetozero/discord-toolkit?sort=semver)](https://github.com/racetozero/discord-toolkit/releases/latest)
[![Downloads](https://img.shields.io/github/downloads/racetozero/discord-toolkit/total)](https://github.com/racetozero/discord-toolkit/releases)
[![Homebrew](<https://img.shields.io/badge/dynamic/regex?url=https%3A%2F%2Fraw.githubusercontent.com%2Fracetozero%2Fhomebrew-tap%2Fmain%2FFormula%2Fdiscord-toolkit.rb&search=version%20%22(%5B%5E%22%5D%2B)%22&replace=v%241&label=Homebrew&logo=homebrew>)](https://github.com/racetozero/homebrew-tap/blob/main/Formula/discord-toolkit.rb)
[![Rust](https://img.shields.io/badge/Rust-stable-orange?logo=rust)](https://github.com/racetozero/discord-toolkit/blob/main/rust-toolchain.toml)
[![Platforms](https://img.shields.io/badge/platforms-Linux%20%7C%20macOS%20%7C%20Windows-informational)](#install)
[![unsafe forbidden](https://img.shields.io/badge/unsafe-forbidden-success)](https://github.com/rust-secure-code/safety-dance)
[![Agent mode](https://img.shields.io/badge/agents-JSON%20envelope-informational)](#agent-mode)
[![License: MIT](https://img.shields.io/badge/License-MIT-blue)](LICENSE)

<img width="1822" height="1180" alt="image" src="https://github.com/user-attachments/assets/c52c9439-7dc4-4edc-83ca-8add8e06b829" />

Use your Discord account from the shell, and delete your own messages safely
and at a pace Discord accepts.

discord-toolkit installs two commands:

- `discord` reads, sends, searches, and exports messages, with an agent mode
  for AI agents and a read-only mode. See
  [The `discord` command](#the-discord-command).
- `discord-purge` deletes your own messages, with a terminal UI, a local web
  panel, and a plain command for scripts. Every run starts as a preview.
  Nothing is deleted until you review the exact scope and confirm it.
  `discord purge` is the same tool.

The project was named discord-purge up to 0.0.5. The old GitHub address
redirects here, and the `discord-purge` command keeps its flags and output.

> [!CAUTION]
> Automation of a user account is against Discord's Terms of Service, and
> Discord can restrict or ban the account. Several steps are built into the app
> to make a run safer than with similar tools. These steps lower the risk. They
> do not remove it.

> [!WARNING]
> Deleted messages cannot be restored.

## Why discord-purge

`discord-purge` (and `discord purge`) is the deletion tool:

- **See before you delete.** Each run starts with a preview of the scope and
  the number of matched messages.
- **Delete only your messages.** The app never deletes another user's message,
  also when your account can moderate the channel.
- **Select exactly what you want.** Pick servers, channels, and DMs. Then filter
  by text, type, or date, or mark single messages.
- **Work offline first.** Preview your Discord data package with no token and
  no network access.
- **Continue after a stop.** The next run starts where the last one stopped.
- **Keep your data local.** The web panel runs only on your computer, and the
  app collects no telemetry.

## Install

macOS and Linux:

```bash
curl -LsSf https://raw.githubusercontent.com/racetozero/discord-toolkit/main/install.sh | sh
```

Windows, including ARM64:

```powershell
powershell -ExecutionPolicy ByPass -c "irm https://raw.githubusercontent.com/racetozero/discord-toolkit/main/install.ps1 | iex"
```

The installer selects the correct release, verifies its SHA-256 checksum, and
installs `discord-purge` and `discord` in `~/.local/bin`. Open a new terminal
after installation.

On Linux, the Discord desktop app can also install a `discord` command (often
in `/usr/bin`). `~/.local/bin` usually comes first in `PATH`, so `discord` then
runs this tool. Start the desktop app from its menu entry, or with its full
path.

Update later with:

```bash
discord-purge update   # or: discord update
```

The update replaces both commands. On 0.0.4 or older, `discord-purge update`
updates only `discord-purge`; run the installer again to get `discord` too.

The installers read `DISCORD_TOOLKIT_VERSION`, `DISCORD_TOOLKIT_TARGET`, and
`DISCORD_TOOLKIT_INSTALL_DIR` (the older `DISCORD_PURGE_*` names still work).

Homebrew on macOS and Linux:

```bash
brew install racetozero/tap/discord-toolkit
```

Homebrew owns this copy, so update it with
`brew upgrade racetozero/tap/discord-toolkit` instead of `discord update`. The
formula was named `discord-purge` up to 0.0.5, and Homebrew follows the rename.

## Start in two commands

Preview your data package. This needs no token, and it deletes nothing:

```bash
discord-purge --package package.zip --no-tui
```

Open the terminal UI. It shows your servers and DMs, or asks for a source if it
does not have one yet:

```bash
discord-purge
```

Prefer a browser? Add `--web` to start the web version. A package is optional:

```bash
discord-purge --web
discord-purge --web --package package.zip
```

Both versions use the same layout: **Where** (servers, channels, and DMs),
**Messages** (the open channel), and **Plan** (your selection, preview, and
progress).

## Sign in

To delete messages, the app needs your Discord account token. Save it once:

```bash
discord-purge login
```

The command shows how to find the token. The app checks the token before it
saves it, and all three interfaces use the saved token. Remove it with
`discord-purge login --forget`.

You can also paste the token in the terminal UI or the web panel, or set
`DISCORD_TOKEN`. Treat the token as a password.

## Choose your messages

| Source       | Command                               | Best for                               |
| ------------ | ------------------------------------- | -------------------------------------- |
| Data package | `discord-purge --package package.zip` | Your full history and offline previews |
| One server   | `discord-purge --guild SERVER_ID`     | A server, with no package              |
| One DM       | `discord-purge --channel CHANNEL_ID`  | A DM or group DM, with no package      |

Request your data package in Discord under **Settings → Data & Privacy**. A
package does not include messages sent after the export.

Filter any source:

```bash
discord-purge --package package.zip \
  --content '/example/i' --type text,image --after-date 2025-01-01
```

| Filter                          | Keeps                                                                  |
| ------------------------------- | ---------------------------------------------------------------------- |
| `--content TEXT`                | Messages that contain the text. Case is ignored.                       |
| `--content /pattern/`           | Messages that match a regular expression. Add `i` to ignore case.      |
| `--type LIST`                   | Comma-separated types: `text,media,image,video,audio,voice,file,link`. |
| `--after-date`, `--before-date` | Messages in a `YYYY-MM-DD` range.                                      |
| `--include-pinned`              | Pinned messages too. They are kept by default.                         |

The terminal UI and the web panel also let you:

- Select any mix of servers, channels, and DMs.
- Delete all messages, messages older or newer than one message, or single
  marked messages.
- Paste a Discord link or a DM channel ID to reach a closed DM.

## Delete after review

| Key                         | Action in the terminal UI                           |
| --------------------------- | --------------------------------------------------- |
| Tab                         | Go between Where and Messages                       |
| Up/Down, `j`/`k`, PgUp/PgDn | Move. Below the last message, load older messages.  |
| Space                       | Select a server, channel, or DM; mark a message     |
| Right or Enter / Left       | Expand a server or open a channel / go back         |
| `/`                         | Find by name, from either pane                      |
| `o` / `n` / `c`             | Older than / newer than this message / clear range  |
| `l`                         | Paste a Discord link or DM channel ID               |
| `f` / `s` / `r`             | Filters and speed / token or package / reload lists |
| `p`                         | Preview the exact messages                          |
| `d`, then `y`               | Open the confirmation, then delete                  |
| `:` or Ctrl-K               | Command palette: find any action by name            |
| Esc                         | Cancel a preview, close an error, or go back        |
| Space / `s`                 | Pause or continue / stop, during a run              |
| `?` / `q`                   | All keys / quit                                     |

Text fields accept Left/Right, Home/End, Ctrl-W (delete a word), and Ctrl-U
(delete to the start). A package path that you drop from a file manager loses
its quotes and escapes. The Plan line shows the selection as one sentence and
the preview count beside it. On a narrow terminal, the app shows one pane at a
time, and Tab goes between them. Colors follow your terminal theme, and
`NO_COLOR` turns them off.

The web panel has the same selections, preview, confirmation, pause, and stop.
A run deletes only the messages in the preview you confirmed. If you change the
selection, the app asks for a new preview.

For scripts, a plain command deletes only with `--execute`:

```bash
DISCORD_TOKEN=... discord-purge --package package.zip --no-tui --execute
```

Ctrl-C stops the run and writes its report. Use `--report PATH` to save the
report. `--execute` and `--report` work only with `--no-tui`.

A run ends with these counts:

| Count      | Meaning                                                         |
| ---------- | --------------------------------------------------------------- |
| `deleted`  | The message is gone.                                            |
| `skipped`  | No retry can delete it: a system message or a message you keep. |
| `deferred` | A later run can delete it: access was lost or limits continued. |
| `failed`   | Discord returned an error. Read the report, then retry.         |

The command exits with an error when you stop the run, when the run fails, or
when `deferred` or `failed` messages remain.

## Speed and saved progress

Deleting takes time, because Discord's limits control the speed. The defaults
suit most runs:

| Option      | Range     | Default | Effect                                     |
| ----------- | --------- | ------: | ------------------------------------------ |
| `--workers` | 1 to 16   |       4 | Channels deleted at the same time.         |
| `--delay`   | 0 to 3600 |     1.1 | Base seconds between deletes in a channel. |
| `--jitter`  | 0 to 1    |     0.4 | Random change to the delay, as a fraction. |

The app saves completed messages for each account, so you can stop at any time
and continue later. Set `DISCORD_PURGE_STATE_DIR` to keep progress and reports
in a different folder.

## The `discord` command

`discord` uses your account from the shell with the same token, headers, and
rate limits as `discord-purge`. Sign in once with `discord auth login` (or
`discord-purge login`); both commands share the saved token.

```bash
discord auth status                          # the signed-in account
discord guild list                           # your servers
discord guild channels 81384788765712384     # a server's channels
discord dm list                              # your DMs
discord message list 222 --limit 200         # a channel's history, newest first
discord message send 222 --content "hi" --file photo.png
discord message edit 222 333 --content "hello"
discord message react 222 333 👍
discord message delete 222 333 --yes         # deleting or leaving needs --yes
discord api get /users/@me/relationships     # any other API request
```

Run `discord --help` and `discord <command> --help` for every command.

### Search

`discord search` sends the filters of Discord's search box. Search a server
(`--guild`, optionally narrowed with `--in CHANNEL`) or one channel or DM
(`--channel`):

```bash
discord search --guild 81384788765712384 --from me --has image --after 2025-01-01
discord search --channel 222 --content invoice --has=-link --sort oldest --all
discord search --guild 81384788765712384 --link-hostname github.com --match '/v\d+\.\d+/'
```

| Filter | Discord search |
| ------ | -------------- |
| `--content WORDS` | the words |
| `--from USER\|me`, `--author-type user\|bot\|webhook` | `from:` |
| `--mentions USER\|me`, `--mentions-role ID`, `--mention-everyone` | `mentions:` |
| `--has link\|embed\|file\|image\|video\|sound\|sticker\|poll\|snapshot` | `has:` (`--has=-link` excludes) |
| `--in CHANNEL` | `in:` |
| `--pinned`, `--not-pinned` | `pinned:` |
| `--before`, `--after`, `--during` | `before:`, `after:`, `during:` |
| `--link-hostname`, `--embed-type`, `--embed-provider` | links and embeds |
| `--attachment-filename`, `--attachment-extension` | file names |
| `--replied-to-user`, `--replied-to-message` | replies |
| `--sort newest\|oldest\|relevance` | sort order |

`--match` (text or `/regex/i`) and `--type` filter the results again on your
computer, for what Discord search cannot do.

### Export

`discord export` saves messages to a folder, and optionally their files:

```bash
discord export --channel 222 --out ./dm-222 --download images
discord export --guild 81384788765712384 --out ./server --as csv
discord export --guild 81384788765712384 --from me --has file --out ./my-files --download attachments
```

With a search filter, export uses Discord search. Without one, it reads the full
history of the channels (for `--guild`, of every text channel you can read). It
writes `messages.ndjson` (or `.json`, `.csv`) and puts files in
`files/<channel>/`. File downloads go to Discord's file servers without your
token. Run the same export again to fetch files that failed.

Add `--context N` (up to 49) to also save the N messages before and after each
match, from every author, to `context.ndjson`. Each message there has `hit`
(true for a match) and `context_of` (the matches it surrounds). With
`--download`, their files are saved too. `discord search --context N` prints
the same rows. Context needs a search filter, and costs about one request per
match; matches that sit close together share one request.

```bash
discord export --guild 81384788765712384 --from 1234 --content release --context 10 --out ./dump
```

### Agent mode

Add `--agent` (or set `DISCORD_AGENT=1`) for programs and AI agents. Each
command prints exactly one line of JSON and never asks a question:

```bash
$ discord --agent guild list
{"command":"guild list","data":[{"id":"81384788765712384","name":"Discord API"}],"meta":{"count":1},"ok":true}
$ discord --agent message delete 222 333
{"command":"message delete","error":{"code":"confirmation_required","message":"..."},"ok":false}
```

Error codes are `auth`, `api`, `invalid`, `unknown`, `read_only`,
`confirmation_required`, and `internal`. Exit codes are 0 (ok), 1 (Discord API
error), 2 (auth), 3 (invalid input, read-only refusal, or no confirmation),
4 (unknown command), and 5 (other). `discord purge --agent` always runs
headless, as a dry run unless you add `--execute`.

`discord skill` prints a guide for agents; `discord skill --install` writes it
to `.claude/skills/discord/SKILL.md`. Skill installers also find it in this
repository at `.agents/skills/discord`.

### Read-only mode

Add `--read-only` (or set `DISCORD_READ_ONLY=1`) to refuse every request that
would change data on Discord: send, edit, delete, react, pin, leave, and purge.
The refusal happens before the request is sent. Reading, searching, and
exporting work as usual. `discord-purge`, its terminal UI, and its web panel
also obey `DISCORD_READ_ONLY=1`.

## Limits

- Your network must allow UDP, because the app connects over HTTP/3.
- "All listed DMs" means the DMs that Discord returns. A data package can
  include closed DMs.
- A server search includes only the thread messages that Discord search can
  find.
- A package preview count is a maximum, because a package cannot show the
  current pin status or access. The app checks each message before it deletes it.
- The app deletes messages only. It does not remove your reactions.

## Performance

Package previews stay fast and use little memory, also for a long history:

| Preview          | Messages | Time     | Peak memory |
| ---------------- | -------: | -------: | ----------: |
| JSON, all        |  100,000 |  25.2 ms |    13.3 MiB |
| JSON, all        |  200,000 |  42.5 ms |    16.4 MiB |
| JSON, image only |  200,000 |  44.3 ms |    15.0 MiB |
| ZIP, all         |  200,000 |  61.5 ms |    14.7 MiB |

`discord-purge` is a 5.57 MiB executable and `discord` is 5.90 MiB. The
macOS ARM64 archive with both is 6.00 MiB. Release binaries use
profile-guided optimization, except on Windows ARM64, where Rust has no
profiling runtime.

These results use the macOS ARM64 release binary on an Apple M4 with macOS
27.0.1. Each package has one channel, and the 200,000-message JSON file is
25.7 MiB. Times are the median of 31 runs, and memory is the median of 9 runs.
Network latency and Discord's limits control the speed of real deletion.

## Development

Use Rust stable, [cargo-nextest](https://nexte.st), [just](https://just.systems),
and [uv](https://docs.astral.sh/uv/):

```bash
just test           # Rust and documentation tests
just check          # All CI checks
just release-test   # Installer and archive tests
just release-build  # Native PGO build and archive in target/distrib
just pgo-test       # PGO helper tests
just pgo-build      # PGO build, with an optional target
just pgo-bench      # Compare standard and PGO builds
```

The tests use local servers and invented data. They never send a delete request
to Discord.

## Release

1. Set `[workspace.package].version` in `Cargo.toml`.
2. Add release notes to `CHANGELOG.md`.
3. Run `cargo check` to update `Cargo.lock`.
4. Run `just check`.
5. Commit the version, lock file, and changelog on `main`.
6. Push a matching tag: `git tag v0.0.1 && git push origin v0.0.1`.

The release workflow publishes the GitHub release only after all eight macOS,
Linux, and Windows targets succeed. It then updates the Homebrew formula.

## License

MIT.
