//! The public faucet pays a `tutest1` address. It does not pay a shielded address.

use crate::error::BonsaiError;
use serde::Deserialize;
use std::io::Read;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FaucetGrant {
    pub txid: String,
    pub value_zatoshis: u64,
}

/// The body of `POST /v1/faucet`. An `error` field is a refusal, including a
/// rate limit, and it wins over HTTP success.
pub fn parse_grant(body: &str) -> Result<FaucetGrant, BonsaiError> {
    let parsed: FaucetBody = serde_json::from_str(body)
        .map_err(|err| BonsaiError::Faucet(format!("faucet body: {err}")))?;
    if let Some(err) = parsed.error {
        let wait = parsed
            .retry_after_seconds
            .map(|seconds| format!(" Try again in {seconds}s."))
            .unwrap_or_default();
        return Err(BonsaiError::Faucet(format!("{err}.{wait}")));
    }
    let txid = parsed.txid.unwrap_or_default();
    if txid.is_empty() {
        return Err(BonsaiError::Faucet(
            "the faucet did not return a transaction id".into(),
        ));
    }
    Ok(FaucetGrant {
        txid,
        value_zatoshis: parsed.value.unwrap_or(0),
    })
}

/// Ask `faucet_url` to pay `address`. Only a `tutest1` from this tool is sent.
pub fn request_grant(faucet_url: &str, address: &str) -> Result<FaucetGrant, BonsaiError> {
    let address = address.trim();
    if !address.starts_with("tutest1") {
        return Err(BonsaiError::Faucet(
            "this faucet helper pays a tutest1 address".into(),
        ));
    }
    let client = reqwest::blocking::Client::builder()
        .timeout(std::time::Duration::from_secs(30))
        .build()
        .map_err(|err| BonsaiError::Faucet(format!("faucet client: {err}")))?;
    let response = client
        .post(faucet_url)
        .header("content-type", "application/json")
        .body(serde_json::to_vec(&serde_json::json!({ "address": address })).expect("address json"))
        .send()
        .map_err(|err| BonsaiError::Faucet(format!("faucet request failed: {err}")))?;
    let status = response.status();
    let mut body = String::new();
    response
        .take(1_000_000)
        .read_to_string(&mut body)
        .map_err(|err| BonsaiError::Faucet(format!("faucet body: {err}")))?;
    match parse_grant(&body) {
        Ok(grant) => Ok(grant),
        Err(err) if status.is_success() => Err(err),
        Err(BonsaiError::Faucet(message)) if message.starts_with("faucet body:") => Err(
            BonsaiError::Faucet(format!("faucet returned HTTP {status}")),
        ),
        Err(err) => Err(err),
    }
}

#[derive(Debug, Deserialize)]
struct FaucetBody {
    txid: Option<String>,
    value: Option<u64>,
    error: Option<String>,
    #[serde(rename = "retryAfterSeconds")]
    retry_after_seconds: Option<u64>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_a_grant() {
        let grant = parse_grant(r#"{"txid":"abc","value":20000000}"#).unwrap();
        assert_eq!(grant.txid, "abc");
        assert_eq!(grant.value_zatoshis, 20_000_000);
    }

    #[test]
    fn a_rate_limit_names_the_wait() {
        let err = parse_grant(r#"{"error":"slow down","retryAfterSeconds":30}"#).unwrap_err();
        let message = err.to_string();
        assert!(message.contains("slow down"), "{message}");
        assert!(message.contains("30s"), "{message}");
    }

    #[test]
    fn refuses_a_shielded_address_before_the_request() {
        let err = request_grant("http://127.0.0.1:9", "utest1example").unwrap_err();
        assert!(err.to_string().contains("tutest1"));
    }
}
