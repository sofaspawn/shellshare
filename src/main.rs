use iroh::Endpoint;
use iroh::protocol::Router;
use iroh_blobs::net_protocol::Blobs;

#[tokio::main]
async fn main() -> anyhow::Result<()>{
    let endpoint = Endpoint::builder().discovery_n0().bind().await?;
    let blobs = Blobs::memory().build(&endpoint);
    let router = Router::builder(endpoint).accept(iroh_blobs::ALPN, blobs.clone()).spawn();

    println!("Shutting down.");
    router.shutdown().await?;
    Ok(())
}
