//! The public faucet pays a `tutest1` address. It does not pay a shielded address.

use crate::error::BonsaiError;
use serde::Deserialize;
use std::io::Read;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FaucetGrant {
    pub txid: String,
    pub value_zatoshis: u64,
}

/// The body of `POST /api/claim`. An `error` field is a refusal, including a
/// rate limit, and it wins over HTTP success. A body with `id` and no `txid`
/// is a claim the caller still has to poll.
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
        Err(err)
            if status.is_success() && err.to_string().contains("did not return a transaction") =>
        {
            match claim_id(&body) {
                Some(id) => poll_claim(&client, &id),
                None => Err(err),
            }
        }
        Err(BonsaiError::Faucet(message)) if message.starts_with("faucet body:") => Err(
            BonsaiError::Faucet(format!("faucet returned HTTP {status}")),
        ),
        Err(err) => Err(err),
    }
}

fn claim_id(body: &str) -> Option<String> {
    let parsed: serde_json::Value = serde_json::from_str(body).ok()?;
    let id = parsed.get("id")?;
    id.as_str()
        .map(str::trim)
        .filter(|id| !id.is_empty())
        .map(str::to_string)
        .or_else(|| id.as_u64().map(|id| id.to_string()))
}

fn poll_claim(client: &reqwest::blocking::Client, id: &str) -> Result<FaucetGrant, BonsaiError> {
    let url = format!("https://faucet.testnet.valargroup.dev/api/claim/{id}");
    for _ in 0..6 {
        std::thread::sleep(std::time::Duration::from_secs(2));
        let response = client
            .get(&url)
            .send()
            .map_err(|err| BonsaiError::Faucet(format!("faucet claim {id} failed: {err}")))?;
        let status = response.status();
        let mut body = String::new();
        response
            .take(1_000_000)
            .read_to_string(&mut body)
            .map_err(|err| BonsaiError::Faucet(format!("faucet claim {id} body: {err}")))?;
        if !status.is_success() {
            return Err(BonsaiError::Faucet(format!(
                "faucet claim {id} returned HTTP {status}"
            )));
        }
        if let Ok(grant) = parse_grant(&body) {
            return Ok(grant);
        }
        let parsed: serde_json::Value =
            serde_json::from_str(&body).unwrap_or(serde_json::Value::Null);
        let claim_status = parsed
            .get("status")
            .and_then(|value| value.as_str())
            .unwrap_or("");
        if claim_status.eq_ignore_ascii_case("failed") || claim_status.eq_ignore_ascii_case("error")
        {
            return Err(BonsaiError::Faucet(format!("faucet claim {id} failed")));
        }
    }
    Err(BonsaiError::Faucet(format!(
        "the faucet accepted claim {id} and has not broadcast a transaction yet"
    )))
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
