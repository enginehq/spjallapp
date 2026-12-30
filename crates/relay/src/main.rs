//! The call server by itself: `spjallapp-relay settings.toml`.

use std::path::PathBuf;

use anyhow::{Context, Result};

#[tokio::main]
async fn main() -> Result<()> {
    env_logger::init();
    let file = std::env::args_os().nth(1).map(PathBuf::from).context("which settings?")?;
    let text = std::fs::read_to_string(&file).with_context(|| format!("reading {file:?}"))?;
    // Not the error itself: it shows the line that is wrong, which may be the secret.
    let settings = toml::from_str(&text).map_err(|error: toml::de::Error| {
        anyhow::anyhow!("{file:?} is not right: {}", error.message())
    })?;
    let _relay = spjallapp_relay::Relay::start(settings).await?;
    #[cfg(unix)]
    {
        use tokio::signal::unix::{SignalKind, signal};
        let mut end = signal(SignalKind::terminate())?;
        tokio::select! {
            _ = end.recv() => {}
            done = tokio::signal::ctrl_c() => done?,
        }
    }
    #[cfg(not(unix))]
    tokio::signal::ctrl_c().await?;
    Ok(())
}
