use std::{future::Future, net::SocketAddr, time::Duration};

use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use tokio::{
    io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt},
    net::{TcpListener, TcpStream},
    task::JoinSet,
    time::timeout,
};

pub const FRAME: usize = 1024 * 1024;
pub const CONTROL: Duration = Duration::from_secs(5);
const MAGIC: &[u8; 4] = b"SSH1";

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq, PartialOrd, Ord)]
pub struct Entry {
    pub name: String,
    pub size: u64,
}

#[derive(Debug, Deserialize, Serialize)]
pub struct Peer {
    pub addr: SocketAddr,
    pub files: Vec<Entry>,
}

#[derive(Debug, Deserialize, Serialize)]
pub enum Request {
    Register { port: u16, files: Vec<Entry> },
    Leave { port: u16 },
    List,
    Get(String),
}

#[derive(Debug, Deserialize, Serialize)]
pub enum Reply {
    Ok,
    Catalog(Vec<Peer>),
    File(u64),
    Error(String),
}

pub fn valid(name: &str) -> bool {
    !matches!(name, "" | "." | "..")
        && name.len() <= 255
        && !name.contains(['/', '\\', ':'])
        && !name.chars().any(char::is_control)
        && !name.starts_with(".shellshare-")
}

pub async fn send(w: &mut (impl AsyncWrite + Unpin), msg: &impl Serialize) -> Result<()> {
    let data = serde_json::to_vec(msg)?;
    ensure!(data.len() <= FRAME, "message exceeds 1 MiB");
    timeout(CONTROL, async {
        w.write_all(MAGIC).await?;
        w.write_u32(data.len() as u32).await?;
        w.write_all(&data).await
    })
    .await
    .context("sending frame timed out")??;
    Ok(())
}

pub async fn recv<T: DeserializeOwned>(r: &mut (impl AsyncRead + Unpin)) -> Result<T> {
    timeout(CONTROL, async {
        let mut magic = [0; 4];
        r.read_exact(&mut magic).await?;
        ensure!(&magic == MAGIC, "incompatible protocol");
        let len = r.read_u32().await? as usize;
        ensure!(len <= FRAME, "oversized message");
        let mut data = vec![0; len];
        r.read_exact(&mut data).await?;
        Ok(serde_json::from_slice(&data)?)
    })
    .await
    .context("reading frame timed out")?
}

pub async fn request(addr: &str, msg: Request) -> Result<(TcpStream, Reply)> {
    let mut stream = connect(addr).await?;
    let reply = exchange(&mut stream, msg).await?;
    Ok((stream, reply))
}

pub async fn connect(addr: &str) -> Result<TcpStream> {
    let stream = timeout(CONTROL, TcpStream::connect(addr))
        .await
        .context("connect timeout")??;
    stream.set_nodelay(true)?;
    Ok(stream)
}

pub async fn exchange(stream: &mut TcpStream, msg: Request) -> Result<Reply> {
    send(stream, &msg).await?;
    match recv(stream).await? {
        Reply::Error(e) => anyhow::bail!("{}", e.escape_debug()),
        reply => Ok(reply),
    }
}

// A full worker set leaves new connections in the kernel's bounded backlog.
pub async fn serve<F: Future<Output = Result<()>> + Send + 'static>(
    listener: TcpListener,
    handle: impl Fn(TcpStream, SocketAddr) -> F,
) -> Result<()> {
    let mut jobs = JoinSet::new();
    loop {
        tokio::select! {
            Some(result) = jobs.join_next(), if !jobs.is_empty() => { result?; }
            incoming = listener.accept(), if jobs.len() < 32 => {
                let (stream, addr) = incoming?;
                let job = handle(stream, addr);
                jobs.spawn(async move {
                    // Protocol errors and disconnects are scoped to this connection.
                    let _ = job.await;
                });
            }
        }
    }
}
