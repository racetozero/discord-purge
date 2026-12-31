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
#[allow(dead_code)]
#[derive(Debug, Clone)]
struct Seen {
    method: String,
    path: String,
    query: Vec<(String, String)>,
    headers: axum::http::HeaderMap,
    body: Bytes,
}

#[allow(dead_code)]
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

    #[allow(dead_code)]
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
