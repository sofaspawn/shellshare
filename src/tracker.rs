use std::{
    collections::BTreeMap,
    net::SocketAddr,
    sync::Arc,
    time::{Duration, Instant},
};

use anyhow::{Result, bail, ensure};
use tokio::{net::TcpListener, sync::Mutex};

use crate::wire::{self, Entry, Peer, Reply, Request, valid};

const LEASE: Duration = Duration::from_secs(35);
pub const RENEW: Duration = Duration::from_secs(10);

struct Listing {
    updated: Instant,
    files: Vec<Entry>,
    cost: usize,
}

#[derive(Default)]
struct Index(BTreeMap<SocketAddr, Listing>);

impl Index {
    fn apply(&mut self, mut addr: SocketAddr, req: Request, now: Instant) -> Reply {
        self.0.retain(|_, v| now.duration_since(v.updated) < LEASE);
        match req {
            Request::Register { port, files } => {
                addr.set_port(port);
                if port == 0 || files.iter().any(|f| !valid(&f.name)) {
                    return Reply::Error("invalid registration".into());
                }
                // Allow for escaped names, address, JSON punctuation and integer fields.
                let cost = 128 + files.iter().map(|f| 48 + 2 * f.name.len()).sum::<usize>();
                let used: usize = self
                    .0
                    .iter()
                    .filter(|(a, _)| **a != addr)
                    .map(|(_, v)| v.cost)
                    .sum();
                if used + cost > wire::FRAME - 128 {
                    return Reply::Error("tracker catalog full".into());
                }
                self.0.insert(
                    addr,
                    Listing {
                        updated: now,
                        files,
                        cost,
                    },
                );
                Reply::Ok
            }
            Request::Leave { port } => {
                addr.set_port(port);
                self.0.remove(&addr);
                Reply::Ok
            }
            Request::List => Reply::Catalog(
                self.0
                    .iter()
                    .map(|(&addr, v)| Peer {
                        addr,
                        files: v.files.clone(),
                    })
                    .collect(),
            ),
            _ => Reply::Error("expected tracker request".into()),
        }
    }
}

pub async fn run(listener: TcpListener) -> Result<()> {
    let index = Arc::new(Mutex::new(Index::default()));
    wire::serve(listener, move |mut stream, addr| {
        let index = index.clone();
        async move {
            let req = wire::recv(&mut stream).await?;
            let reply = index.lock().await.apply(addr, req, Instant::now());
            wire::send(&mut stream, &reply).await
        }
    })
    .await
}

pub async fn update(tracker: &str, listener: SocketAddr, req: Request) -> Result<()> {
    let mut stream = wire::connect(tracker).await?;
    let route = stream.local_addr()?.ip();
    ensure!(
        listener.ip() == route
            || (listener.ip().is_unspecified() && listener.is_ipv4() == route.is_ipv4()),
        "tracker route uses {route}, choose a matching --bind address"
    );
    ensure!(
        matches!(wire::exchange(&mut stream, req).await?, Reply::Ok),
        "expected tracker acknowledgement"
    );
    Ok(())
}

pub type Catalog = BTreeMap<Entry, Vec<SocketAddr>>;

pub async fn peers(tracker: &str) -> Result<Vec<Peer>> {
    let (_, Reply::Catalog(peers)) = wire::request(tracker, Request::List).await? else {
        bail!("expected tracker catalog")
    };
    Ok(peers)
}

pub async fn list(tracker: &str) -> Result<Catalog> {
    let peers = peers(tracker).await?;
    let mut catalog = Catalog::new();
    for peer in peers {
        for file in peer.files {
            ensure!(valid(&file.name), "invalid name in catalog");
            catalog.entry(file).or_default().push(peer.addr);
        }
    }
    for sources in catalog.values_mut() {
        sources.sort_unstable();
        sources.dedup();
    }
    Ok(catalog)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn registrations_replace_renew_and_expire() {
        let mut index = Index::default();
        let addr = "192.0.2.1:23000".parse().unwrap();
        let now = Instant::now();
        let register = |name: &str| Request::Register {
            port: 5000,
            files: vec![Entry {
                name: name.into(),
                size: 10,
            }],
        };
        index.apply(addr, register("old"), now);
        index.apply(addr, register("new"), now + RENEW);
        let Reply::Catalog(peers) = index.apply(addr, Request::List, now + LEASE) else {
            panic!()
        };
        assert_eq!(peers.len(), 1);
        assert_eq!(peers[0].addr.to_string(), "192.0.2.1:5000");
        assert_eq!(peers[0].files.len(), 1);
        assert_eq!(peers[0].files[0].name, "new");
        index.apply(addr, Request::List, now + RENEW + LEASE);
        assert!(index.0.is_empty());
    }
}
