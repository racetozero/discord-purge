//! The `discord` and `discord-purge` binaries, run as a user or an agent runs
//! them, against a local server that records every request.
use axum::{
    Json, Router,
    body::{Bytes, to_bytes},
    extract::{Request, State},
    http::StatusCode,
    response::{IntoResponse, Response},
};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

/// One request that the mock received.
#[derive(Debug, Clone)]
struct Seen {
    method: String,
    path: String,
    query: Vec<(String, String)>,
    headers: axum::http::HeaderMap,
    body: Bytes,
}

impl Seen {
    fn json(&self) -> Value {
        serde_json::from_slice(&self.body).unwrap_or(Value::Null)
    }
    fn param(&self, key: &str) -> Vec<&str> {
        self.query
            .iter()
            .filter(|(k, _)| k == key)
            .map(|(_, v)| v.as_str())
            .collect()
    }
}

type Handler = dyn Fn(&Seen) -> Response + Send + Sync;
type Log = Arc<Mutex<Vec<Seen>>>;

struct Mock {
    base: String,
    seen: Log,
    _server: tokio::task::JoinHandle<()>,
}

impl Mock {
    async fn start(handler: impl Fn(&Seen) -> Response + Send + Sync + 'static) -> Self {
        async fn record(
            State((seen, handler)): State<(Log, Arc<Handler>)>,
            request: Request,
        ) -> Response {
            let (parts, body) = request.into_parts();
            let request = Seen {
                method: parts.method.to_string(),
                path: parts.uri.path().to_string(),
                query: url_pairs(parts.uri.query().unwrap_or_default()),
                headers: parts.headers,
                body: to_bytes(body, 1 << 24).await.unwrap(),
            };
            let response = handler(&request);
            seen.lock().unwrap().push(request);
            response
        }
        let seen = Arc::new(Mutex::new(Vec::new()));
        let handler: Arc<Handler> = Arc::new(handler);
        let app = Router::new()
            .fallback(record)
            .with_state((seen.clone(), handler));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        Self {
            base,
            seen,
            _server: server,
        }
    }

    fn seen(&self) -> Vec<Seen> {
        self.seen.lock().unwrap().clone()
    }

    fn writes(&self) -> Vec<Seen> {
        self.seen()
            .into_iter()
            .filter(|s| s.method != "GET")
            .collect()
    }
}

fn url_pairs(query: &str) -> Vec<(String, String)> {
    reqwest::Url::parse(&format!("http://local/?{query}"))
        .unwrap()
        .query_pairs()
        .map(|(key, value)| (key.into_owned(), value.into_owned()))
        .collect()
}

fn ok(value: Value) -> Response {
    Json(value).into_response()
}

fn me() -> Response {
    ok(json!({"id":"7","username":"alice","global_name":"Alice","discriminator":"0"}))
}

struct Run {
    code: i32,
    stdout: String,
    stderr: String,
}

impl Run {
    /// The one envelope that agent mode prints.
    fn envelope(&self) -> Value {
        let lines: Vec<&str> = self.stdout.lines().collect();
        assert_eq!(
            lines.len(),
            1,
            "stdout: {}\nstderr: {}",
            self.stdout,
            self.stderr
        );
        serde_json::from_str(lines[0]).unwrap()
    }
}

/// A private state folder, so no test reads or writes the user's token.
struct Home(tempfile::TempDir);

impl Home {
    fn new() -> Self {
        Self(tempfile::tempdir().unwrap())
    }
    fn path(&self) -> &Path {
        self.0.path()
    }

    async fn run(
        &self,
        binary: &str,
        base: Option<&str>,
        args: &[&str],
        env: &[(&str, &str)],
    ) -> Run {
        let mut command = tokio::process::Command::new(binary);
        command
            .args(args)
            .env_remove("DISCORD_TOKEN")
            .env_remove("DISCORD_AGENT")
            .env_remove("DISCORD_READ_ONLY")
            .env("DISCORD_PURGE_STATE_DIR", self.path().join("state"))
            .env("DISCORD_PURGE_IDENTITY_DIR", self.path().join("identity"))
            .env(
                "DISCORD_PURGE_API_BASE",
                base.unwrap_or("http://127.0.0.1:9"),
            )
            .stdin(std::process::Stdio::null());
        for (key, value) in env {
            command.env(key, value);
        }
        let output = command.output().await.unwrap();
        Run {
            code: output.status.code().unwrap_or(-1),
            stdout: String::from_utf8(output.stdout).unwrap(),
            stderr: String::from_utf8(output.stderr).unwrap(),
        }
    }

    async fn discord(&self, mock: &Mock, args: &[&str]) -> Run {
        self.run(
            DISCORD,
            Some(&mock.base),
            args,
            &[("DISCORD_TOKEN", "test-token")],
        )
        .await
    }
}

const DISCORD: &str = env!("CARGO_BIN_EXE_discord");
const LEGACY: &str = env!("CARGO_BIN_EXE_discord-purge");

fn fixture() -> String {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures/package.zip")
        .display()
        .to_string()
}

#[tokio::test]
async fn purge_subcommand_matches_the_legacy_command() {
    let home = Home::new();
    let package = fixture();
    let legacy = home
        .run(LEGACY, None, &["--no-tui", "--package", &package], &[])
        .await;
    let modern = home
        .run(
            DISCORD,
            None,
            &["purge", "--no-tui", "--package", &package],
            &[],
        )
        .await;
    assert_eq!(legacy.code, 0, "{}", legacy.stderr);
    assert_eq!(modern.code, 0, "{}", modern.stderr);
    assert_eq!(legacy.stdout, modern.stdout);
    assert!(legacy.stdout.contains("Dry run: nothing was deleted."));
}

#[tokio::test]
async fn agent_purge_runs_headless_and_prints_one_envelope() {
    let home = Home::new();
    let run = home
        .run(
            DISCORD,
            None,
            &["--agent", "purge", "--package", &fixture()],
            &[],
        )
        .await;
    assert_eq!(run.code, 0, "{}", run.stderr);
    let envelope = run.envelope();
    assert_eq!(envelope["ok"], true);
    assert_eq!(envelope["command"], "purge");
    assert_eq!(envelope["data"]["dry_run"], true);
    assert!(envelope["data"]["matched"].as_u64().unwrap() > 0);

    let web = home
        .run(
            DISCORD,
            None,
            &["--agent", "purge", "--web", "--package", &fixture()],
            &[],
        )
        .await;
    assert_eq!(web.code, 3);
    assert_eq!(web.envelope()["error"]["code"], "invalid");
}

#[tokio::test]
async fn agent_errors_are_envelopes_with_fixed_exit_codes() {
    let home = Home::new();
    let unknown = home.run(DISCORD, None, &["--agent", "nosuch"], &[]).await;
    assert_eq!(unknown.code, 4);
    assert_eq!(unknown.envelope()["error"]["code"], "unknown");

    let invalid = home
        .run(
            DISCORD,
            None,
            &["purge", "--workers", "many"],
            &[("DISCORD_AGENT", "1")],
        )
        .await;
    assert_eq!(invalid.code, 3);
    assert_eq!(invalid.envelope()["error"]["code"], "invalid");

    let no_token = home
        .run(DISCORD, None, &["--agent", "auth", "status"], &[])
        .await;
    assert_eq!(no_token.code, 2);
    assert_eq!(no_token.envelope()["error"]["code"], "auth");
}

#[tokio::test]
async fn auth_saves_checks_and_forgets_the_token() {
    let mock = Mock::start(
        |seen| match seen.headers["authorization"].to_str().unwrap() {
            "good" => me(),
            _ => StatusCode::UNAUTHORIZED.into_response(),
        },
    )
    .await;
    let home = Home::new();
    let base = Some(mock.base.as_str());

    let rejected = home
        .run(
            DISCORD,
            base,
            &["--agent", "auth", "status"],
            &[("DISCORD_TOKEN", "bad")],
        )
        .await;
    assert_eq!(rejected.code, 2);
    assert_eq!(rejected.envelope()["error"]["code"], "auth");

    let asks = home
        .run(DISCORD, base, &["--agent", "auth", "login"], &[])
        .await;
    assert_eq!(asks.code, 3, "agent mode never prompts");

    let login = home
        .run(
            DISCORD,
            base,
            &["--agent", "auth", "login", "--token", "good"],
            &[],
        )
        .await;
    assert_eq!(login.code, 0, "{}", login.stdout);
    assert_eq!(login.envelope()["data"]["user"]["id"], "7");

    let status = home
        .run(DISCORD, base, &["--agent", "auth", "status"], &[])
        .await;
    let envelope = status.envelope();
    assert_eq!(envelope["data"]["label"], "Alice (@alice)");
    assert_eq!(envelope["data"]["token_source"], "saved token");

    let logout = home
        .run(DISCORD, base, &["--agent", "auth", "logout"], &[])
        .await;
    assert_eq!(logout.envelope()["data"]["removed"], true);
    let gone = home
        .run(DISCORD, base, &["--agent", "auth", "status"], &[])
        .await;
    assert_eq!(gone.code, 2);
}

#[tokio::test]
async fn read_only_purge_sends_no_write() {
    let mock = Mock::start(|_| me()).await;
    let home = Home::new();
    for env in [[("DISCORD_READ_ONLY", "1")].as_slice(), &[]] {
        let mut args = vec!["--agent", "purge", "--no-tui", "--guild", "1", "--execute"];
        if env.is_empty() {
            args.insert(1, "--read-only");
        }
        let mut env = env.to_vec();
        env.push(("DISCORD_TOKEN", "test-token"));
        let run = home.run(DISCORD, Some(&mock.base), &args, &env).await;
        assert_eq!(run.code, 3);
        assert_eq!(run.envelope()["error"]["code"], "read_only");
    }
    // The legacy command honors DISCORD_READ_ONLY too.
    let legacy = home
        .run(
            LEGACY,
            Some(&mock.base),
            &["--no-tui", "--guild", "1", "--execute"],
            &[("DISCORD_READ_ONLY", "1"), ("DISCORD_TOKEN", "test-token")],
        )
        .await;
    assert_ne!(legacy.code, 0);
    assert!(
        legacy.stderr.contains("read-only mode refused"),
        "{}",
        legacy.stderr
    );
    assert!(mock.writes().is_empty());
}

/// A small Discord: one user, one server, channel 10 with messages 20 and 21.
fn discord_api(seen: &Seen) -> Response {
    let message = |id: &str, content: &str| {
        json!({"id": id, "channel_id": "10", "type": 0, "content": content, "pinned": false,
               "timestamp": "2025-01-01T00:00:00+00:00", "edited_timestamp": null,
               "author": {"id": "7", "username": "alice", "global_name": "Alice", "avatar": "abc"},
               "attachments": [], "embeds": [], "mentions": [], "flags": 0})
    };
    match (seen.method.as_str(), seen.path.as_str()) {
        ("GET", "/v9/users/@me") => me(),
        ("GET", "/v9/users/@me/guilds") => ok(json!([{"id":"1","name":"Home"}])),
        ("GET", "/v9/channels/10/messages") => {
            ok(json!([message("21", "second"), message("20", "first")]))
        }
        ("POST", "/v9/channels/10/messages") => ok(message("22", "hi")),
        ("DELETE", "/v9/channels/10/messages/20") => StatusCode::NO_CONTENT.into_response(),
        ("PUT", path) if path.starts_with("/v9/channels/10/messages/20/reactions/") => {
            StatusCode::NO_CONTENT.into_response()
        }
        ("GET", "/v9/channels/99") => (
            StatusCode::FORBIDDEN,
            Json(json!({"code": 50001, "message": "Missing Access"})),
        )
            .into_response(),
        _ => StatusCode::NOT_FOUND.into_response(),
    }
}

#[tokio::test]
async fn resource_commands_read_and_write_with_the_token() {
    let mock = Mock::start(discord_api).await;
    let home = Home::new();

    let guilds = home
        .discord(&mock, &["--agent", "guild", "list"])
        .await
        .envelope();
    assert_eq!(guilds["data"][0]["name"], "Home");
    assert_eq!(guilds["meta"]["count"], 1);

    let list = home
        .discord(&mock, &["--agent", "message", "list", "10", "--limit", "2"])
        .await
        .envelope();
    assert_eq!(list["data"][0]["id"], "21");
    let history = mock
        .seen()
        .into_iter()
        .find(|s| s.path == "/v9/channels/10/messages")
        .unwrap();
    assert_eq!(history.param("limit"), ["2"]);
    // The lean form drops avatars and empty fields.
    assert!(list["data"][0]["author"].get("avatar").is_none());
    assert!(list["data"][0].get("attachments").is_none());
    let raw = home
        .discord(
            &mock,
            &["--agent", "--raw", "message", "list", "10", "--limit", "2"],
        )
        .await
        .envelope();
    assert_eq!(raw["data"][0]["author"]["avatar"], "abc");

    let sent = home
        .discord(
            &mock,
            &[
                "--agent",
                "message",
                "send",
                "10",
                "--content",
                "hi",
                "--reply-to",
                "20",
            ],
        )
        .await;
    assert_eq!(sent.code, 0, "{}", sent.stdout);
    assert_eq!(sent.envelope()["data"]["id"], "22");
    let post = mock.writes().pop().unwrap();
    assert_eq!(post.json()["content"], "hi");
    assert_eq!(post.json()["message_reference"]["message_id"], "20");
    assert_eq!(post.headers["authorization"], "test-token");
    assert_eq!(post.headers["origin"], "https://ptb.discord.com");

    let file = home.path().join("note.txt");
    std::fs::write(&file, "file body").unwrap();
    let upload = home
        .discord(
            &mock,
            &[
                "--agent",
                "message",
                "send",
                "10",
                "--file",
                file.to_str().unwrap(),
            ],
        )
        .await;
    assert_eq!(upload.code, 0, "{}", upload.stdout);
    let post = mock.writes().pop().unwrap();
    let body = String::from_utf8_lossy(&post.body);
    assert!(
        post.headers["content-type"]
            .to_str()
            .unwrap()
            .starts_with("multipart/form-data")
    );
    assert!(body.contains("name=\"payload_json\"") && body.contains("name=\"files[0]\""));
    assert!(body.contains("filename=\"note.txt\"") && body.contains("file body"));

    let react = home
        .discord(&mock, &["--agent", "message", "react", "10", "20", "👍"])
        .await;
    assert_eq!(react.code, 0, "{}", react.stdout);
    assert_eq!(
        mock.writes().pop().unwrap().path,
        "/v9/channels/10/messages/20/reactions/%F0%9F%91%8D/@me"
    );
}

#[tokio::test]
async fn deletes_need_yes_and_read_only_refuses_every_write() {
    let mock = Mock::start(discord_api).await;
    let home = Home::new();

    let unconfirmed = home
        .discord(&mock, &["--agent", "message", "delete", "10", "20"])
        .await;
    assert_eq!(unconfirmed.code, 3);
    assert_eq!(
        unconfirmed.envelope()["error"]["code"],
        "confirmation_required"
    );
    assert!(mock.writes().is_empty());

    let confirmed = home
        .discord(
            &mock,
            &["--agent", "--yes", "message", "delete", "10", "20"],
        )
        .await;
    assert_eq!(confirmed.code, 0, "{}", confirmed.stdout);
    assert_eq!(mock.writes().len(), 1);

    for args in [
        [
            "--agent",
            "--read-only",
            "message",
            "send",
            "10",
            "--content",
            "hi",
        ]
        .as_slice(),
        &[
            "--agent",
            "--read-only",
            "--yes",
            "message",
            "delete",
            "10",
            "20",
        ],
        &[
            "--agent",
            "--read-only",
            "message",
            "react",
            "10",
            "20",
            "x",
        ],
        &[
            "--agent",
            "--read-only",
            "api",
            "post",
            "/channels/10/messages",
            "--json",
            "{}",
        ],
    ] {
        let run = home.discord(&mock, args).await;
        assert_eq!(run.code, 3, "{args:?}: {}", run.stdout);
        assert_eq!(run.envelope()["error"]["code"], "read_only");
    }
    // Reads still work in read-only mode.
    let read = home
        .discord(&mock, &["--agent", "--read-only", "guild", "list"])
        .await;
    assert_eq!(read.code, 0);
    assert_eq!(mock.writes().len(), 1, "read-only mode sent a write");
}

#[tokio::test]
async fn raw_api_reaches_only_the_api_and_reports_discord_errors() {
    let mock = Mock::start(discord_api).await;
    let home = Home::new();

    let me = home
        .discord(&mock, &["--agent", "api", "get", "/users/@me"])
        .await
        .envelope();
    assert_eq!(me["data"]["username"], "alice");

    for path in [
        "https://evil.example/x",
        "//evil.example/x",
        "/channels/../../x",
    ] {
        let run = home.discord(&mock, &["--agent", "api", "get", path]).await;
        assert_eq!(run.code, 3, "{path}");
        assert_eq!(run.envelope()["error"]["code"], "invalid");
    }

    let denied = home
        .discord(&mock, &["--agent", "channel", "get", "99"])
        .await;
    assert_eq!(denied.code, 1);
    let error = &denied.envelope()["error"];
    assert_eq!(error["code"], "api");
    assert_eq!(error["status"], 403);
    assert_eq!(error["discord_code"], 50001);

    let bad_id = home
        .discord(&mock, &["--agent", "channel", "get", "abc"])
        .await;
    assert_eq!(bad_id.code, 3);
}

/// Search over 60 messages (ids 1000 down to 941), and channel 10's history
/// with one image and one PDF on message 21. Files are served at /files/.
fn search_api(seen: &Seen) -> Response {
    let host = seen.headers["host"].to_str().unwrap().to_string();
    match (seen.method.as_str(), seen.path.as_str()) {
        ("GET", "/v9/users/@me") => me(),
        ("GET", "/v9/guilds/1/messages/search") => {
            let offset: u64 = seen.param("offset")[0].parse().unwrap();
            let groups: Vec<Value> = (offset..(offset + 25).min(60))
                .map(|n| {
                    let content = if n % 2 == 0 { "hello" } else { "help" };
                    json!([{"id": (1000 - n).to_string(), "channel_id": "10", "content": content,
                            "hit": true, "type": 0, "timestamp": "2025-01-02T00:00:00+00:00",
                            "author": {"id": "7", "username": "alice"}}])
                })
                .collect();
            ok(json!({"total_results": 60, "messages": groups}))
        }
        ("GET", "/v9/channels/10/messages") => ok(json!([
            {"id": "21", "channel_id": "10", "content": "pics", "type": 0,
             "author": {"id": "7", "username": "alice"},
             "attachments": [
                {"filename": "photo.png", "content_type": "image/png", "size": 5,
                 "url": format!("http://{host}/files/photo.png")},
                {"filename": "doc.pdf", "content_type": "application/pdf", "size": 3,
                 "url": format!("http://{host}/files/doc.pdf")}]},
            {"id": "20", "channel_id": "10", "content": "text", "type": 0,
             "author": {"id": "7", "username": "alice"}, "attachments": []}
        ])),
        ("GET", "/files/photo.png") => b"image".to_vec().into_response(),
        ("GET", "/files/doc.pdf") => b"pdf".to_vec().into_response(),
        _ => StatusCode::NOT_FOUND.into_response(),
    }
}

#[tokio::test]
async fn search_sends_every_filter_as_discord_query_parameters() {
    let mock = Mock::start(search_api).await;
    let home = Home::new();
    let run = home
        .discord(
            &mock,
            &[
                "--agent",
                "search",
                "--guild",
                "1",
                "--content",
                "hello",
                "--from",
                "me",
                "--has",
                "image",
                "--has=-link",
                "--in",
                "10",
                "--pinned",
                "--after",
                "2025-01-01",
                "--sort",
                "oldest",
                "--author-type=-bot",
                "--mentions",
                "8",
                "--link-hostname",
                "github.com",
                "--attachment-extension",
                "png",
                "--limit",
                "3",
                "--page-delay",
                "0",
            ],
        )
        .await;
    assert_eq!(run.code, 0, "{}", run.stdout);
    let envelope = run.envelope();
    assert_eq!(envelope["meta"]["count"], 3);
    assert_eq!(
        envelope["data"][0]["url"],
        "https://discord.com/channels/1/10/1000"
    );
    let search = mock
        .seen()
        .into_iter()
        .find(|s| s.path.ends_with("/search"))
        .unwrap();
    let jan = ((1_735_689_600_000u64 - 1_420_070_400_000) << 22).to_string();
    let expected = [
        ("content", "hello"),
        ("author_id", "7"),
        ("author_type", "-bot"),
        ("mentions", "8"),
        ("has", "image"),
        ("has", "-link"),
        ("channel_id", "10"),
        ("pinned", "true"),
        ("link_hostname", "github.com"),
        ("attachment_extension", "png"),
        ("min_id", jan.as_str()),
        ("sort_by", "timestamp"),
        ("sort_order", "asc"),
        ("offset", "0"),
        ("include_nsfw", "true"),
    ];
    let expected: Vec<(String, String)> = expected
        .iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect();
    assert_eq!(search.query, expected);

    let bad = home
        .discord(
            &mock,
            &["--agent", "search", "--guild", "1", "--has", "pictures"],
        )
        .await;
    assert_eq!(bad.code, 3);
    let nowhere = home
        .discord(&mock, &["--agent", "search", "--content", "x"])
        .await;
    assert_eq!(nowhere.code, 3);
}

#[tokio::test]
async fn search_pages_through_every_result_and_filters_locally() {
    let mock = Mock::start(search_api).await;
    let home = Home::new();
    let all = home
        .discord(
            &mock,
            &[
                "--agent",
                "search",
                "--guild",
                "1",
                "--all",
                "--page-delay",
                "0",
            ],
        )
        .await
        .envelope();
    assert_eq!(all["meta"]["count"], 60);
    assert_eq!(all["meta"]["complete"], true);
    let offsets: Vec<String> = mock
        .seen()
        .iter()
        .filter(|s| s.path.ends_with("/search"))
        .map(|s| s.param("offset")[0].to_string())
        .collect();
    assert_eq!(offsets, ["0", "25", "50"]);

    let matched = home
        .discord(
            &mock,
            &[
                "--agent",
                "search",
                "--guild",
                "1",
                "--match",
                "/^h.llo$/i",
                "--limit",
                "5",
                "--page-delay",
                "0",
            ],
        )
        .await
        .envelope();
    let rows = matched["data"].as_array().unwrap();
    assert_eq!(rows.len(), 5);
    assert!(rows.iter().all(|row| row["content"] == "hello"));
}

#[tokio::test]
async fn export_saves_history_and_only_the_requested_files_without_the_token() {
    let mock = Mock::start(search_api).await;
    let home = Home::new();
    let out = home.path().join("dump");
    let out_arg = out.to_str().unwrap();
    let args = [
        "--agent",
        "export",
        "--channel",
        "10",
        "--out",
        out_arg,
        "--download",
        "images",
    ];
    let run = home.discord(&mock, &args).await;
    assert_eq!(run.code, 0, "{}", run.stdout);
    let summary = run.envelope()["data"].clone();
    assert_eq!(summary["source"], "history");
    assert_eq!(summary["messages"], 2);
    assert_eq!(summary["files"], 1);

    let lines = std::fs::read_to_string(out.join("messages.ndjson")).unwrap();
    assert_eq!(lines.lines().count(), 2);
    let first: Value = serde_json::from_str(lines.lines().next().unwrap()).unwrap();
    assert_eq!(first["url"], "https://discord.com/channels/@me/10/21");
    assert_eq!(
        std::fs::read(out.join("files/10/21-0-photo.png")).unwrap(),
        b"image"
    );
    let downloads: Vec<Seen> = mock
        .seen()
        .into_iter()
        .filter(|s| s.path.starts_with("/files/"))
        .collect();
    assert_eq!(downloads.len(), 1, "only the image was requested");
    assert!(!downloads[0].headers.contains_key("authorization"));
    assert!(!downloads[0].headers.contains_key("x-super-properties"));

    // A second run keeps the saved file.
    let again = home.discord(&mock, &args).await.envelope();
    assert_eq!(again["data"]["skipped_files"], 1);

    let csv = home
        .discord(
            &mock,
            &[
                "--agent",
                "export",
                "--guild",
                "1",
                "--content",
                "hello",
                "--out",
                out_arg,
                "--as",
                "csv",
                "--limit",
                "4",
                "--page-delay",
                "0",
            ],
        )
        .await
        .envelope();
    assert_eq!(csv["data"]["source"], "search");
    let table = std::fs::read_to_string(out.join("messages.csv")).unwrap();
    assert_eq!(table.lines().count(), 5);
    assert!(table.starts_with("id,channel_id,timestamp,author_id,author,content,attachments,url"));
}

/// Channel 30 holds messages 1 to 100; a search in server 2 finds 50, 52, and 90.
fn context_api(seen: &Seen) -> Response {
    let host = seen.headers["host"].to_str().unwrap().to_string();
    let message = |id: u64| {
        let hit = [50, 52, 90].contains(&id);
        let author = if id % 2 == 0 { "7" } else { "8" };
        json!({"id": id.to_string(), "channel_id": "30", "type": 0, "content": format!("message {id}"),
               "hit": hit, "author": {"id": author, "username": "someone"},
               "attachments": [{"filename": "a.png", "content_type": "image/png", "size": 1,
                                "url": format!("http://{host}/files/{id}.png")}]})
    };
    match (seen.method.as_str(), seen.path.as_str()) {
        ("GET", "/v9/users/@me") => me(),
        ("GET", "/v9/guilds/2/messages/search") => ok(json!({"total_results": 3,
            "messages": [[message(90)], [message(52)], [message(50)]]})),
        ("GET", "/v9/channels/30/messages") => {
            let around: u64 = seen.param("around")[0].parse().unwrap();
            let half = seen.param("limit")[0].parse::<u64>().unwrap() / 2;
            let ids = (around.saturating_sub(half).max(1)..=(around + half).min(100)).rev();
            ok(Value::Array(ids.map(message).collect()))
        }
        ("GET", path) if path.starts_with("/files/") => b"x".to_vec().into_response(),
        _ => StatusCode::NOT_FOUND.into_response(),
    }
}

#[tokio::test]
async fn context_adds_surrounding_messages_with_few_requests() {
    let mock = Mock::start(context_api).await;
    let home = Home::new();
    let out = home.path().join("dump");
    let filter = [
        "--guild",
        "2",
        "--from",
        "7",
        "--context",
        "3",
        "--page-delay",
        "0",
    ];
    let mut args = vec![
        "--agent",
        "export",
        "--out",
        out.to_str().unwrap(),
        "--download",
        "images",
    ];
    args.extend(filter);
    let run = home.discord(&mock, &args).await;
    assert_eq!(run.code, 0, "{}", run.stdout);
    let summary = run.envelope()["data"].clone();
    assert_eq!(summary["messages"], 3);
    assert_eq!(summary["context"]["messages"], 16);
    assert_eq!(
        summary["context"]["requests"], 3,
        "52 needs its own window, 50's has one message after it"
    );
    assert_eq!(
        summary["files"], 16,
        "the files of hits and surrounding messages, each once"
    );

    let context: Vec<Value> = std::fs::read_to_string(out.join("context.ndjson"))
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    let ids: Vec<&str> = context.iter().map(|m| m["id"].as_str().unwrap()).collect();
    let expected: Vec<String> = (47..=55)
        .chain(87..=93)
        .map(|id: u64| id.to_string())
        .collect();
    assert_eq!(ids, expected, "oldest first, no duplicates");
    let hits: Vec<&str> = context
        .iter()
        .filter(|m| m["hit"] == true)
        .map(|m| m["id"].as_str().unwrap())
        .collect();
    assert_eq!(hits, ["50", "52", "90"]);
    let shared = context.iter().find(|m| m["id"] == "51").unwrap();
    assert_eq!(shared["context_of"], json!(["50", "52"]));

    let mut search = vec!["--agent", "search"];
    search.extend(filter);
    let rows = home.discord(&mock, &search).await.envelope();
    assert_eq!(rows["meta"]["count"], 16);
    assert_eq!(rows["meta"]["hits"], 3);
    assert_eq!(rows["data"][3]["hit"], true);

    let history = home
        .discord(
            &mock,
            &[
                "--agent",
                "export",
                "--channel",
                "30",
                "--context",
                "3",
                "--out",
                out.to_str().unwrap(),
            ],
        )
        .await;
    assert_eq!(history.code, 3);
    assert_eq!(history.envelope()["error"]["code"], "invalid");
}
