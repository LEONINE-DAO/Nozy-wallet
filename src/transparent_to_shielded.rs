//! Spend this wallet's transparent P2PKH coins into one Ironwood note on its own unified address.
//!
//! The NU8 faucet pays `tm` addresses. `nozy send` spends shielded notes. This is the
//! testnet step between those two: the transparent coin stays on the same seed, and the
//! note is paid to the wallet's own `utest1` receiver.

use crate::error::{NozyError, NozyResult};
use crate::fee_policy::{
    pilot_expiry_height, FeeBlock, GRACE_ACTIONS, PILOT_EXPIRY_MAX_REBUILD_ATTEMPTS,
    PRIORITY_MULTIPLIER,
};
use crate::hd_wallet::HDWallet;
use crate::nu8::Nu8AwareTestNetwork;
use crate::zebra_integration::{TransparentUtxo, ZebraClient};
use orchard::keys::SpendAuthorizingKey;
use rand::rngs::OsRng;
use zcash_address::unified::{Container, Encoding};
use zcash_primitives::transaction::builder::{BuildConfig, Builder};
use zcash_primitives::transaction::fees::{transparent::InputSize, FeeRule};
use zcash_protocol::consensus::{BlockHeight, NetworkType, Parameters};
use zcash_protocol::memo::MemoBytes;
use zcash_protocol::value::Zatoshis;
use zcash_transparent::address::{Script, TransparentAddress};
use zcash_transparent::builder::TransparentSigningSet;
use zcash_transparent::bundle::{OutPoint, TxOut};
use zcash_transparent::keys::{AccountPrivKey, NonHardenedChildIndex};
use zeroize::Zeroize;
use zip32::AccountId;

const IRONWOOD_OUTPUT_ACTIONS: u32 = 2;

/// Result of shielding the wallet's own transparent balance.
#[derive(Debug, Clone)]
pub struct TransparentShieldResult {
    pub txid: String,
    pub transparent_address: String,
    pub recipient: String,
    pub fee_zatoshis: u64,
    pub shielded_value_zatoshis: u64,
    pub expiry_height: u32,
}

struct FixedShieldFeeRule {
    fee: Zatoshis,
}

impl FeeRule for FixedShieldFeeRule {
    type Error = core::convert::Infallible;

    fn fee_required<P: Parameters>(
        &self,
        _params: &P,
        _target_height: BlockHeight,
        _transparent_input_sizes: impl IntoIterator<Item = InputSize>,
        _transparent_output_sizes: impl IntoIterator<Item = usize>,
        _sapling_input_count: usize,
        _sapling_output_count: usize,
        _orchard_action_count: usize,
        _ironwood_action_count: usize,
    ) -> Result<Zatoshis, Self::Error> {
        Ok(self.fee)
    }
}

fn shield_fee_zatoshis(input_count: usize, block: FeeBlock) -> u64 {
    let logical = (input_count as u32).saturating_add(IRONWOOD_OUTPUT_ACTIONS);
    let billable = logical.max(GRACE_ACTIONS) as u64;
    block
        .marginal_fee()
        .saturating_mul(billable)
        .saturating_mul(PRIORITY_MULTIPLIER)
}

fn orchard_receiver(recipient_ua: &str) -> NozyResult<orchard::Address> {
    let (network_type, _, decoded) = zcash_address::unified::Address::decode(recipient_ua)
        .map_err(|e| NozyError::InvalidOperation(format!("Invalid recipient address: {e}")))?;
    let network_type = crate::address_network::from_address_network(network_type);
    if network_type != NetworkType::Test {
        return Err(NozyError::InvalidOperation(
            "testnet shield recipient must be a testnet unified address".into(),
        ));
    }
    let mut raw = None;
    for item in decoded.items() {
        if let zcash_address::unified::Receiver::Orchard(data) = item {
            raw = Some(data);
            break;
        }
    }
    orchard::Address::from_raw_address_bytes(&raw.ok_or_else(|| {
        NozyError::AddressParsing(
            "Recipient must include an Orchard receiver (ZIP-316).".to_string(),
        )
    })?)
    .into_option()
    .ok_or_else(|| NozyError::AddressParsing("Invalid Orchard receiver in unified address".into()))
}

fn outpoint_from_display_txid(txid_hex: &str, vout: u32) -> NozyResult<OutPoint> {
    let displayed = hex::decode(txid_hex)
        .map_err(|e| NozyError::InvalidOperation(format!("txid {txid_hex} is not hex: {e}")))?;
    if displayed.len() != 32 {
        return Err(NozyError::InvalidOperation(format!(
            "txid {txid_hex} is not 32 bytes"
        )));
    }
    let mut internal = [0u8; 32];
    for (i, byte) in displayed.iter().enumerate() {
        internal[31 - i] = *byte;
    }
    Ok(OutPoint::new(internal, vout))
}

/// Shield every confirmed transparent coin on this testnet wallet into its own unified address.
pub async fn shield_testnet_transparent_balance(
    wallet: &HDWallet,
    zebra: &ZebraClient,
) -> NozyResult<TransparentShieldResult> {
    crate::nu8::prepare_spend_branch(NetworkType::Test, zebra).await;
    let transparent_address = wallet.transparent_p2pkh_address(NetworkType::Test)?;
    let recipient = wallet.generate_orchard_address(0, 0, NetworkType::Test)?;
    let recipient_orchard = orchard_receiver(&recipient)?;

    let mut seed = wallet.get_mnemonic_object().to_seed("");
    let account = AccountPrivKey::from_seed(
        &Nu8AwareTestNetwork,
        &seed,
        AccountId::try_from(0).expect("account 0"),
    )
    .map_err(|e| NozyError::KeyDerivation(format!("transparent account key: {e}")))?;
    seed.zeroize();
    let secret = account
        .derive_external_secret_key(NonHardenedChildIndex::ZERO)
        .map_err(|e| NozyError::KeyDerivation(format!("transparent external key: {e}")))?;

    let mut signing = TransparentSigningSet::new();
    let pubkey = signing.add_key(secret);
    let derived = TransparentAddress::from_pubkey(&pubkey)
        .to_zcash_address(NetworkType::Test)
        .to_string();
    if derived != transparent_address {
        return Err(NozyError::InvalidOperation(
            "derived transparent spend key does not match the faucet address".into(),
        ));
    }

    let utxos = zebra.get_transparent_utxos(&transparent_address).await?;
    if utxos.is_empty() {
        return Err(NozyError::InvalidOperation(format!(
            "No confirmed transparent coins at {transparent_address}"
        )));
    }
    let input_value: u64 = utxos.iter().map(|utxo| utxo.value_zatoshis).sum();
    let fee_block = zebra.fee_block_for_next_block().await;
    let fee = shield_fee_zatoshis(utxos.len(), fee_block);
    if input_value <= fee {
        return Err(NozyError::InvalidOperation(format!(
            "transparent balance {input_value} zats does not cover the {fee} zat shield fee"
        )));
    }
    let shielded_value = input_value - fee;
    let coin_script = Script::from(&TransparentAddress::from_pubkey(&pubkey).script());

    println!(
        "Shielding {:.8} TAZ from {transparent_address}",
        input_value as f64 / 100_000_000.0
    );
    println!(
        "  into the wallet unified address, fee {:.8} TAZ",
        fee as f64 / 100_000_000.0
    );

    let prover = zcash_proofs::prover::LocalTxProver::bundled();
    let sapling_keys: &[sapling::zip32::ExtendedSpendingKey] = &[];
    let orchard_keys: &[SpendAuthorizingKey] = &[];

    for attempt in 1..=PILOT_EXPIRY_MAX_REBUILD_ATTEMPTS {
        if attempt > 1 {
            println!(
                "Shield proof outran expiry; rebuilding ({attempt}/{PILOT_EXPIRY_MAX_REBUILD_ATTEMPTS})"
            );
        }
        let tip = zebra.get_best_block_height().await?;
        let expiry_height = pilot_expiry_height(tip, 40);
        let tree = zebra.get_ironwood_tree_state(tip).await?;
        let anchor = orchard::Anchor::from_bytes(tree.anchor)
            .into_option()
            .ok_or_else(|| NozyError::InvalidOperation("Invalid Ironwood tip anchor".into()))?;
        let output_value = Zatoshis::from_u64(shielded_value)
            .map_err(|_| NozyError::InvalidOperation("Invalid shield output value".into()))?;
        let fee_zat = Zatoshis::from_u64(fee)
            .map_err(|_| NozyError::InvalidOperation("Invalid shield fee".into()))?;

        let mut builder = Builder::new(
            Nu8AwareTestNetwork,
            BlockHeight::from_u32(tip.saturating_add(1)),
            BuildConfig::Standard {
                sapling_anchor: None,
                orchard_anchor: None,
                ironwood_anchor: Some(anchor),
            },
        );
        builder = builder.with_expiry_height(BlockHeight::from_u32(expiry_height));
        for utxo in &utxos {
            let value = Zatoshis::from_u64(utxo.value_zatoshis).map_err(|_| {
                NozyError::InvalidOperation("transparent coin value is out of range".into())
            })?;
            let coin = TxOut::new(value, coin_script.clone());
            let prevout = outpoint_from_display_txid(&utxo.txid, utxo.output_index)?;
            builder
                .add_transparent_p2pkh_input(pubkey, prevout, coin)
                .map_err(|e| {
                    NozyError::InvalidOperation(format!("add transparent input: {e:?}"))
                })?;
        }
        builder
            .add_ironwood_output::<core::convert::Infallible>(
                None,
                recipient_orchard,
                output_value,
                MemoBytes::empty(),
            )
            .map_err(|e| NozyError::InvalidOperation(format!("add_ironwood_output: {e:?}")))?;

        println!("Building the Ironwood proof...");
        let built = builder
            .build(
                &signing,
                sapling_keys,
                orchard_keys,
                OsRng,
                &prover,
                &prover,
                &FixedShieldFeeRule { fee: fee_zat },
            )
            .map_err(|e| NozyError::InvalidOperation(format!("transparent shield build: {e:?}")))?;

        let tx = built.transaction();
        let txid = tx.txid().to_string();
        let mut raw_transaction = Vec::new();
        tx.write(&mut raw_transaction).map_err(|e| {
            NozyError::InvalidOperation(format!("serialize transparent shield: {e}"))
        })?;
        let tip_after = zebra.get_best_block_height().await?;
        if tip_after >= expiry_height {
            continue;
        }
        println!("Submitting to {}", zebra.rpc_url());
        let broadcast = zebra.broadcast_raw_to_node(&raw_transaction).await?;
        println!("Broadcast txid: {broadcast}");
        return Ok(TransparentShieldResult {
            txid: broadcast,
            transparent_address,
            recipient,
            fee_zatoshis: fee,
            shielded_value_zatoshis: shielded_value,
            expiry_height,
        });
    }

    Err(NozyError::InvalidOperation(
        "transparent shield failed: expiry rebuild attempts exhausted".into(),
    ))
}

const NU8_FAUCET_URL: &str = "https://faucet.testnet.valargroup.dev/api/claim";

/// The faucet pays these receivers only. A shielded `utest1` is refused.
pub fn nu8_faucet_address_allowed(address: &str) -> bool {
    let address = address.trim();
    address.starts_with("tm") || address.starts_with("t2") || address.starts_with("tutest1")
}

/// Coins the public NU8 faucet just paid to `address`.
#[derive(Debug, Clone)]
pub struct Nu8FaucetGrant {
    pub txid: String,
    pub value_zatoshis: u64,
}

/// Ask the public testnet faucet to pay this wallet's own transparent address.
///
/// `POST /api/claim` may return a transaction immediately or a claim id. A
/// claim id is polled a few times at `/api/claim/{id}`.
pub async fn request_nu8_faucet(address: &str) -> NozyResult<Nu8FaucetGrant> {
    let address = address.trim();
    if !nu8_faucet_address_allowed(address) {
        return Err(NozyError::InvalidOperation(
            "The NU8 faucet pays tm, t2, or tutest1 addresses only.".into(),
        ));
    }
    let client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(20))
        .build()
        .map_err(|e| NozyError::NetworkError(format!("faucet client: {e}")))?;
    let response = client
        .post(NU8_FAUCET_URL)
        .json(&serde_json::json!({ "address": address }))
        .send()
        .await
        .map_err(|e| NozyError::NetworkError(format!("NU8 faucet request failed: {e}")))?;
    let status = response.status();
    let body: serde_json::Value = response
        .json()
        .await
        .map_err(|e| NozyError::NetworkError(format!("NU8 faucet response: {e}")))?;
    if let Some(message) = faucet_error_message(&body) {
        return Err(NozyError::InvalidOperation(message));
    }
    if !status.is_success() {
        return Err(NozyError::NetworkError(format!(
            "NU8 faucet returned HTTP {status}"
        )));
    }
    if let Some(grant) = faucet_grant_from_body(&body) {
        return Ok(grant);
    }
    if let Some(id) = faucet_claim_id(&body) {
        return poll_faucet_claim(&client, &id).await;
    }
    Err(NozyError::InvalidOperation(
        "NU8 faucet did not return a transaction id.".into(),
    ))
}

fn faucet_error_message(body: &serde_json::Value) -> Option<String> {
    let err = body.get("error").and_then(|value| value.as_str())?;
    let retry = body
        .get("retryAfterSeconds")
        .and_then(|value| value.as_u64());
    let wait = retry
        .map(|seconds| format!(" Try again in {seconds}s."))
        .unwrap_or_default();
    Some(format!("{err}.{wait}"))
}

fn faucet_claim_id(body: &serde_json::Value) -> Option<String> {
    let id = body.get("id")?;
    id.as_str()
        .map(str::trim)
        .filter(|id| !id.is_empty())
        .map(str::to_string)
        .or_else(|| id.as_u64().map(|id| id.to_string()))
}

fn faucet_grant_from_body(body: &serde_json::Value) -> Option<Nu8FaucetGrant> {
    let txid = body
        .get("txid")
        .and_then(|value| value.as_str())
        .map(str::trim)
        .filter(|txid| !txid.is_empty())?
        .to_string();
    Some(Nu8FaucetGrant {
        txid,
        value_zatoshis: faucet_zatoshis(body),
    })
}

/// `value` is zatoshis. `amount` is TAZ, such as `"0.125"`.
fn faucet_zatoshis(body: &serde_json::Value) -> u64 {
    if let Some(value) = body.get("value").and_then(|value| value.as_u64()) {
        return value;
    }
    body.get("amount")
        .and_then(|value| value.as_str())
        .and_then(taz_text_to_zatoshis)
        .unwrap_or(0)
}

fn taz_text_to_zatoshis(text: &str) -> Option<u64> {
    let text = text.trim();
    let (whole, frac) = text.split_once('.').unwrap_or((text, ""));
    if whole.is_empty() && frac.is_empty() {
        return None;
    }
    let whole: u64 = if whole.is_empty() {
        0
    } else {
        whole.parse().ok()?
    };
    let mut frac_digits = frac.chars().take(8).collect::<String>();
    if frac_digits.chars().any(|ch| !ch.is_ascii_digit()) {
        return None;
    }
    while frac_digits.len() < 8 {
        frac_digits.push('0');
    }
    let frac: u64 = if frac_digits.is_empty() {
        0
    } else {
        frac_digits.parse().ok()?
    };
    whole.checked_mul(100_000_000)?.checked_add(frac)
}

async fn poll_faucet_claim(client: &reqwest::Client, id: &str) -> NozyResult<Nu8FaucetGrant> {
    let url = format!("https://faucet.testnet.valargroup.dev/api/claim/{id}");
    for _ in 0..6 {
        tokio::time::sleep(std::time::Duration::from_secs(2)).await;
        let response =
            client.get(&url).send().await.map_err(|e| {
                NozyError::NetworkError(format!("NU8 faucet claim {id} failed: {e}"))
            })?;
        let status = response.status();
        let body: serde_json::Value = response
            .json()
            .await
            .map_err(|e| NozyError::NetworkError(format!("NU8 faucet claim {id} response: {e}")))?;
        if let Some(message) = faucet_error_message(&body) {
            return Err(NozyError::InvalidOperation(message));
        }
        if !status.is_success() {
            return Err(NozyError::NetworkError(format!(
                "NU8 faucet claim {id} returned HTTP {status}"
            )));
        }
        if let Some(grant) = faucet_grant_from_body(&body) {
            return Ok(grant);
        }
        let claim_status = body
            .get("status")
            .and_then(|value| value.as_str())
            .unwrap_or("");
        if claim_status.eq_ignore_ascii_case("failed") || claim_status.eq_ignore_ascii_case("error")
        {
            return Err(NozyError::InvalidOperation(format!(
                "NU8 faucet claim {id} failed."
            )));
        }
    }
    Err(NozyError::InvalidOperation(format!(
        "The faucet accepted claim {id} and has not broadcast a transaction yet."
    )))
}

#[cfg(test)]
mod faucet_address_tests {
    use super::nu8_faucet_address_allowed;

    #[test]
    fn faucet_allows_testnet_transparent_only() {
        assert!(nu8_faucet_address_allowed(
            "tmHa7HhhD4JEKH5tRfYCqKWh2kyDnz1sXYA"
        ));
        assert!(nu8_faucet_address_allowed(
            "t2SRyAR26tXTnZHfpa3jPqeyYmxCbAZxUnh"
        ));
        assert!(nu8_faucet_address_allowed("tutest1example"));
        assert!(!nu8_faucet_address_allowed("utest1example"));
        assert!(!nu8_faucet_address_allowed("t1abc"));
    }

    #[test]
    fn faucet_amount_text_is_zatoshis() {
        assert_eq!(super::taz_text_to_zatoshis("0.125"), Some(12_500_000));
        assert_eq!(
            super::faucet_zatoshis(&serde_json::json!({"txid":"abc","value":20000000})),
            20_000_000
        );
    }
}
