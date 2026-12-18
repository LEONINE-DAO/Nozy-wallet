//! C entry points for the iOS static library.
//!
//! The Ironwood wallet links this library beside `nozy-ffi`. It does not
//! depend on it in Cargo, because the Zakura pins and the Ironwood pins
//! cannot share one resolve.

use crate::error::BonsaiError;
use std::ffi::{CStr, CString};
use std::os::raw::c_char;

fn seed_bytes(seed_hex: &str) -> Result<Vec<u8>, BonsaiError> {
    let bytes = hex::decode(seed_hex.trim()).map_err(|_| BonsaiError::SeedLength)?;
    if (32..=252).contains(&bytes.len()) {
        Ok(bytes)
    } else {
        Err(BonsaiError::SeedLength)
    }
}

fn json_result(result: Result<serde_json::Value, String>) -> String {
    match result {
        Ok(value) => serde_json::json!({ "ok": true, "result": value }).to_string(),
        Err(error) => serde_json::json!({ "ok": false, "error": error }).to_string(),
    }
}

fn owned(text: String) -> *mut c_char {
    CString::new(text.replace('\0', ""))
        .unwrap_or_else(|_| CString::new("").expect("empty string"))
        .into_raw()
}

fn read_str(ptr: *const c_char) -> Result<String, String> {
    if ptr.is_null() {
        return Err("missing text".into());
    }
    unsafe { CStr::from_ptr(ptr) }
        .to_str()
        .map(|text| text.to_string())
        .map_err(|_| "text was not utf-8".into())
}

pub(crate) fn address_for(seed_hex: &str, nu8_height: u32) -> Result<String, String> {
    let seed = seed_bytes(seed_hex).map_err(|err| err.to_string())?;
    crate::receive_address(&seed, nu8_height).map_err(|err| err.to_string())
}

pub(crate) fn faucet_for(seed_hex: &str, nu8_height: u32) -> Result<serde_json::Value, String> {
    let address = address_for(seed_hex, nu8_height)?;
    let grant = crate::request_grant(crate::PUBLIC_TESTNET_FAUCET, &address)
        .map_err(|err| err.to_string())?;
    Ok(serde_json::json!({
        "address": address,
        "txid": grant.txid,
        "zatoshis": grant.value_zatoshis,
    }))
}

pub(crate) fn watch_for(
    seed_hex: &str,
    nu8_height: u32,
    raw_tx: &[u8],
) -> Result<serde_json::Value, String> {
    let seed = seed_bytes(seed_hex).map_err(|err| err.to_string())?;
    let commitment = crate::receive_commitment(&seed, nu8_height).map_err(|err| err.to_string())?;
    let watched = crate::watch_transaction(raw_tx, &commitment).map_err(|err| err.to_string())?;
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
    }))
}

pub(crate) fn quote_for(
    seed_hex: &str,
    nu8_height: u32,
    target_height: u32,
    raw_tx: &[u8],
    recipient: &str,
    amount: u64,
) -> Result<serde_json::Value, String> {
    let seed = seed_bytes(seed_hex).map_err(|err| err.to_string())?;
    let commitment = crate::receive_commitment(&seed, nu8_height).map_err(|err| err.to_string())?;
    let coin = crate::coin_paying(raw_tx, &commitment).map_err(|err| err.to_string())?;
    let quote = crate::quote_payment(
        &seed,
        nu8_height,
        target_height,
        &coin,
        0,
        recipient,
        amount,
    )
    .map_err(|err| err.to_string())?;
    Ok(serde_json::json!({
        "recipient": quote.recipient,
        "paidZatoshis": quote.paid_zatoshis,
        "feeZatoshis": quote.fee_zatoshis,
        "changeZatoshis": quote.change_zatoshis,
    }))
}

pub(crate) fn pay_for(
    seed_hex: &str,
    nu8_height: u32,
    target_height: u32,
    raw_tx: &[u8],
    recipient: &str,
    amount: u64,
) -> Result<serde_json::Value, String> {
    let seed = seed_bytes(seed_hex).map_err(|err| err.to_string())?;
    let commitment = crate::receive_commitment(&seed, nu8_height).map_err(|err| err.to_string())?;
    let coin = crate::coin_paying(raw_tx, &commitment).map_err(|err| err.to_string())?;
    let signed = crate::spend_payment(
        &seed,
        nu8_height,
        target_height,
        &coin,
        0,
        recipient,
        amount,
    )
    .map_err(|err| err.to_string())?;
    Ok(serde_json::json!({
        "txid": signed.txid,
        "recipient": signed.recipient,
        "paidZatoshis": signed.paid_zatoshis,
        "feeZatoshis": signed.fee_zatoshis,
        "changeZatoshis": signed.change_zatoshis,
        "rawHex": hex::encode(signed.raw),
    }))
}

pub(crate) fn spend_for(
    seed_hex: &str,
    nu8_height: u32,
    target_height: u32,
    raw_tx: &[u8],
) -> Result<serde_json::Value, String> {
    let seed = seed_bytes(seed_hex).map_err(|err| err.to_string())?;
    let commitment = crate::receive_commitment(&seed, nu8_height).map_err(|err| err.to_string())?;
    let coin = crate::coin_paying(raw_tx, &commitment).map_err(|err| err.to_string())?;
    let signed = crate::spend_coin(&seed, nu8_height, target_height, &coin, 0, 1)
        .map_err(|err| err.to_string())?;
    Ok(serde_json::json!({
        "txid": signed.txid,
        "recipient": signed.recipient,
        "paidZatoshis": signed.paid_zatoshis,
        "feeZatoshis": signed.fee_zatoshis,
        "rawHex": hex::encode(signed.raw),
    }))
}

/// Free a string returned by the other `nozy_bonsai_*` functions.
#[no_mangle]
pub extern "C" fn nozy_bonsai_string_free(ptr: *mut c_char) {
    if ptr.is_null() {
        return;
    }
    unsafe {
        drop(CString::from_raw(ptr));
    }
}

#[no_mangle]
pub extern "C" fn nozy_bonsai_address(seed_hex: *const c_char, nu8_height: u32) -> *mut c_char {
    let result = read_str(seed_hex).and_then(|seed| address_for(&seed, nu8_height));
    owned(json_result(
        result.map(|address| serde_json::json!(address)),
    ))
}

/// Mainnet `t1` P2PKH deposit address derived from the Bonsai seed (`m/44'/133'/0'/0/0`).
#[no_mangle]
pub extern "C" fn nozy_bonsai_t1_address(seed_hex: *const c_char) -> *mut c_char {
    let result = read_str(seed_hex).and_then(|seed| {
        let bytes = seed_bytes(&seed).map_err(|err| err.to_string())?;
        crate::t1_receive_address(&bytes).map_err(|err| err.to_string())
    });
    owned(json_result(
        result.map(|address| serde_json::json!(address)),
    ))
}

/// Legacy `t1` outputs paying this Bonsai seed and legacy inputs spent in `raw`.
#[no_mangle]
pub extern "C" fn nozy_bonsai_watch_t1(
    seed_hex: *const c_char,
    raw: *const u8,
    raw_len: usize,
) -> *mut c_char {
    let result = (|| {
        let seed = read_str(seed_hex)?;
        let bytes = seed_bytes(&seed).map_err(|err| err.to_string())?;
        let watched = crate::watch_t1_transaction(raw_bytes(raw, raw_len)?, &bytes)
            .map_err(|err| err.to_string())?;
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
        }))
    })();
    owned(json_result(result))
}

/// Sign a v7 transaction sweeping `t1` outputs in `raw` into this seed's mainnet `tu1` address.
#[no_mangle]
pub extern "C" fn nozy_bonsai_sweep_t1(
    seed_hex: *const c_char,
    nu8_height: u32,
    target_height: u32,
    raw: *const u8,
    raw_len: usize,
) -> *mut c_char {
    let result = (|| {
        let seed = read_str(seed_hex)?;
        let bytes = seed_bytes(&seed).map_err(|err| err.to_string())?;
        let signed =
            crate::sweep_t1_to_bonsai(&bytes, nu8_height, target_height, raw_bytes(raw, raw_len)?)
                .map_err(|err| err.to_string())?;
        Ok(serde_json::json!({
            "txid": signed.txid,
            "recipient": signed.recipient,
            "paidZatoshis": signed.paid_zatoshis,
            "feeZatoshis": signed.fee_zatoshis,
            "rawHex": hex::encode(signed.raw),
        }))
    })();
    owned(json_result(result))
}

#[no_mangle]
pub extern "C" fn nozy_bonsai_faucet(seed_hex: *const c_char, nu8_height: u32) -> *mut c_char {
    let result = read_str(seed_hex).and_then(|seed| faucet_for(&seed, nu8_height));
    owned(json_result(result))
}

fn raw_bytes<'a>(raw: *const u8, raw_len: usize) -> Result<&'a [u8], String> {
    if raw.is_null() && raw_len > 0 {
        return Err("missing transaction".into());
    }
    if raw_len == 0 {
        return Ok(&[]);
    }
    Ok(unsafe { std::slice::from_raw_parts(raw, raw_len) })
}

/// List Bonsai outputs that pay this throwaway seed, and the inputs that transaction spends.
#[no_mangle]
pub extern "C" fn nozy_bonsai_watch(
    seed_hex: *const c_char,
    nu8_height: u32,
    raw: *const u8,
    raw_len: usize,
) -> *mut c_char {
    let result = (|| {
        let seed = read_str(seed_hex)?;
        watch_for(&seed, nu8_height, raw_bytes(raw, raw_len)?)
    })();
    owned(json_result(result))
}

/// Quote a payment to a mainnet `tu` address. Does not sign or broadcast.
#[no_mangle]
pub extern "C" fn nozy_bonsai_quote(
    seed_hex: *const c_char,
    nu8_height: u32,
    target_height: u32,
    raw: *const u8,
    raw_len: usize,
    recipient: *const c_char,
    amount: u64,
) -> *mut c_char {
    let result = (|| {
        let seed = read_str(seed_hex)?;
        let recipient = read_str(recipient)?;
        quote_for(
            &seed,
            nu8_height,
            target_height,
            raw_bytes(raw, raw_len)?,
            &recipient,
            amount,
        )
    })();
    owned(json_result(result))
}

/// Sign a payment to a mainnet `tu` address. Broadcast stays with the caller.
#[no_mangle]
pub extern "C" fn nozy_bonsai_pay(
    seed_hex: *const c_char,
    nu8_height: u32,
    target_height: u32,
    raw: *const u8,
    raw_len: usize,
    recipient: *const c_char,
    amount: u64,
) -> *mut c_char {
    let result = (|| {
        let seed = read_str(seed_hex)?;
        let recipient = read_str(recipient)?;
        pay_for(
            &seed,
            nu8_height,
            target_height,
            raw_bytes(raw, raw_len)?,
            &recipient,
            amount,
        )
    })();
    owned(json_result(result))
}

/// Sign a spend of the faucet coin. `raw` is the faucet transaction. Broadcast stays with the caller.
#[no_mangle]
pub extern "C" fn nozy_bonsai_spend(
    seed_hex: *const c_char,
    nu8_height: u32,
    target_height: u32,
    raw: *const u8,
    raw_len: usize,
) -> *mut c_char {
    let result = (|| {
        let seed = read_str(seed_hex)?;
        if raw.is_null() && raw_len > 0 {
            return Err("missing faucet transaction".into());
        }
        let bytes = if raw_len == 0 {
            &[]
        } else {
            unsafe { std::slice::from_raw_parts(raw, raw_len) }
        };
        spend_for(&seed, nu8_height, target_height, bytes)
    })();
    owned(json_result(result))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn address_json_is_a_testnet_receiver() {
        let address = address_for(&hex::encode([7u8; 32]), 4_720_144).unwrap();
        assert!(address.starts_with("tu1"), "{address}");
    }
}
