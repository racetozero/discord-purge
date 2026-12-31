# Changelog

## Unreleased

## 0.0.6 - 2026-12-31

### Changed

- The project is now discord-toolkit (`racetozero/discord-toolkit`). The
  commands keep their names (`discord`, `discord-purge`), and the saved token,
  progress, and `DISCORD_PURGE_STATE_DIR` stay as they were.
- Release archives are `discord-toolkit-<target>`, the Homebrew formula is
  `discord-toolkit` (renamed from `discord-purge`), and the installers read
  `DISCORD_TOOLKIT_*` variables. The old `DISCORD_PURGE_*` installer variables
  still work.

### Added

- `--context N` on `discord search` and `discord export` adds the N messages
  before and after each match, from every author. Export writes them to
  `context.ndjson` (or `.json`, `.csv`) and downloads their files with
  `--download`. CSV files gain `hit` and `context_of` columns.

## 0.0.5 - 2026-12-31

### Added

- The `discord` command uses your account from the shell: `auth`, `user`,
  `guild`, `channel`, `dm`, and `message` commands read, create, change, and
  delete, and `discord api` sends any other API request.
- `discord search` sends every filter of Discord's search (words, author,
  mentions, has, channel, pinned, dates, links, embeds, file names, replies,
  sort), plus local regex and type filters.
- `discord export` saves search results or full channel and server history as
  NDJSON, JSON, or CSV, and can download images or all attachments.
- `discord purge` is the full `discord-purge`, with its terminal UI and web
  panel. `discord-purge` keeps its flags and output.
- Agent mode (`--agent`, `DISCORD_AGENT=1`) prints one JSON envelope per command
  with fixed error codes and exit codes, and `discord skill` prints a guide for
  agents.
- Read-only mode (`--read-only`, `DISCORD_READ_ONLY=1`) refuses every request
  that would change data on Discord, in every command and interface.
- Releases, installers, and Homebrew install both commands, and `update`
  replaces both.

## 0.0.4 - 2026-11-17

### Changed

- The terminal UI has a new design. The Plan is one sentence with the preview
  count beside it, and errors and notices have their own status line. Messages
  that a run deletes have a red mark and stay readable. Messages from other
  users are dim, and the history has day headers.
- The terminal UI works from 40 columns and 12 rows. A narrow terminal shows
  one pane at a time.
- Filters and the source form open beside Where and check the input as you
  type. With no source, the app shows a welcome screen.
- The run screen shows a rate chart and a progress bar for each channel. A
  finished run shows a summary of the four counts and the report path.
- Colors use the terminal theme, and `NO_COLOR` turns them off.

### Added

- A command palette (`:` or Ctrl-K) finds any action by name.
- `j` and `k` move like Down and Up.
- Text fields have a cursor, and accept Ctrl-W and Ctrl-U.

## 0.0.3 - 2026-11-14

### Fixed

- A large `messages.json` file no longer fails with "the message array is
  incomplete" when a read of the file ends just after a comma.

### Changed

- Package previews use about 25% less CPU time. A preview of selected channels
  reads only the message files of those channels.
- The ZIP reader now supports only the deflate and stored methods that Discord
  data packages use. This removes 35 crates from the build, including the bzip2
  and xz C libraries.

## 0.0.2 - 2026-11-06

### Added

- A run now shows when it is paused and when it is stopping, in the terminal UI
  and in the web panel. A web page that you reload during a pause still shows
  the pause.
- A new `deferred` count shows messages that a later run can delete, for example
  after you get access to a channel again. `skipped` now counts only messages
  that no retry can delete.
- A preview now tells you when Discord's search stopped early, because its count
  can then be too low.
- You can retry a channel history that did not load.
- Run screens and reports now tell you when repeated shared or global rate limits
  limited a run to one request at a time.

### Changed

- A plain `--execute` run now exits with an error when messages remain to retry.
- Reports and screens now separate a stop that you asked for from a failure, and
  they give the reason for the failure.
- `--execute` or `--report` without `--no-tui` is now an error. So is `--web` with
  `--no-tui`. Before this change, the app ignored these options.

### Fixed

- The web panel no longer stays on the confirmation when a run ends immediately.
- Enter in the web panel's token field no longer clears the selection during a
  run.
- After Discord rejects a token, the next delete asks for a new token.
- All requests for one token now share one rate-limit state. Before this change,
  each browse action kept its own state.
- A finished preview no longer closes a form that you opened in the terminal UI.
- If the selection changes during the start check, the terminal UI starts no
  run and tells you to preview again.
- In the terminal UI's delete form, a pasted token now always goes to the token
  field.

## 0.0.1 - 2026-11-05

The first public release.

### Added

- Delete your own Discord messages from a terminal UI, a local web panel
  (`--web`), or a plain command for scripts.
- Preview every run first. Nothing is deleted until you review the exact scope
  and confirm it. A plain command deletes only with `--execute`.
- Read your Discord data package as a ZIP file or a folder, or search one server
  or DM live. Package previews need no token and no network access.
- Select any mix of servers, channels, and DMs. Delete all messages, messages
  older or newer than one message, or single marked messages.
- Filter by text, regular expression, type, and date. Pinned messages are kept
  by default.
- Save your token once with `discord-purge login` and use it in all three
  interfaces.
- Pause, stop, and continue a run. Completed messages are saved for each
  account, so the next run starts where the last one stopped.
- Install on macOS, Linux, and Windows with one command, or with Homebrew. The
  installers verify the SHA-256 checksum of each release.
- Update to the latest release with `discord-purge update`. It verifies the
  SHA-256 checksum of the release before it replaces the executable.
- Release binaries for x64 and ARM64 on macOS, Linux (glibc and musl), and
  Windows. All binaries use profile-guided optimization except on Windows ARM64.
