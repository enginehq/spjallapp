//! `spjallapp-host <settings file>` runs the server. With `--healthy` it only asks the one that runs
//! whether it is well, for Docker.

use std::path::PathBuf;

use anyhow::{Result, bail};
use spjallapp_host::{Host, Settings};

fn main() -> Result<()> {
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("warn")).init();
    let mut given: Vec<_> = std::env::args_os().skip(1).collect();
    let ask = given.first().is_some_and(|first| first == "--healthy");
    if ask {
        given.remove(0);
    }
    let [file] = given.as_slice() else { bail!("use: spjallapp-host [--healthy] <settings file>") };
    let settings = Settings::read(&PathBuf::from(file))?;
    if ask {
        return spjallapp_host::healthy(&settings);
    }
    tokio::runtime::Builder::new_multi_thread().enable_all().build()?.block_on(async {
        let _host = Host::start(settings).await?;
        // In a container nothing else would end it.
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
    })
}
