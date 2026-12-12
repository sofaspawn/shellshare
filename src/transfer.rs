use std::{
    net::SocketAddr,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
    time::Duration,
};

use anyhow::{Context, Result, bail, ensure};
use tokio::{
    fs::{self, File},
    io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt},
    net::{TcpListener, TcpStream},
    time::timeout,
};

use crate::wire::{self, Entry, Reply, Request, valid};

const IDLE: Duration = Duration::from_secs(20);
const CHUNK: usize = 128 * 1024;

#[derive(Clone, Default)]
pub struct Progress(Arc<AtomicU64>);

impl Progress {
    pub fn bytes(&self) -> u64 {
        self.0.load(Ordering::Relaxed)
    }
}

// Scan in one blocking task. The picker also requests directory names.
pub fn entries(root: &Path, mut folders: Option<&mut Vec<String>>) -> Result<Vec<Entry>> {
    let mut files = Vec::new();
    let mut budget = wire::FRAME;
    for item in std::fs::read_dir(root)? {
        let item = item?;
        let Ok(name) = item.file_name().into_string() else { continue };
        let valid_file = valid(&name);
        if folders.is_none() && !valid_file {
            continue;
        }
        let meta = match item.metadata() {
            Err(e) if folders.is_some() || e.kind() == std::io::ErrorKind::NotFound => continue,
            result => result?,
        };
        if meta.is_file() && valid_file {
            let entry = Entry { name, size: meta.len() };
            if folders.is_none() {
                budget = budget.checked_sub(entry.cost()).context("too many shared files")?;
            }
            files.push(entry);
        } else if let Some(dirs) = folders.as_mut()
            && meta.is_dir()
            && !name.chars().any(char::is_control)
        {
            dirs.push(name);
        }
    }
    files.sort();
    Ok(files)
}

pub async fn scan(root: &Path) -> Result<Vec<Entry>> {
    let root = root.to_owned();
    tokio::task::spawn_blocking(move || entries(&root, None)).await?
}

async fn open(path: &Path) -> Result<(File, u64)> {
    ensure!(fs::symlink_metadata(path).await?.is_file(), "expected a regular file");
    let mut opts = fs::OpenOptions::new();
    opts.read(true);
    #[cfg(unix)]
    opts.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    let file = opts.open(path).await?;
    let meta = file.metadata().await?;
    ensure!(meta.is_file(), "expected a regular file");
    Ok((file, meta.len()))
}

// One bounded buffer in each direction. A short read is normal, premature EOF isn't.
async fn copy_exact(
    mut input: impl AsyncRead + Unpin,
    mut output: impl AsyncWrite + Unpin,
    mut left: u64,
    progress: &Progress,
) -> Result<blake3::Hash> {
    let mut buf = vec![0; CHUNK];
    let mut hash = blake3::Hasher::new();
    while left > 0 {
        let len = left.min(CHUNK as u64) as usize;
        let n = timeout(IDLE, input.read(&mut buf[..len])).await.context("read timeout")??;
        ensure!(n != 0, "truncated transfer ({left} bytes missing)");
        hash.update(&buf[..n]);
        timeout(IDLE, output.write_all(&buf[..n])).await.context("write timeout")??;
        left -= n as u64;
        progress.0.fetch_add(n as u64, Ordering::Relaxed);
    }
    output.flush().await?;
    Ok(hash.finalize())
}

async fn upload(mut stream: TcpStream, root: PathBuf, sent: Progress) -> Result<()> {
    let Request::Get(name) = wire::recv(&mut stream).await? else {
        return wire::send(&mut stream, &Reply::Error("expected Get".into())).await;
    };
    if !valid(&name) {
        return wire::send(&mut stream, &Reply::Error("invalid filename".into())).await;
    }
    let Ok((file, size)) = open(&root.join(name)).await else {
        return wire::send(&mut stream, &Reply::Error("file unavailable".into())).await;
    };
    wire::send(&mut stream, &Reply::File(size)).await?;
    let digest = copy_exact(file, &mut stream, size, &sent).await?;
    timeout(IDLE, stream.write_all(digest.as_bytes())).await??;
    Ok(())
}

pub async fn run(listener: TcpListener, root: PathBuf, sent: Progress) -> Result<()> {
    wire::serve(listener, move |stream, _| upload(stream, root.clone(), sent.clone())).await
}

async fn stage(root: &Path) -> Result<(File, tempfile::TempPath)> {
    fs::create_dir_all(root).await?;
    let root = root.to_owned();
    let tmp = tokio::task::spawn_blocking(move || tempfile::Builder::new().prefix(".shellshare-").tempfile_in(root))
        .await??;
    let (file, path) = tmp.into_parts();
    Ok((File::from_std(file), path))
}

async fn publish(file: File, temp: tempfile::TempPath, dest: &Path) -> Result<()> {
    file.sync_all().await?;
    drop(file);
    temp.persist_noclobber(dest).with_context(|| format!("cannot save {}", dest.display()))?;
    Ok(())
}

pub async fn import(source: &Path, root: &Path, progress: &Progress) -> Result<()> {
    let name = source.file_name().and_then(|s| s.to_str()).filter(|s| valid(s)).context("unsupported filename")?;
    let dest = root.join(name);
    let (input, size) = open(source).await?;
    if fs::try_exists(&dest).await? && fs::canonicalize(source).await? == fs::canonicalize(&dest).await? {
        return Ok(());
    }
    let (mut output, temp) = stage(root).await?;
    copy_exact(input, &mut output, size, progress).await?;
    publish(output, temp, &dest).await
}

async fn receive(addr: SocketAddr, entry: &Entry, output: &mut File, progress: &Progress) -> Result<()> {
    let (mut stream, Reply::File(size)) = wire::request(&addr.to_string(), Request::Get(entry.name.clone())).await?
    else {
        bail!("expected file header")
    };
    ensure!(size == entry.size, "size changed, refresh the catalog");
    let digest = copy_exact(&mut stream, output, size, progress).await?;
    let mut trailer = [0; 32];
    timeout(IDLE, stream.read_exact(&mut trailer)).await.context("checksum timeout")??;
    ensure!(digest.as_bytes() == &trailer, "checksum mismatch");
    Ok(())
}

pub async fn download(root: &Path, entry: &Entry, sources: &[SocketAddr], progress: &Progress) -> Result<()> {
    ensure!(valid(&entry.name), "invalid filename");
    let dest = root.join(&entry.name);
    ensure!(!fs::try_exists(&dest).await?, "{} already exists", dest.display());
    let mut last = None;
    for &addr in sources {
        progress.0.store(0, Ordering::Relaxed);
        let (mut output, temp) = stage(root).await?;
        match receive(addr, entry, &mut output, progress).await {
            Ok(()) => return publish(output, temp, &dest).await,
            Err(e) => last = Some(e.context(format!("from {addr}"))),
        }
    }
    Err(last.unwrap_or_else(|| anyhow::anyhow!("no sources")).context("all sources failed"))
}
