//! `discord`: use your Discord account from the shell.

use std::process::ExitCode;

#[tokio::main]
async fn main() -> ExitCode {
    ExitCode::from(discord_toolkit::cli::run(std::env::args().collect()).await as u8)
}
