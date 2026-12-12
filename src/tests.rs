use super::*;
use std::{fs, net::SocketAddr};
use tempfile::tempdir;
use tokio::io::{AsyncWriteExt, duplex};
use wire::Reply;

async fn listen() -> (TcpListener, SocketAddr) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    (listener, addr)
}

#[tokio::test]
async fn fragmented_frames_preserve_boundaries_and_reject_bad_lengths() -> Result<()> {
    let (mut tx, mut rx) = duplex(1);
    tokio::spawn(async move {
        wire::send(&mut tx, &Request::Get("a|b,c".into()))
            .await
            .unwrap();
        wire::send(&mut tx, &Request::List).await.unwrap();
        tx.write_all(b"SSH1\xff\xff\xff\xff").await.unwrap();
    });
    assert!(matches!(wire::recv(&mut rx).await?, Request::Get(s) if s=="a|b,c"));
    assert!(matches!(wire::recv(&mut rx).await?, Request::List));
    assert!(wire::recv::<Request>(&mut rx).await.is_err());
    Ok(())
}

#[tokio::test]
async fn large_catalog_register_list_leave() -> Result<()> {
    let (listener, addr) = listen().await;
    tokio::spawn(tracker::run(listener));
    let tracker = &addr.to_string();
    let files: Vec<_> = (0..1000)
        .map(|size| Entry {
            name: format!("a|b,{size:04}"),
            size,
        })
        .collect();
    for port in [5000, 5001] {
        tracker::update(
            tracker,
            addr,
            Request::Register {
                port,
                files: files.clone(),
            },
        )
        .await?;
    }
    let listing = tracker::list(tracker).await?;
    assert_eq!(listing.len(), files.len());
    assert_eq!(listing[&files[999]].len(), 2);
    tracker::update(tracker, addr, Request::Leave { port: 5000 }).await?;
    assert_eq!(tracker::list(tracker).await?[&files[0]].len(), 1);
    Ok(())
}

#[tokio::test]
async fn concurrent_binary_and_empty_files_no_clobber() -> Result<()> {
    let root = tempdir()?;
    let dest = tempdir()?;
    let mut data = b"ERROR\0\xff".to_vec();
    data.extend((0..1_000_003).map(|i| i as u8));
    fs::write(root.path().join("a|b, 中"), &data)?;
    fs::write(root.path().join("empty"), [])?;
    let files = transfer::scan(root.path()).await?;
    let (listener, addr) = listen().await;
    let sent = Progress::default();
    tokio::spawn(transfer::run(listener, root.path().into(), sent.clone()));
    let meter = Progress::default();
    let sources = [addr];
    let (a, b) = tokio::join!(
        transfer::download(dest.path(), &files[0], &sources, &meter),
        transfer::download(dest.path(), &files[1], &sources, &meter)
    );
    a?;
    b?;
    assert_eq!(sent.bytes(), data.len() as u64);
    assert_eq!(fs::read(dest.path().join("a|b, 中"))?, data);
    assert_eq!(fs::metadata(dest.path().join("empty"))?.len(), 0);
    fs::write(dest.path().join("empty"), b"keep")?;
    assert!(
        transfer::download(dest.path(), &files[1], &sources, &meter)
            .await
            .is_err()
    );
    assert_eq!(fs::read(dest.path().join("empty"))?, b"keep");
    Ok(())
}

async fn fake(payload: &'static [u8]) -> SocketAddr {
    let (listener, addr) = listen().await;
    tokio::spawn(async move {
        let (mut s, _) = listener.accept().await.unwrap();
        let _: Request = wire::recv(&mut s).await.unwrap();
        wire::send(&mut s, &Reply::File(3)).await.unwrap();
        s.write_all(payload).await.unwrap();
    });
    addr
}

#[tokio::test]
async fn truncated_or_corrupt_sources_clean_up_and_retry() -> Result<()> {
    let dest = tempdir()?;
    let entry = Entry {
        name: "test".into(),
        size: 3,
    };
    let progress = Progress::default();
    for bad in [fake(b"x").await, fake(&[0; 35]).await] {
        assert!(
            transfer::download(dest.path(), &entry, &[bad], &progress)
                .await
                .is_err()
        );
        assert_eq!(fs::read_dir(dest.path())?.count(), 0);
    }
    let root = tempdir()?;
    fs::write(root.path().join("test"), b"abc")?;
    let (listener, addr) = listen().await;
    tokio::spawn(transfer::run(
        listener,
        root.path().into(),
        Progress::default(),
    ));
    transfer::download(dest.path(), &entry, &[fake(b"ab").await, addr], &progress).await?;
    assert_eq!(fs::read(dest.path().join("test"))?, b"abc");
    assert_eq!(progress.bytes(), 3);
    Ok(())
}

#[cfg(unix)]
#[tokio::test]
async fn reject_paths_symlinks_and_staging_files() -> Result<()> {
    let root = tempdir()?;
    let share = root.path().join("share");
    fs::create_dir(&share)?;
    fs::write(root.path().join("secret"), b"secret")?;
    std::os::unix::fs::symlink("../secret", share.join("link"))?;
    fs::write(share.join(".shellshare-temp"), b"partial")?;
    assert!(transfer::scan(&share).await?.is_empty());
    let (listener, addr) = listen().await;
    tokio::spawn(transfer::run(listener, share, Progress::default()));
    for name in [
        "../secret",
        "link",
        "/secret",
        "..\\secret",
        ".shellshare-temp",
        "a\nb",
    ] {
        assert!(
            wire::request(&addr.to_string(), Request::Get(name.into()))
                .await
                .is_err()
        );
    }
    Ok(())
}

#[tokio::test]
async fn cancel_stalled_download_removes_partial_file() -> Result<()> {
    let dest = tempdir()?;
    let (listener, addr) = listen().await;
    let entry = Entry {
        name: "partial".into(),
        size: 100,
    };
    let root = dest.path().to_owned();
    let task = tokio::spawn(async move {
        transfer::download(&root, &entry, &[addr], &Progress::default()).await
    });
    let (mut stream, _) = timeout(Duration::from_secs(3), listener.accept()).await??;
    let _: Request = wire::recv(&mut stream).await?;
    wire::send(&mut stream, &Reply::File(100)).await?;
    stream.write_all(b"part").await?;
    assert_eq!(fs::read_dir(dest.path())?.count(), 1);
    task.abort();
    assert!(task.await.unwrap_err().is_cancelled());
    assert_eq!(fs::read_dir(dest.path())?.count(), 0);
    Ok(())
}
