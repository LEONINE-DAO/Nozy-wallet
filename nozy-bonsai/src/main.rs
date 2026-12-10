//! Throwaway Bonsai receiver. Do not pass a seed that holds real funds.

use nozy_bonsai::{
    block_count, broadcast, coin_paying, parse_manifest, raw_transaction, receive_address,
    receive_commitment, request_grant, spend_coin, BonsaiNetwork, MANIFEST_URL,
    SPENDABLE_CONFIRMATIONS,
};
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
            let network = load_network()?;
            print_network(&network);
            Ok(())
        }
        Some("address") => {
            let network = load_network()?;
            let seed = seed_from_env()?;
            let address = receive_address(&seed, network.nu8_height).map_err(|err| err.to_string())?;
            println!("{address}");
            eprintln!(
                "generation {} {} at NU8 height {}. Throwaway seed only.",
                network.generation, network.name, network.nu8_height
            );
            Ok(())
        }
        Some("faucet") => {
            let network = load_network()?;
            let seed = seed_from_env()?;
            let address = receive_address(&seed, network.nu8_height).map_err(|err| err.to_string())?;
            let grant = request_grant(&network.faucet, &address).map_err(|err| err.to_string())?;
            println!("address: {}", address);
            println!("txid:    {}", grant.txid);
            println!("zatoshis: {}", grant.value_zatoshis);
            eprintln!(
                "generation {} {}. The coin spends after {} confirmations. Throwaway seed only.",
                network.generation, network.name, SPENDABLE_CONFIRMATIONS
            );
            Ok(())
        }
        Some("spend") => {
            let txid = args
                .next()
                .ok_or_else(|| "usage: nozy-bonsai spend <faucet-txid>".to_string())?;
            if hex::decode(txid.trim()).map(|bytes| bytes.len() != 32).unwrap_or(true) {
                return Err("the faucet txid is 64 hex characters".into());
            }
            let network = load_network()?;
            let seed = seed_from_env()?;
            let chain = raw_transaction(&network.rpc, txid.trim()).map_err(|err| err.to_string())?;
            if chain.confirmations < SPENDABLE_CONFIRMATIONS {
                return Err(format!(
                    "the faucet transaction has {} confirmations. It spends after {}.",
                    chain.confirmations, SPENDABLE_CONFIRMATIONS
                ));
            }
            let from = receive_address(&seed, network.nu8_height).map_err(|err| err.to_string())?;
            let commitment =
                receive_commitment(&seed, network.nu8_height).map_err(|err| err.to_string())?;
            let coin = coin_paying(&chain.raw, &commitment).map_err(|err| err.to_string())?;
            let tip = block_count(&network.rpc).map_err(|err| err.to_string())?;
            let signed = spend_coin(&seed, network.nu8_height, tip.saturating_add(1), &coin, 0, 1)
                .map_err(|err| err.to_string())?;
            let broadcast_txid = broadcast(&network.rpc, &signed.raw).map_err(|err| err.to_string())?;
            println!("spent from: {}", from);
            println!("paid to:    {}", signed.recipient);
            println!("txid:       {}", broadcast_txid);
            println!("zatoshis:   {}", signed.paid_zatoshis);
            println!("fee:        {}", signed.fee_zatoshis);
            eprintln!(
                "generation {} {} ZIP 248 v7. Throwaway seed only.",
                network.generation, network.name
            );
            Ok(())
        }
        _ => Err(
            "usage: nozy-bonsai manifest | nozy-bonsai address | nozy-bonsai faucet | nozy-bonsai spend <faucet-txid>\n\
             address, faucet, and spend read NOZY_BONSAI_SEED_HEX (64 hex characters) and do not print it."
                .into(),
        ),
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

fn load_network() -> Result<BonsaiNetwork, String> {
    let body = fetch_manifest()?;
    parse_manifest(&body).map_err(|err| err.to_string())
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
