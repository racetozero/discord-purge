//! `discord-purge`: delete your own Discord messages. The same tool is also
//! `discord purge`.

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    discord_toolkit::legacy::main().await
}
