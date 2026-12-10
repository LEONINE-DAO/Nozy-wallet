//! Throwaway Bonsai receiver. Do not pass a seed that holds real funds.

use nozy_bonsai::{parse_manifest, receive_address, BonsaiNetwork, MANIFEST_URL};
use std::env;
use std::io::Read;
use std::process::ExitCode;

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("{err}");
            ExitCode::from(1)
        }
    }
}

fn run() -> Result<(), String> {
    let mut args = env::args().skip(1);
    match args.next().as_deref() {
        Some("manifest") => {
            let body = fetch_manifest()?;
            let network = parse_manifest(&body).map_err(|err| err.to_string())?;
            print_network(&network);
            Ok(())
        }
        Some("address") => {
            let body = fetch_manifest()?;
            let network = parse_manifest(&body).map_err(|err| err.to_string())?;
            let seed = seed_from_env()?;
            let address =
                receive_address(&seed, network.nu8_height).map_err(|err| err.to_string())?;
            println!("{address}");
            eprintln!(
                "generation {} {} at NU8 height {}. Throwaway seed only.",
                network.generation, network.name, network.nu8_height
            );
            Ok(())
        }
        _ => Err("usage: nozy-bonsai manifest | nozy-bonsai address\n\
             address reads NOZY_BONSAI_SEED_HEX (64 hex characters) and does not print it."
            .into()),
    }
}

fn print_network(network: &BonsaiNetwork) {
    println!("name:        {}", network.name);
    println!("generation:  {}", network.generation);
    println!("magic:       {}", network.magic);
    println!("nu8 height:  {}", network.nu8_height);
    println!("lightwalletd: {}", network.grpc);
    println!("rpc:         {}", network.rpc);
    println!("faucet:      {}", network.faucet);
}

fn fetch_manifest() -> Result<String, String> {
    let mut response = reqwest::blocking::get(MANIFEST_URL)
        .map_err(|err| format!("manifest request failed: {err}"))?;
    if !response.status().is_success() {
        return Err(format!("manifest returned HTTP {}", response.status()));
    }
    let mut body = String::new();
    response
        .read_to_string(&mut body)
        .map_err(|err| format!("manifest body: {err}"))?;
    Ok(body)
}

fn seed_from_env() -> Result<[u8; 32], String> {
    let hex_seed = env::var("NOZY_BONSAI_SEED_HEX").map_err(|_| {
        "set NOZY_BONSAI_SEED_HEX to 64 hex characters from a throwaway seed".to_string()
    })?;
    let bytes = hex::decode(hex_seed.trim()).map_err(|err| format!("seed hex: {err}"))?;
    let seed: [u8; 32] = bytes
        .try_into()
        .map_err(|_| "NOZY_BONSAI_SEED_HEX must be exactly 32 bytes".to_string())?;
    Ok(seed)
}
