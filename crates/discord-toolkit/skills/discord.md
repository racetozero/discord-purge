---
name: discord
description: Use the `discord` CLI to read and change a Discord user account from the shell with the user's own token. Use it to list servers, channels, and DMs, to read, send, edit, react to, pin, and delete messages, to search messages with Discord's search filters, to export messages and attachments to files, and to preview or run a purge of the user's own messages.
---

# discord

Always add `--agent` (or set `DISCORD_AGENT=1`). Add `--read-only` (or `DISCORD_READ_ONLY=1`) unless the user asked for a change: it refuses every request that would change data on Discord, before it is sent.

## Output

With `--agent`, every command prints one JSON line on stdout and never prompts:

```json
{"ok":true,"command":"message list","data":[...],"meta":{"count":50}}
{"ok":false,"command":"channel get","error":{"code":"api","message":"...","status":403,"discord_code":50001}}
```

- `error.code` is one of `auth`, `api`, `invalid`, `unknown`, `read_only`, `confirmation_required`, `internal`.
- Exit codes: 0 ok, 1 Discord API error, 2 auth, 3 invalid input or read-only refusal or missing confirmation, 4 unknown command, 5 other.
- `--select id,author.username,content` keeps only those fields. Messages print in a lean form; `--raw` returns Discord's full objects.

## Errors

- `auth`: there is no token, or Discord rejected it. Ask the user to run `discord auth login` or to set `DISCORD_TOKEN`. Never ask the user to paste the token into the chat.
- `confirmation_required`: the command deletes or leaves something. Run it again with `--yes` only if the user asked for that change.
- `read_only`: read-only mode refused a change. Do not retry without read-only mode unless the user asked for the change.
- `api` with `status` 429 and `retry_after`: wait that many seconds before you retry.

## Commands

IDs are Discord's decimal IDs (snowflakes). `me` works in `--from` and `--mentions`.

- `discord auth status` shows the signed-in account.
- `discord user me`, `discord user get ID`, `discord user profile ID`.
- `discord guild list`, `guild get ID`, `guild channels ID`, `guild roles ID`, `guild leave ID --yes`.
- `discord dm list`, `discord dm open USER_ID` (returns the DM channel).
- `discord channel get ID`, `channel create --guild ID --name NAME [--type text|voice|category|announcement|stage|forum] [--topic T] [--parent ID]`, `channel edit ID [--name] [--topic] [--nsfw true|false] [--slowmode SECONDS]`, `channel delete ID --yes`, `channel threads ID`, `channel thread-create ID --name NAME [--message ID]`.
- `discord message list CHANNEL [--limit N] [--before ID | --after ID | --around ID]` (newest first; N above 100 reads more pages).
- `discord message get CHANNEL ID`.
- `discord message send CHANNEL --content TEXT [--reply-to ID] [--file PATH]... [--silent]`. Use `--content-file FILE` (or `-` for stdin) for long text.
- `discord message edit CHANNEL ID --content TEXT`, `message delete CHANNEL ID --yes`.
- `discord message pin|unpin CHANNEL ID`, `message pins CHANNEL`.
- `discord message react|unreact CHANNEL ID EMOJI` (Unicode, or custom as `name:id`), `message reactions CHANNEL ID EMOJI`.

## Search

`discord search (--guild ID [--in CHANNEL]... | --channel ID) [filters] [--limit N | --all]`

Filters (repeat list flags; prefix `-` to exclude where shown):

- `--content WORDS`, `--from USER|me`, `--author-type user|bot|webhook|-bot`, `--mentions USER|me`, `--mentions-role ID`, `--mention-everyone`.
- `--has link|embed|file|image|video|sound|sticker|poll|snapshot` (exclude with `--has=-link`).
- `--pinned` or `--not-pinned`.
- `--before`, `--after` (a date `2025-01-31`, a time `2025-01-31T18:00:00Z`, or a message ID), `--during 2025-01-31`.
- `--link-hostname HOST`, `--embed-type image|video|gif|sound|article`, `--embed-provider NAME`, `--attachment-filename NAME`, `--attachment-extension EXT`.
- `--replied-to-user ID`, `--replied-to-message ID`, `--sort newest|oldest|relevance`, `--no-nsfw`.
- Local filters after Discord answers: `--match TEXT` or `--match '/regex/i'`, `--type text,image,video,audio,voice,file,link`.

`meta.total_results` is Discord's estimate. Discord serves 25 results a page, about one page a second, so prefer `--limit` to `--all`.

## Export

`discord export (--guild ID | --channel ID...) --out DIR [filters] [--as ndjson|json|csv] [--download none|images|attachments] [--limit N]`

With any Discord filter, export uses search; without one it reads full history (for `--guild`, every text channel the account can read). It writes `DIR/messages.ndjson` (Discord's full objects plus a `url` jump link) and files to `DIR/files/CHANNEL/`. A second run into the same folder keeps files that are already saved.

Add `--context N` (0 to 49) to `export` or `search` for the N messages before and after each match, from every author. Export writes them to `DIR/context.ndjson`; each message has `hit` (true for a match) and `context_of` (the IDs of the matches it surrounds). It needs a search filter and sends about one request per match.

## Purge (delete the user's own messages)

`discord purge` deletes only the token owner's own messages. In agent mode it always runs headless and defaults to a dry run:

- Preview: `discord --agent purge --guild ID [--channel ID] [--content TEXT|/regex/] [--type ...] [--after-date YYYY-MM-DD] [--before-date YYYY-MM-DD]`, or `--package PATH` for a Discord data package (no token needed).
- Delete: add `--execute` only when the user explicitly asked to delete. It can take hours; progress is saved and a rerun resumes.

## Anything else

`discord api get|post|put|patch|delete PATH [-q key=value]... [--json BODY|@FILE|-]` sends any request to Discord's API (`PATH` such as `/users/@me/relationships`). `delete` needs `--yes`.

Automating a user account breaks Discord's Terms of Service and can get the account banned. Keep request volume low and do only what the user asked.
