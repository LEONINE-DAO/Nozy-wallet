//! JSON-RPC against a Zakura node the operator runs. Public testnet does not
//! publish one.

use crate::error::BonsaiError;
use serde_json::Value;
use std::io::Read;

/// A faucet coin spends after this many confirmations, the same rule as the
/// desktop testnet card.
pub const SPENDABLE_CONFIRMATIONS: u64 = 6;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChainTx {
    pub raw: Vec<u8>,
    pub confirmations: u64,
}

pub fn block_count(rpc_url: &str) -> Result<u32, BonsaiError> {
    let height = rpc_result(rpc_url, "getblockcount", serde_json::json!([]))?;
    u32::try_from(
        height
            .as_u64()
            .ok_or_else(|| BonsaiError::Rpc("getblockcount did not return a height".into()))?,
    )
    .map_err(|_| BonsaiError::Rpc("block height does not fit a u32".into()))
}

pub fn raw_transaction(rpc_url: &str, txid: &str) -> Result<ChainTx, BonsaiError> {
    let result = rpc_result(rpc_url, "getrawtransaction", serde_json::json!([txid, 1]))?;
    let hex_tx = result
        .get("hex")
        .and_then(Value::as_str)
        .ok_or_else(|| BonsaiError::Rpc("getrawtransaction did not return hex".into()))?;
    let raw = hex::decode(hex_tx).map_err(|err| BonsaiError::Rpc(format!("tx hex: {err}")))?;
    let confirmations = result
        .get("confirmations")
        .and_then(Value::as_u64)
        .unwrap_or(0);
    Ok(ChainTx { raw, confirmations })
}

pub fn broadcast(rpc_url: &str, raw: &[u8]) -> Result<String, BonsaiError> {
    let result = rpc_result(
        rpc_url,
        "sendrawtransaction",
        serde_json::json!([hex::encode(raw)]),
    )?;
    result
        .as_str()
        .filter(|txid| !txid.is_empty())
        .map(str::to_string)
        .ok_or_else(|| BonsaiError::Rpc("sendrawtransaction did not return a txid".into()))
}

pub fn parse_rpc_result(body: &str) -> Result<Value, BonsaiError> {
    let parsed: Value =
        serde_json::from_str(body).map_err(|err| BonsaiError::Rpc(format!("rpc body: {err}")))?;
    if let Some(message) = parsed
        .get("error")
        .and_then(|err| err.get("message"))
        .and_then(Value::as_str)
    {
        return Err(BonsaiError::Rpc(message.to_string()));
    }
    parsed
        .get("result")
        .cloned()
        .ok_or_else(|| BonsaiError::Rpc("rpc response has no result".into()))
}

fn rpc_result(rpc_url: &str, method: &str, params: Value) -> Result<Value, BonsaiError> {
    let client = reqwest::blocking::Client::builder()
        .timeout(std::time::Duration::from_secs(60))
        .build()
        .map_err(|err| BonsaiError::Rpc(format!("rpc client: {err}")))?;
    let request = serde_json::json!({
        "jsonrpc": "2.0",
        "id": "nozy-bonsai",
        "method": method,
        "params": params,
    });
    let response = client
        .post(rpc_url)
        .header("content-type", "application/json")
        .body(serde_json::to_vec(&request).expect("rpc json"))
        .send()
        .map_err(|err| BonsaiError::Rpc(format!("{method} failed: {err}")))?;
    let status = response.status();
    let mut body = String::new();
    response
        .take(8_000_000)
        .read_to_string(&mut body)
        .map_err(|err| BonsaiError::Rpc(format!("rpc body: {err}")))?;
    if !status.is_success() && serde_json::from_str::<Value>(&body).is_err() {
        return Err(BonsaiError::Rpc(format!("{method} returned HTTP {status}")));
    }
    parse_rpc_result(&body)
}

/// NU8 activation height from `getblockchaininfo`, not the chain tip.
pub fn nu8_activation_height(rpc_url: &str) -> Result<u32, BonsaiError> {
    let info = rpc_result(rpc_url, "getblockchaininfo", serde_json::json!([]))?;
    nu8_height_from_info(&info)
}

pub fn nu8_height_from_info(info: &Value) -> Result<u32, BonsaiError> {
    let mut height: Option<u64> = None;
    if let Some(upgrades) = info.get("upgrades").and_then(Value::as_object) {
        for upgrade in upgrades.values() {
            let Some(name) = upgrade.get("name").and_then(Value::as_str) else {
                continue;
            };
            if !name.trim().eq_ignore_ascii_case("nu8") {
                continue;
            }
            let Some(reported) = json_height(
                upgrade
                    .get("activationheight")
                    .or_else(|| upgrade.get("activation_height")),
            ) else {
                continue;
            };
            height = Some(height.map_or(reported, |current| current.min(reported)));
        }
    }
    let height = height
        .ok_or_else(|| BonsaiError::Rpc("the node did not list an NU8 activation height".into()))?;
    u32::try_from(height).map_err(|_| BonsaiError::Rpc("NU8 height does not fit a u32".into()))
}

fn json_height(value: Option<&Value>) -> Option<u64> {
    let value = value?;
    if let Some(height) = value.as_u64() {
        return Some(height).filter(|height| *height > 0);
    }
    value
        .as_str()
        .and_then(|text| text.trim().parse::<u64>().ok())
        .filter(|height| *height > 0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_a_height_and_a_verbose_transaction() {
        let height = parse_rpc_result(r#"{"result":4721000,"error":null,"id":"1"}"#).unwrap();
        assert_eq!(height, 4_721_000);
        let tx = parse_rpc_result(
            r#"{"result":{"hex":"abcd","confirmations":6},"error":null,"id":"1"}"#,
        )
        .unwrap();
        assert_eq!(tx["hex"], "abcd");
        assert_eq!(tx["confirmations"], 6);
    }

    #[test]
    fn nu8_height_is_the_activation_not_the_tip() {
        let info = serde_json::json!({
            "blocks": 4_800_000,
            "upgrades": {
                "NU8": { "name": "NU8", "activationheight": 4_720_144 }
            }
        });
        assert_eq!(nu8_height_from_info(&info).unwrap(), 4_720_144);
    }

    #[test]
    fn a_node_without_nu8_does_not_invent_a_height() {
        let info = serde_json::json!({ "blocks": 4_800_000, "upgrades": {} });
        assert!(nu8_height_from_info(&info).is_err());
    }

    #[test]
    fn a_node_error_is_its_message() {
        let err = parse_rpc_result(
            r#"{"result":null,"error":{"code":-5,"message":"No such mempool or blockchain transaction"},"id":"1"}"#,
        )
        .unwrap_err();
        assert!(err.to_string().contains("No such mempool"));
    }
}
