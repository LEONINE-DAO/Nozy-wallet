//! Shield transparent P2PKH coins into an Ironwood note on a unified address.
//!
//! The spending key is a ZIP-32 transparent key (`m/44'/133'/0'/0/0`). It never
//! becomes the human Nozy seed. The output is an Ironwood note the recipient
//! wallet detects after it scans the block.

use crate::error::{NozyError, NozyResult};
use crate::fee_policy::{
    pilot_expiry_height, FeeBlock, GRACE_ACTIONS, PILOT_EXPIRY_MAX_REBUILD_ATTEMPTS,
    PRIORITY_MULTIPLIER,
};
use crate::ironwood::IronwoodAwareMainNetwork;
use crate::zebra_integration::{TransparentUtxo, ZebraClient};
use orchard::keys::SpendAuthorizingKey;
use rand::rngs::OsRng;
use secp256k1_zcash::SecretKey;
use std::path::Path;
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

const TRANSPARENT_DERIVATION_PATH: &str = "m/44'/133'/0'/0/0";
/// Ironwood bundle minimum is 2 actions. One standard P2PKH input is 1 ZIP-317 action.
const IRONWOOD_OUTPUT_ACTIONS: u32 = 2;

/// Blocks after the build height before this shield expires.
///
/// Halo2 proving can outrun the 5-block send window, so this shield uses a wider
/// expiry. At NU7's 25-second target that is about 15 minutes.
pub const TRANSPARENT_SHIELD_EXPIRY_DELTA_BLOCKS: u32 = 40;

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

/// ZIP-317 fee for `input_count` standard P2PKH inputs and one Ironwood output,
/// multiplied by the Nozy 10× inclusion fee.
pub fn transparent_shield_fee_zatoshis(input_count: usize, block: FeeBlock) -> u64 {
    let logical = (input_count as u32).saturating_add(IRONWOOD_OUTPUT_ACTIONS);
    let billable = logical.max(GRACE_ACTIONS) as u64;
    block
        .marginal_fee()
        .saturating_mul(billable)
        .saturating_mul(PRIORITY_MULTIPLIER)
}

/// Transparent key that can sign the agent receive address. The secret is not printed.
pub struct TransparentSpendingKey {
    secret: SecretKey,
    pub address: String,
}

#[derive(Debug)]
pub struct TransparentShieldBuilt {
    pub raw_transaction: Vec<u8>,
    pub txid: String,
    pub expiry_height: u32,
    pub fee_zatoshis: u64,
    pub shielded_value_zatoshis: u64,
    pub input_count: usize,
}

#[derive(serde::Deserialize)]
struct KeyFile {
    mnemonic: String,
    transparent_address: String,
    #[serde(default)]
    derivation_path: Option<String>,
}

pub fn load_transparent_spending_key(path: &Path) -> NozyResult<TransparentSpendingKey> {
    let bytes = std::fs::read(path).map_err(|e| {
        NozyError::Storage(format!("read transparent key file {}: {e}", path.display()))
    })?;
    let file: KeyFile = serde_json::from_slice(&bytes).map_err(|e| {
        NozyError::Storage(format!(
            "transparent key file is not the expected JSON: {e}"
        ))
    })?;
    if file
        .derivation_path
        .as_deref()
        .is_some_and(|path| path != TRANSPARENT_DERIVATION_PATH)
    {
        return Err(NozyError::InvalidOperation(format!(
            "transparent key file derivation must be {TRANSPARENT_DERIVATION_PATH}"
        )));
    }

    let mnemonic = bip39::Mnemonic::parse(file.mnemonic.trim()).map_err(|e| {
        NozyError::KeyDerivation(format!("transparent key file mnemonic is invalid: {e}"))
    })?;
    let mut seed = mnemonic.to_seed("");
    let account = AccountPrivKey::from_seed(
        &IronwoodAwareMainNetwork,
        &seed,
        AccountId::try_from(0).expect("account 0"),
    )
    .map_err(|e| NozyError::KeyDerivation(format!("transparent account key: {e}")))?;
    seed.zeroize();
    let secret = account
        .derive_external_secret_key(NonHardenedChildIndex::ZERO)
        .map_err(|e| NozyError::KeyDerivation(format!("transparent external key: {e}")))?;

    let secp = secp256k1_zcash::Secp256k1::new();
    let pubkey = secp256k1_zcash::PublicKey::from_secret_key(&secp, &secret);
    let address = TransparentAddress::from_pubkey(&pubkey)
        .to_zcash_address(NetworkType::Main)
        .to_string();
    if address != file.transparent_address {
        return Err(NozyError::InvalidOperation(
            "derived transparent address does not match the key file".into(),
        ));
    }

    Ok(TransparentSpendingKey { secret, address })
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

fn orchard_receiver(recipient_ua: &str) -> NozyResult<orchard::Address> {
    let recipient_ua = crate::input_validation::normalize_unified_address(recipient_ua);
    let (network_type, _, decoded) = zcash_address::unified::Address::decode(&recipient_ua)
        .map_err(|e| NozyError::InvalidOperation(format!("Invalid recipient address: {e}")))?;
    let network_type = crate::address_network::from_address_network(network_type);
    if network_type != NetworkType::Main {
        return Err(NozyError::InvalidOperation(
            "transparent shield recipient must be a mainnet unified address".into(),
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

/// Spend every confirmed UTXO on `key.address` into one Ironwood note at `recipient_ua`.
pub async fn build_transparent_shield(
    zebra: &ZebraClient,
    key: &TransparentSpendingKey,
    recipient_ua: &str,
    expiry_delta_blocks: u32,
) -> NozyResult<TransparentShieldBuilt> {
    crate::nu8::prepare_spend_branch(NetworkType::Main, zebra).await;
    let recipient = orchard_receiver(recipient_ua)?;
    let utxos = zebra.get_transparent_utxos(&key.address).await?;
    if utxos.is_empty() {
        return Err(NozyError::InvalidOperation(format!(
            "No confirmed transparent coins at {}",
            key.address
        )));
    }
    let input_value: u64 = utxos.iter().map(|utxo| utxo.value_zatoshis).sum();
    let fee_block = zebra.fee_block_for_next_block().await;
    let fee = transparent_shield_fee_zatoshis(utxos.len(), fee_block);
    if input_value <= fee {
        return Err(NozyError::InvalidOperation(format!(
            "transparent balance {input_value} zats does not cover the {fee} zat shield fee"
        )));
    }
    let shielded_value = input_value - fee;

    let mut signing = TransparentSigningSet::new();
    let pubkey = signing.add_key(key.secret);
    let coin_script = Script::from(&TransparentAddress::from_pubkey(&pubkey).script());

    let prover = zcash_proofs::prover::LocalTxProver::bundled();
    let sapling_keys: &[sapling::zip32::ExtendedSpendingKey] = &[];
    let orchard_keys: &[SpendAuthorizingKey] = &[];
    let mut rng = OsRng;

    for attempt in 1..=PILOT_EXPIRY_MAX_REBUILD_ATTEMPTS {
        if attempt > 1 {
            println!(
                "Transparent shield proof outran expiry; rebuilding ({attempt}/{PILOT_EXPIRY_MAX_REBUILD_ATTEMPTS})"
            );
        }
        let tip = zebra.get_best_block_height().await?;
        let expiry_height = pilot_expiry_height(tip, expiry_delta_blocks);
        let tree = zebra.get_ironwood_tree_state(tip).await?;
        let anchor = orchard::Anchor::from_bytes(tree.anchor)
            .into_option()
            .ok_or_else(|| NozyError::InvalidOperation("Invalid Ironwood tip anchor".into()))?;
        let output_value = Zatoshis::from_u64(shielded_value).map_err(|_| {
            NozyError::InvalidOperation("Invalid transparent shield output value".into())
        })?;
        let fee_zat = Zatoshis::from_u64(fee)
            .map_err(|_| NozyError::InvalidOperation("Invalid transparent shield fee".into()))?;

        let mut builder = Builder::new(
            IronwoodAwareMainNetwork,
            BlockHeight::from_u32(tip.saturating_add(1)),
            BuildConfig::Standard {
                sapling_anchor: None,
                orchard_anchor: None,
                ironwood_anchor: Some(anchor),
            },
        );
        builder = builder.with_expiry_height(BlockHeight::from_u32(expiry_height));
        for utxo in &utxos {
            add_p2pkh_input(&mut builder, pubkey, utxo, &coin_script)?;
        }
        builder
            .add_ironwood_output::<core::convert::Infallible>(
                None,
                recipient,
                output_value,
                MemoBytes::empty(),
            )
            .map_err(|e| NozyError::InvalidOperation(format!("add_ironwood_output: {e:?}")))?;

        let built = builder
            .build(
                &signing,
                sapling_keys,
                orchard_keys,
                &mut rng,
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
        return Ok(TransparentShieldBuilt {
            raw_transaction,
            txid,
            expiry_height,
            fee_zatoshis: fee,
            shielded_value_zatoshis: shielded_value,
            input_count: utxos.len(),
        });
    }

    Err(NozyError::InvalidOperation(
        "transparent shield failed: expiry rebuild attempts exhausted".into(),
    ))
}

fn add_p2pkh_input(
    builder: &mut Builder<IronwoodAwareMainNetwork, ()>,
    pubkey: secp256k1_zcash::PublicKey,
    utxo: &TransparentUtxo,
    script: &Script,
) -> NozyResult<()> {
    let value = Zatoshis::from_u64(utxo.value_zatoshis).map_err(|_| {
        NozyError::InvalidOperation("transparent coin value is out of range".into())
    })?;
    let coin = TxOut::new(value, script.clone());
    let prevout = outpoint_from_display_txid(&utxo.txid, utxo.output_index)?;
    builder
        .add_transparent_p2pkh_input(pubkey, prevout, coin)
        .map_err(|e| NozyError::InvalidOperation(format!("add transparent input: {e:?}")))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_input_shield_fee_matches_three_logical_actions() {
        assert_eq!(
            transparent_shield_fee_zatoshis(1, FeeBlock::mainnet_before_zip2009()),
            15_000 * PRIORITY_MULTIPLIER
        );
    }

    #[test]
    fn display_txid_round_trips_through_internal_byte_order() {
        let displayed = "62c300e9f6fdc4548d809b41c5640d41f6823bae584b5bbd5b8e6bbae7b8c381";
        let outpoint = outpoint_from_display_txid(displayed, 0).unwrap();
        assert_eq!(outpoint.txid().to_string(), displayed);
        assert_eq!(outpoint.n(), 0);
    }
}
