//! Runs a chat server and a call server that only this machine can reach, until it is stopped.
//! The first line it prints is the chat server's address.

use anyhow::{Context, Result};
use std::io::{Read, Write};

fn main() -> Result<()> {
    let servers = spjalla_servers::Servers::start()?
        .context("there is no server yet: scripts/get-server.sh and `brew install livekit`")?;
    println!("{}", servers.chat);
    println!("invite code: {}", spjalla_servers::INVITE);
    println!("call links: {}", servers.links);
    std::io::stdout().flush()?;
    // Ends with whoever started it, and takes the servers along.
    let _ = std::io::stdin().read(&mut [0]);
    Ok(())
}
