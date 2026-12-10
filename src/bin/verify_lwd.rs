//! Operator check: lightwalletd gRPC GetLightdInfo (chain tip + donation UA for Zec.rocks rewards).
//!
//! `verify_lwd probe <url>` skips the donation check and prints one machine-readable line
//! (for mixnet heartbeat scripts on Windows where `--probe` is awkward).

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let probe = args.first().is_some_and(|a| a == "probe");
    let url = if probe {
        args.get(1)
            .cloned()
            .unwrap_or_else(|| "http://127.0.0.1:9067".to_string())
    } else {
        args.first()
            .cloned()
            .unwrap_or_else(|| "http://127.0.0.1:9067".to_string())
    };

    let started = std::time::Instant::now();
    let mut client = zeaking::lwd::connect_lightwalletd(&url).await?;
    use zeaking::lwd::proto::Empty;
    let info = client.get_lightd_info(Empty {}).await?.into_inner();
    let ms = started.elapsed().as_millis();

    if probe {
        let backend = info.zcashd_subversion.trim();
        if backend.is_empty() {
            println!(
                "grpc_probe ok=1 url={url} chain={} height={} version={} ms={ms}",
                info.chain_name, info.block_height, info.version
            );
        } else {
            println!(
                "grpc_probe ok=1 url={url} chain={} height={} version={} backend={backend} ms={ms}",
                info.chain_name, info.block_height, info.version
            );
        }
        return Ok(());
    }

    println!("lightwalletd_url: {}", url);
    println!("version: {}", info.version);
    println!("chain_name: {}", info.chain_name);
    println!("block_height: {}", info.block_height);
    println!("estimated_height: {}", info.estimated_height);
    if !info.zcashd_subversion.is_empty() {
        println!("backend: {}", info.zcashd_subversion);
    }

    let donation = info.donation_address.trim();
    if donation.is_empty() {
        eprintln!("donation_address: MISSING (add --donation-address to lightwalletd for Zec.rocks rewards)");
        std::process::exit(2);
    }
    println!("donation_address: {}", donation);
    if !donation.starts_with("u1") && !donation.starts_with("zu1") {
        eprintln!(
            "warn: donation address should be a unified address (zu1... or u1...) with an Orchard receiver"
        );
    }
    Ok(())
}
