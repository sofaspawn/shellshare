use iroh::Endpoint;
use iroh::protocol::Router;
use iroh_blobs::net_protocol::Blobs;

#[tokio::main]
async fn main() -> anyhow::Result<()>{
    let endpoint = Endpoint::builder().discovery_n0().bind().await?;
    let blobs = Blobs::memory().build(&endpoint);
    let router = Router::builder(endpoint).accept(iroh_blobs::ALPN, blobs.clone()).spawn();

    let blobs_client = blobs.client();
    let args: Vec<String> = std::env::args().skip(1).collect();

    let args_refs = args.iter().map(String::as_str).collect::<Vec<_>>();
    match args_refs.as_slice(){
        ["send", filename] => {
            todo!();
        }
        ["receive", filename] => {
            todo!();
        }
        _ => {
            println!("Couldn't parse command line arguements.");
        }
    }

    println!("Shutting down.");
    router.shutdown().await?;
    Ok(())
}

