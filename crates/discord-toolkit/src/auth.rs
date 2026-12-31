//! Save, check, and forget the account token. Shared by `discord auth` and
//! `discord-purge login`.

use serde_json::{Value, json};

use discord_toolkit_core::api::DiscordClient;
use discord_toolkit_core::resume;

/// Show the how-to, save a verified token, or forget the saved one. A token is
/// saved only after it verifies, so a typo is never stored. In agent mode
/// nothing is printed or asked; the result is returned instead.
pub async fn login(token: Option<String>, forget: bool, agent: bool) -> anyhow::Result<Value> {
    macro_rules! say {
        ($($arg:tt)*) => { if !agent { println!($($arg)*); } };
    }
    if forget {
        let removed = resume::forget_token()?;
        if removed {
            say!("Saved token removed.");
        } else {
            say!("No saved token to remove.");
        }
        return Ok(json!({ "removed": removed, "path": resume::token_path() }));
    }

    say!("{}\n", discord_toolkit_core::TOKEN_HELP);

    // Hide terminal input. Piped input uses the normal line reader.
    let token = match token.filter(|t| !t.trim().is_empty()) {
        Some(t) => t,
        None if agent => anyhow::bail!(crate::output::Invalid(
            "You ran `auth login` in agent mode without a token. Agent mode never asks for input: pass --token <token> or set DISCORD_TOKEN.".into()
        )),
        None => read_hidden()?,
    };
    if token.is_empty() {
        anyhow::bail!(crate::output::Invalid(
            "no token was given. Pass `login --token <token>`, set DISCORD_TOKEN, or paste one when asked.".into()
        ));
    }

    let client = DiscordClient::new(token.clone())?;
    let me = client.current_user().await.map_err(|e| {
        anyhow::Error::new(crate::output::NoToken(format!(
            "that token did not verify ({e}). Copy the \"authorization\" header value exactly, with no quotes. Nothing was saved."
        )))
    })?;
    let path = resume::save_token(&token)?;
    say!("Verified and signed in as {}.", me.label());
    say!(
        "Token saved to {}. Future runs need no --token.",
        path.display()
    );
    Ok(json!({ "user": me, "label": me.label(), "path": path }))
}

fn read_hidden() -> anyhow::Result<String> {
    use std::io::{IsTerminal, Write};
    print!("Paste your token and press Enter: ");
    if let Err(error) = std::io::stdout().flush() {
        eprintln!("warning: cannot show the prompt: {error}. You can still paste the token.");
    }
    let mut line = String::new();
    if std::io::stdin().is_terminal() {
        use crossterm::event::{Event, KeyCode, KeyEventKind, KeyModifiers, read};
        crossterm::terminal::enable_raw_mode()?;
        let input = (|| -> anyhow::Result<()> {
            loop {
                let Event::Key(key) = read()? else {
                    continue;
                };
                if key.kind != KeyEventKind::Press {
                    continue;
                }
                let interrupt =
                    key.code == KeyCode::Char('c') && key.modifiers.contains(KeyModifiers::CONTROL);
                anyhow::ensure!(
                    !interrupt && key.code != KeyCode::Esc,
                    "Login was cancelled. Run login again when you are ready."
                );
                match key.code {
                    KeyCode::Enter => return Ok(()),
                    KeyCode::Char(character) if !character.is_control() => line.push(character),
                    KeyCode::Backspace => {
                        line.pop();
                    }
                    _ => {}
                }
            }
        })();
        crossterm::terminal::disable_raw_mode()?;
        println!();
        input?;
    } else {
        std::io::stdin().read_line(&mut line)?;
    }
    Ok(line.trim().to_string())
}
