//! `spjallapp-guests <settings file>` runs the service. With `--healthy` it only asks the one that
//! runs whether it is well, for Docker.

use std::io::{Read, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpStream};
use std::path::PathBuf;
use std::time::Duration;

use anyhow::{Context, Result, bail};
use spjallapp_guests::{Guests, Settings};

fn main() -> Result<()> {
    let mut given: Vec<_> = std::env::args_os().skip(1).collect();
    let ask = given.first().is_some_and(|first| first == "--healthy");
    if ask {
        given.remove(0);
    }
    let [file] = given.as_slice() else {
        bail!("use: spjallapp-guests [--healthy] <settings file>")
    };
    let settings = Settings::read(&PathBuf::from(file))?;
    if ask {
        return healthy(settings.listen.port());
    }
    if settings.page.is_none() {
        bail!("{file:?} does not say where the page is");
    }
    Guests::start(settings)?.wait()
}

fn healthy(port: u16) -> Result<()> {
    let wait = Duration::from_secs(3);
    let address = SocketAddr::from((Ipv4Addr::LOCALHOST, port));
    let mut line = TcpStream::connect_timeout(&address, wait).context("nobody answers")?;
    line.set_read_timeout(Some(wait))?;
    line.write_all(
        b"GET /call/api/health HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n",
    )?;
    let mut answer = String::new();
    line.read_to_string(&mut answer)?;
    if !answer.starts_with("HTTP/1.1 200") {
        bail!("it is not well");
    }
    Ok(())
}
