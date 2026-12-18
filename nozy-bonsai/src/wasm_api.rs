//! Browser signer. The extension loads this WASM beside the Ironwood module.
//! Scanning and broadcast stay in the extension's lightwalletd client.

use crate::address::{receive_address, receive_commitment};
use crate::spend::{coin_paying, spend_payment, watch_transaction};
use wasm_bindgen::prelude::*;

fn fail(err: impl ToString) -> JsError {
    JsError::new(&err.to_string())
}

fn seed_from_phrase(mnemonic: &str) -> Result<Vec<u8>, JsError> {
    let phrase = mnemonic.trim();
    if phrase.is_empty() {
        return Err(JsError::new(
            "Unlock the wallet before opening the Agent desk.",
        ));
    }
    let parsed = bip39::Mnemonic::parse_in_normalized(bip39::Language::English, phrase)
        .map_err(|_| JsError::new("the recovery phrase could not be read"))?;
    Ok(parsed.to_seed("").to_vec())
}

fn raw_from_hex(raw_hex: &str) -> Result<Vec<u8>, JsError> {
    hex::decode(raw_hex.trim()).map_err(|_| JsError::new("the transaction hex could not be read"))
}

/// Mainnet `tu` address for this wallet phrase at the NU8 height lightwalletd reported.
#[wasm_bindgen]
pub fn bonsai_address(mnemonic: &str, nu8_height: u32) -> Result<String, JsError> {
    let seed = seed_from_phrase(mnemonic)?;
    receive_address(&seed, nu8_height).map_err(fail)
}

/// Bonsai outputs and inputs in one raw transaction, for this wallet phrase.
#[wasm_bindgen]
pub fn bonsai_watch(mnemonic: &str, nu8_height: u32, raw_hex: &str) -> Result<String, JsError> {
    let seed = seed_from_phrase(mnemonic)?;
    let raw = raw_from_hex(raw_hex)?;
    let commitment = receive_commitment(&seed, nu8_height).map_err(fail)?;
    let watched = watch_transaction(&raw, &commitment).map_err(fail)?;
    let received = watched
        .received
        .iter()
        .map(|output| {
            serde_json::json!({
                "txid": output.txid,
                "vout": output.vout,
                "zatoshis": output.zatoshis,
                "outpoint": output.outpoint,
            })
        })
        .collect::<Vec<_>>();
    let spent = watched
        .spent
        .iter()
        .map(|input| serde_json::json!({ "outpoint": input.outpoint }))
        .collect::<Vec<_>>();
    Ok(serde_json::json!({
        "txid": watched.txid,
        "received": received,
        "spent": spent,
    })
    .to_string())
}

/// Sign a payment to a mainnet `tu` address. The extension broadcasts the raw hex.
#[wasm_bindgen]
pub fn bonsai_pay(
    mnemonic: &str,
    nu8_height: u32,
    target_height: u32,
    raw_hex: &str,
    recipient: &str,
    amount_zatoshis: &str,
) -> Result<String, JsError> {
    let recipient = recipient.trim();
    if !recipient.starts_with("tu1") {
        return Err(JsError::new(
            "Enter a mainnet Bonsai address that starts with tu1.",
        ));
    }
    let amount: u64 = amount_zatoshis
        .trim()
        .parse()
        .map_err(|_| JsError::new("Enter an amount in zatoshis."))?;
    if amount == 0 {
        return Err(JsError::new("Enter an amount in zatoshis."));
    }
    let seed = seed_from_phrase(mnemonic)?;
    let raw = raw_from_hex(raw_hex)?;
    let commitment = receive_commitment(&seed, nu8_height).map_err(fail)?;
    let coin = coin_paying(&raw, &commitment).map_err(fail)?;
    let signed = spend_payment(
        &seed,
        nu8_height,
        target_height,
        &coin,
        0,
        recipient,
        amount,
    )
    .map_err(fail)?;
    Ok(serde_json::json!({
        "txid": signed.txid,
        "recipient": signed.recipient,
        "paidZatoshis": signed.paid_zatoshis,
        "feeZatoshis": signed.fee_zatoshis,
        "changeZatoshis": signed.change_zatoshis,
        "rawHex": hex::encode(signed.raw),
    })
    .to_string())
}
