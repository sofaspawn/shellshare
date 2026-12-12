mod tracker;
mod transfer;
mod ui;
mod wire;

use std::{
    io::{IsTerminal, stdin, stdout},
    net::{IpAddr, SocketAddr},
    path::PathBuf,
    time::Duration,
};

use anyhow::{Context, Result, ensure};
use clap::{Parser, Subcommand};
use tokio::{
    fs,
    net::TcpListener,
    sync::watch,
    time::{sleep, timeout},
};

use crate::{
    transfer::Progress,
    wire::{Entry, Request},
};

#[derive(Parser)]
#[command(
    version,
    about = "Share files directly between peers on a trusted network"
)]
struct Cli {
    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(Subcommand)]
enum Command {
    /// Run the in-memory discovery service
    Tracker {
        #[arg(short, long, default_value = "8080")]
        port: u16,
        #[arg(long, default_value = "127.0.0.1")]
        bind: IpAddr,
    },
    /// Open the interactive peer (headless when redirected)
    Peer(Peer),
}

#[derive(clap::Args, Clone)]
struct Peer {
    /// Local listening port (0 selects a free port)
    #[arg(short, long, default_value = "0")]
    port: u16,
    #[arg(long, default_value = "127.0.0.1")]
    bind: IpAddr,
    #[arg(short, long, default_value = "127.0.0.1:8080")]
    tracker: String,
    /// All supported files here are public to reachable peers
    #[arg(long, default_value = "files")]
    share: PathBuf,
    #[arg(long, default_value = "downloads")]
    downloads: PathBuf,
    #[command(subcommand)]
    action: Option<Action>,
}

#[derive(Subcommand, Clone)]
enum Action {
    /// Advertise and serve the shared directory without a TUI
    Serve,
    /// Copy a file into the share and keep serving
    Upload { path: PathBuf },
    /// Print names, byte counts and source counts
    List,
    /// Save a file without overwriting an existing destination
    Download {
        name: String,
        /// Select a size in bytes if names collide
        #[arg(long)]
        size: Option<u64>,
    },
}

#[derive(Default, PartialEq)]
struct Status {
    files: Vec<Entry>,
    error: String,
}

async fn shutdown() -> std::io::Result<()> {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{SignalKind, signal};
        let mut term = signal(SignalKind::terminate())?;
        tokio::select! {
            r = tokio::signal::ctrl_c() => r,
            _ = term.recv() => Ok(()),
        }
    }
    #[cfg(not(unix))]
    tokio::signal::ctrl_c().await
}

impl Peer {
    async fn announce(
        &self,
        addr: SocketAddr,
        status: watch::Sender<Status>,
        interactive: bool,
        rescan: &tokio::sync::Notify,
    ) -> Result<()> {
        loop {
            let mut next = Status::default();
            match transfer::scan(&self.share).await {
                Ok(files) => {
                    let req = Request::Register {
                        port: addr.port(),
                        files: files.clone(),
                    };
                    next.files = files;
                    if let Err(e) = tracker::update(&self.tracker, addr, req).await {
                        next.error = format!("Registration failed · {e:#}");
                    }
                }
                Err(e) => next.error = format!("Scan failed · {e:#}"),
            }
            if *status.borrow() != next {
                if !interactive {
                    if next.error.is_empty() {
                        eprintln!(
                            "Registered {} files with {}",
                            next.files.len(),
                            self.tracker
                        );
                    } else {
                        eprintln!("{}, retrying in 10s", next.error);
                    }
                }
                status.send_replace(next);
            }
            tokio::select! { _ = sleep(tracker::RENEW) => {}, _ = rescan.notified() => {} }
        }
    }

    async fn run(self) -> Result<()> {
        match &self.action {
            Some(Action::List) => {
                for (entry, addrs) in tracker::list(&self.tracker).await? {
                    println!("{}\t{}\t{}", entry.name, entry.size, addrs.len());
                }
                return Ok(());
            }
            Some(Action::Download { name, size }) => {
                let catalog = tracker::list(&self.tracker).await?;
                let mut found = catalog
                    .iter()
                    .filter(|(f, _)| &f.name == name && size.is_none_or(|n| n == f.size));
                let (entry, addrs) = found.next().context("file not found")?;
                ensure!(
                    found.next().is_none(),
                    "multiple sizes available, specify --size"
                );
                let progress = Progress::default();
                tokio::select! {
                    result = transfer::download(&self.downloads,entry,addrs,&progress) => result?,
                    _ = shutdown() => anyhow::bail!("download interrupted"),
                }
                println!(
                    "Saved {} ({} bytes)",
                    self.downloads.join(name).display(),
                    entry.size
                );
                return Ok(());
            }
            _ => {}
        }

        self.serve(None).await.map(|_| ())
    }

    async fn serve(&self, terminal: Option<&mut ratatui::DefaultTerminal>) -> Result<ui::Exit> {
        let listener = TcpListener::bind((self.bind, self.port))
            .await
            .context("binding peer")?;
        let addr = listener.local_addr()?;
        fs::create_dir_all(&self.share).await?;
        if let Some(Action::Upload { path }) = &self.action {
            let progress = Progress::default();
            tokio::select! {
                result = transfer::import(path,&self.share,&progress) => result.context("import failed")?,
                _ = shutdown() => anyhow::bail!("import interrupted"),
            }
        }
        let interactive = terminal.is_some();
        let rescan = tokio::sync::Notify::new();
        if !interactive {
            eprintln!("Serving {} on {addr}", self.share.display());
        }
        let sent = Progress::default();
        let (tx, rx) = watch::channel(Status {
            error: "Connecting…".into(),
            ..Status::default()
        });
        let result = tokio::select! {
            r = transfer::run(listener,self.share.clone(),sent.clone()) => r.map(|_|ui::Exit::Quit),
            r = self.announce(addr,tx,interactive,&rescan) => r.map(|_|ui::Exit::Quit),
            r = async {ui::interact(terminal.unwrap(),self,addr,rx,sent.clone(),&rescan).await}, if interactive => r,
            r = shutdown() => r.map(|_|ui::Exit::Quit).map_err(Into::into),
        };
        let _ = timeout(
            Duration::from_secs(1),
            tracker::update(&self.tracker, addr, Request::Leave { port: addr.port() }),
        )
        .await;
        result
    }
}

#[tokio::main]
async fn main() -> Result<()> {
    match Cli::parse().command {
        Some(Command::Tracker { bind, port }) => {
            let listener = TcpListener::bind((bind, port))
                .await
                .context("binding tracker")?;
            eprintln!("Tracker listening on {}", listener.local_addr()?);
            tokio::select! {
                r = tracker::run(listener) => r,
                r = shutdown() => Ok(r?),
            }
        }
        Some(Command::Peer(peer))
            if peer.action.is_none() && stdin().is_terminal() && stdout().is_terminal() =>
        {
            ui::run(Some(peer)).await
        }
        Some(Command::Peer(peer)) => peer.run().await,
        None => {
            ensure!(
                stdin().is_terminal() && stdout().is_terminal(),
                "interactive mode needs a terminal; use peer serve or tracker for headless operation"
            );
            ui::run(None).await
        }
    }
}

#[cfg(test)]
mod tests;
