//! Mainnet Bonsai receiver. The seed is the wallet seed and is not printed.

use nozy_bonsai::{
    block_count, broadcast, coin_paying, nu8_activation_height, public_mainnet, raw_transaction,
    receive_address, receive_commitment, spend_coin, spend_payment, watch_transaction,
    BonsaiNetwork, PUBLIC_TESTNET_RPC, SPENDABLE_CONFIRMATIONS,
};
use std::env;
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
            let rpc = rpc_from_env();
            let height = nu8_activation_height(&rpc).unwrap_or(0);
            let network = public_mainnet(height);
            print_network(&network);
            if height == 0 {
                eprintln!(
                    "No NU8 height from {rpc}. Start Zakura 1.9.3 or set NOZY_BONSAI_NU8_HEIGHT."
                );
            }
            Ok(())
        }
        Some("address") => {
            let network = load_network()?;
            let seed = seed_from_env()?;
            let address = receive_address(&seed, network.nu8_height).map_err(|err| err.to_string())?;
            println!("{address}");
            eprintln!(
                "generation {} {} at NU8 height {}.",
                network.generation, network.name, network.nu8_height
            );
            Ok(())
        }
        Some("faucet") => Err(
            "Mainnet has no Bonsai faucet. Send ZEC to the tu address, then pay with nozy-bonsai pay."
                .into(),
        ),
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
                "generation {} {} ZIP 248 v7.",
                network.generation, network.name
            );
            Ok(())
        }
        Some("watch") => {
            let raw_hex = args
                .next()
                .ok_or_else(|| "usage: nozy-bonsai watch <raw-tx-hex>".to_string())?;
            let network = load_network()?;
            let seed = seed_from_env()?;
            let raw = hex::decode(raw_hex.trim())
                .map_err(|_| "the transaction hex could not be read".to_string())?;
            let commitment =
                receive_commitment(&seed, network.nu8_height).map_err(|err| err.to_string())?;
            let watched = watch_transaction(&raw, &commitment).map_err(|err| err.to_string())?;
            let received = watched
                .received
                .iter()
                .map(|output| {
                    format!(
                        "{{\"txid\":\"{}\",\"vout\":{},\"zatoshis\":{},\"outpoint\":\"{}\"}}",
                        output.txid, output.vout, output.zatoshis, output.outpoint
                    )
                })
                .collect::<Vec<_>>()
                .join(",");
            let spent = watched
                .spent
                .iter()
                .map(|input| format!("{{\"outpoint\":\"{}\"}}", input.outpoint))
                .collect::<Vec<_>>()
                .join(",");
            println!(
                "{{\"txid\":\"{}\",\"received\":[{received}],\"spent\":[{spent}]}}",
                watched.txid
            );
            Ok(())
        }
        Some("pay") => {
            let raw_hex = args
                .next()
                .ok_or_else(|| "usage: nozy-bonsai pay <raw-tx-hex> <tu-address> <zatoshis>".to_string())?;
            let recipient = args
                .next()
                .ok_or_else(|| "usage: nozy-bonsai pay <raw-tx-hex> <tu-address> <zatoshis>".to_string())?;
            let amount = args
                .next()
                .ok_or_else(|| "usage: nozy-bonsai pay <raw-tx-hex> <tu-address> <zatoshis>".to_string())?
                .parse::<u64>()
                .map_err(|_| "the amount is zatoshis".to_string())?;
            let network = load_network()?;
            let seed = seed_from_env()?;
            let raw = hex::decode(raw_hex.trim())
                .map_err(|_| "the transaction hex could not be read".to_string())?;
            let target = env::var("NOZY_BONSAI_TARGET_HEIGHT")
                .map_err(|_| "set NOZY_BONSAI_TARGET_HEIGHT to the next block height".to_string())?
                .trim()
                .parse::<u32>()
                .map_err(|_| "NOZY_BONSAI_TARGET_HEIGHT is a block height".to_string())?;
            let commitment =
                receive_commitment(&seed, network.nu8_height).map_err(|err| err.to_string())?;
            let coin = coin_paying(&raw, &commitment).map_err(|err| err.to_string())?;
            let signed = spend_payment(
                &seed,
                network.nu8_height,
                target,
                &coin,
                0,
                &recipient,
                amount,
            )
            .map_err(|err| err.to_string())?;
            println!(
                "{{\"txid\":\"{}\",\"recipient\":\"{}\",\"paidZatoshis\":{},\"feeZatoshis\":{},\"changeZatoshis\":{},\"rawHex\":\"{}\"}}",
                signed.txid,
                signed.recipient,
                signed.paid_zatoshis,
                signed.fee_zatoshis,
                signed.change_zatoshis,
                hex::encode(signed.raw)
            );
            Ok(())
        }
        Some("sign") => {
            let raw_hex = args
                .next()
                .ok_or_else(|| "usage: nozy-bonsai sign <raw-tx-hex>".to_string())?;
            let network = load_network()?;
            let seed = seed_from_env()?;
            let raw = hex::decode(raw_hex.trim()).map_err(|_| {
                "the faucet transaction hex could not be read".to_string()
            })?;
            let target = env::var("NOZY_BONSAI_TARGET_HEIGHT")
                .map_err(|_| "set NOZY_BONSAI_TARGET_HEIGHT to the next block height".to_string())?
                .trim()
                .parse::<u32>()
                .map_err(|_| "NOZY_BONSAI_TARGET_HEIGHT is a block height".to_string())?;
            let commitment =
                receive_commitment(&seed, network.nu8_height).map_err(|err| err.to_string())?;
            let coin = coin_paying(&raw, &commitment).map_err(|err| err.to_string())?;
            let signed = spend_coin(&seed, network.nu8_height, target, &coin, 0, 1)
                .map_err(|err| err.to_string())?;
            println!(
                "{{\"txid\":\"{}\",\"recipient\":\"{}\",\"paidZatoshis\":{},\"feeZatoshis\":{},\"rawHex\":\"{}\"}}",
                signed.txid,
                signed.recipient,
                signed.paid_zatoshis,
                signed.fee_zatoshis,
                hex::encode(signed.raw)
            );
            eprintln!(
                "generation {} {} ZIP 248 v7. Signed only. Not broadcast.",
                network.generation, network.name
            );
            Ok(())
        }
        _ => Err(
            "usage: nozy-bonsai manifest | nozy-bonsai address | nozy-bonsai watch <raw-tx-hex> | nozy-bonsai pay <raw-tx-hex> <tu-address> <zatoshis> | nozy-bonsai sign <raw-tx-hex>\n\
             address, watch, pay, and sign read NOZY_BONSAI_SEED_HEX and do not print it.\n\
             pay and sign also read NOZY_BONSAI_TARGET_HEIGHT. They print a signed transaction and do not broadcast.\n\
             NOZY_BONSAI_NU8_HEIGHT is the activation height lightwalletd reported. Mainnet has no public JSON-RPC."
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
    let rpc = rpc_from_env();
    let height = if let Ok(raw) = env::var("NOZY_BONSAI_NU8_HEIGHT") {
        raw.trim()
            .parse::<u32>()
            .map_err(|_| "NOZY_BONSAI_NU8_HEIGHT is a block height".to_string())?
    } else {
        nu8_activation_height(&rpc).map_err(|err| {
            format!(
                "this node did not report an NU8 activation height ({err}). \
                 Set NOZY_BONSAI_RPC to your Zakura node, or NOZY_BONSAI_NU8_HEIGHT to the height it reports."
            )
        })?
    };
    if height <= 3_543_405 {
        return Err("NU8 height must be above the previous mainnet upgrade".into());
    }
    let _ = rpc;
    Ok(public_mainnet(height))
}

fn rpc_from_env() -> String {
    env::var("NOZY_BONSAI_RPC").unwrap_or_else(|_| PUBLIC_TESTNET_RPC.to_string())
}

fn seed_from_env() -> Result<Vec<u8>, String> {
    let hex_seed = env::var("NOZY_BONSAI_SEED_HEX")
        .map_err(|_| "set NOZY_BONSAI_SEED_HEX to the wallet seed, hex encoded".to_string())?;
    let bytes = hex::decode(hex_seed.trim()).map_err(|err| format!("seed hex: {err}"))?;
    if !(32..=252).contains(&bytes.len()) {
        return Err("NOZY_BONSAI_SEED_HEX must be 32 to 252 bytes".into());
    }
    Ok(bytes)
}
