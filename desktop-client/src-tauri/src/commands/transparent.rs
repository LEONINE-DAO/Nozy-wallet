//! NU8 testnet faucet and shield-to-self. Mainnet send and receive stay shielded-only.

use crate::error::TauriError;
use crate::session::load_session_wallet;
use nozy::{load_config, request_nu8_faucet, shield_testnet_transparent_balance, ZebraClient};
use serde::Serialize;
use tauri::command;
use zcash_protocol::consensus::NetworkType;

const SPENDABLE_CONFIRMATIONS: u32 = 6;

#[derive(Debug, Serialize)]
pub struct TestnetTransparentStatus {
    pub enabled: bool,
    pub address: String,
    pub confirmed_zatoshis: u64,
    pub pending_zatoshis: u64,
    pub confirmations: u32,
    pub spendable: bool,
    pub message: String,
}

#[derive(Debug, Serialize)]
pub struct TestnetFaucetResponse {
    pub address: String,
    pub txid: String,
    pub value_zatoshis: u64,
    pub message: String,
}

#[derive(Debug, Serialize)]
pub struct TestnetShieldResponse {
    pub txid: String,
    pub transparent_address: String,
    pub recipient: String,
    pub fee_zatoshis: u64,
    pub shielded_value_zatoshis: u64,
    pub expiry_height: u32,
    pub message: String,
}

fn require_testnet() -> Result<(), TauriError> {
    let config = load_config();
    if config.network == "testnet" {
        Ok(())
    } else {
        Err(TauriError {
            message: "The NU8 faucet and transparent shield are for the testnet wallet.".into(),
            code: Some("NOT_TESTNET".into()),
        })
    }
}

#[command]
pub async fn get_testnet_transparent_status() -> Result<TestnetTransparentStatus, TauriError> {
    if load_config().network != "testnet" {
        return Ok(TestnetTransparentStatus {
            enabled: false,
            address: String::new(),
            confirmed_zatoshis: 0,
            pending_zatoshis: 0,
            confirmations: 0,
            spendable: false,
            message: String::new(),
        });
    }
    let wallet = load_session_wallet(None).await?;
    let address = wallet
        .transparent_p2pkh_address(NetworkType::Test)
        .map_err(TauriError::from)?;
    let zebra = ZebraClient::from_config(&load_config());
    let tip = zebra.get_best_block_height().await.unwrap_or(0);
    let utxos = zebra
        .get_transparent_utxos(&address)
        .await
        .map_err(TauriError::from)?;
    let confirmed_zatoshis = utxos.iter().map(|utxo| utxo.value_zatoshis).sum();
    let confirmations = utxos
        .iter()
        .map(|utxo| tip.saturating_sub(utxo.height).saturating_add(1))
        .min()
        .unwrap_or(0);
    let pending_zatoshis = pending_transparent_zatoshis(&zebra, &address).await;
    let spendable = confirmed_zatoshis > 0 && confirmations >= SPENDABLE_CONFIRMATIONS;
    let message = if spendable {
        format!(
            "{:.8} TAZ is confirmed. Shield it into this wallet before Send.",
            confirmed_zatoshis as f64 / 100_000_000.0
        )
    } else if confirmed_zatoshis > 0 {
        format!(
            "{:.8} TAZ has {confirmations} confirmation(s). The faucet is spendable after {SPENDABLE_CONFIRMATIONS}.",
            confirmed_zatoshis as f64 / 100_000_000.0
        )
    } else if pending_zatoshis > 0 {
        format!(
            "{:.8} TAZ is in the mempool. It can be shielded after {SPENDABLE_CONFIRMATIONS} confirmations.",
            pending_zatoshis as f64 / 100_000_000.0
        )
    } else {
        "No transparent coins yet. Request the NU8 faucet, then shield them into this wallet."
            .into()
    };
    Ok(TestnetTransparentStatus {
        enabled: true,
        address,
        confirmed_zatoshis,
        pending_zatoshis,
        confirmations,
        spendable,
        message,
    })
}

async fn pending_transparent_zatoshis(zebra: &ZebraClient, address: &str) -> u64 {
    let rows: Result<Vec<serde_json::Value>, _> = zebra
        .call_rpc(
            "getaddressmempool",
            serde_json::json!([{ "addresses": [address] }]),
        )
        .await;
    match rows {
        Ok(rows) => rows
            .iter()
            .filter_map(|row| row.get("satoshis").and_then(|value| value.as_u64()))
            .sum(),
        Err(_) => 0,
    }
}

#[command]
pub async fn request_testnet_faucet() -> Result<TestnetFaucetResponse, TauriError> {
    require_testnet()?;
    let wallet = load_session_wallet(None).await?;
    let address = wallet
        .transparent_p2pkh_address(NetworkType::Test)
        .map_err(TauriError::from)?;
    let grant = request_nu8_faucet(&address)
        .await
        .map_err(TauriError::from)?;
    Ok(TestnetFaucetResponse {
        address,
        txid: grant.txid.clone(),
        value_zatoshis: grant.value_zatoshis,
        message: format!(
            "Faucet paid {:.8} TAZ. Shield it after {} confirmations.",
            grant.value_zatoshis as f64 / 100_000_000.0,
            SPENDABLE_CONFIRMATIONS
        ),
    })
}

#[command]
pub async fn shield_testnet_transparent() -> Result<TestnetShieldResponse, TauriError> {
    require_testnet()?;
    let wallet = load_session_wallet(None).await?;
    let zebra = ZebraClient::from_config(&load_config());
    let shielded = shield_testnet_transparent_balance(&wallet, &zebra)
        .await
        .map_err(TauriError::from)?;
    Ok(TestnetShieldResponse {
        txid: shielded.txid.clone(),
        transparent_address: shielded.transparent_address,
        recipient: shielded.recipient,
        fee_zatoshis: shielded.fee_zatoshis,
        shielded_value_zatoshis: shielded.shielded_value_zatoshis,
        expiry_height: shielded.expiry_height,
        message: format!(
            "Shielded {:.8} TAZ into this wallet. Sync after it confirms.",
            shielded.shielded_value_zatoshis as f64 / 100_000_000.0
        ),
    })
}
