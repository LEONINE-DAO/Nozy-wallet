//! Legacy `t1` P2PKH deposit address derived from the Bonsai seed, plus a v7
//! sweep that moves received `t1` coins directly into the wallet's `tu1`
//! Bonsai address.
//!
//! Native-only so `secp256k1-sys` is never pulled into the extension WASM.

use crate::address::external_key;
use crate::error::BonsaiError;
use crate::fork::ForkAt;
use crate::spend::{SignedSpend, WatchedInput, WatchedOutput, WatchedTx};
use rand::rngs::StdRng;
use rand::SeedableRng;
use transparent::address::{Script, TransparentAddress};
use transparent::bundle::{Authorized as TransparentAuthorized, MapAuth, OutPoint, TxOut};
use transparent::keys::{AccountPrivKey, NonHardenedChildIndex};
use transparent::pczt::Unbound;
use transparent::pq::ParameterSet;
use zcash_address::{ToAddress, ZcashAddress};
use zcash_primitives::transaction::builder::{BuildConfig, Builder, BundlePadding};
use zcash_primitives::transaction::fees::zip317::FeeRule;
use zcash_primitives::transaction::sighash::{SignableInput, V7SignatureHashes};
use zcash_primitives::transaction::v7::{V7Fields, ValueDeltas};
use zcash_primitives::transaction::{
    Authorization, Authorized, Transaction, TransactionData, TxVersion,
};
use zcash_protocol::consensus::{BlockHeight, BranchId, NetworkType};
use zcash_protocol::value::{ZatBalance, Zatoshis};
use zip32::AccountId;

struct Effects;

impl Authorization for Effects {
    type TransparentAuth = transparent::bundle::EffectsOnly;
    type SaplingAuth = sapling::bundle::EffectsOnly;
    type OrchardAuth = orchard::bundle::EffectsOnly;
}

struct T1Key {
    secret: secp256k1::SecretKey,
    pubkey: secp256k1::PublicKey,
    script: Script,
    encoded: String,
}

fn derive_t1_key(seed: &[u8], nu8_height: u32) -> Result<T1Key, BonsaiError> {
    if !(32..=252).contains(&seed.len()) {
        return Err(BonsaiError::SeedLength);
    }
    let account = AccountPrivKey::from_seed(&ForkAt::main(nu8_height), seed, AccountId::ZERO)
        .map_err(|err| BonsaiError::Signer(format!("derive t1 account: {err}")))?;
    let secret = account
        .derive_external_secret_key(NonHardenedChildIndex::ZERO)
        .map_err(|err| BonsaiError::Signer(format!("derive t1 key: {err}")))?;
    let pubkey = secp256k1::PublicKey::from_secret_key(&secret);
    let address = TransparentAddress::from_pubkey(&pubkey);
    let TransparentAddress::PublicKeyHash(pkh) = address else {
        return Err(BonsaiError::Signer(
            "expected P2PKH transparent address".into(),
        ));
    };
    let encoded = ZcashAddress::from_transparent_p2pkh(NetworkType::Main, pkh).to_string();
    Ok(T1Key {
        secret,
        pubkey,
        script: address.script().into(),
        encoded,
    })
}

/// Mainnet `t1` P2PKH deposit address (`m/44'/133'/0'/0/0`) for this Bonsai seed.
pub fn t1_receive_address(seed: &[u8]) -> Result<String, BonsaiError> {
    Ok(derive_t1_key(seed, 1)?.encoded)
}

fn outpoint_key(hash: &[u8; 32], index: u32) -> String {
    format!("{}:{index}", hex::encode(hash))
}

/// Legacy `t1` outputs paying this Bonsai seed and legacy inputs spent in `raw_tx`.
pub fn watch_t1_transaction(raw_tx: &[u8], seed: &[u8]) -> Result<WatchedTx, BonsaiError> {
    let key = derive_t1_key(seed, 1)?;
    let tx = Transaction::read(std::io::Cursor::new(raw_tx), BranchId::Nu8)
        .map_err(|err| BonsaiError::Spend(format!("could not read the transaction: {err}")))?;
    let txid = tx.txid().to_string();
    let Some(bundle) = tx.transparent_bundle() else {
        return Ok(WatchedTx {
            txid,
            received: Vec::new(),
            spent: Vec::new(),
        });
    };
    let tx_hash: [u8; 32] = *tx.txid().as_ref();
    let mut received = Vec::new();
    for (index, output) in bundle.vout.iter().enumerate() {
        if output.script_pubkey() != &key.script {
            continue;
        }
        let Ok(vout) = u32::try_from(index) else {
            continue;
        };
        received.push(WatchedOutput {
            txid: txid.clone(),
            vout,
            zatoshis: output.value().into_u64(),
            outpoint: outpoint_key(&tx_hash, vout),
        });
    }
    let spent = bundle
        .vin
        .iter()
        .map(|input| WatchedInput {
            outpoint: outpoint_key(input.prevout().hash(), input.prevout().n()),
        })
        .collect();
    Ok(WatchedTx {
        txid,
        received,
        spent,
    })
}

fn zatoshis(value: u64) -> Result<Zatoshis, BonsaiError> {
    Zatoshis::from_u64(value).map_err(|_| BonsaiError::Fee)
}

fn build_sweep(
    nu8_height: u32,
    target_height: u32,
    pubkey: secp256k1::PublicKey,
    coins: &[(OutPoint, TxOut)],
    commitment: &[u8; 32],
    output_value: u64,
) -> Result<Builder<ForkAt, ()>, BonsaiError> {
    let mut builder = Builder::new(
        ForkAt::main(nu8_height),
        BlockHeight::from_u32(target_height),
        BuildConfig::Standard {
            sapling_anchor: None,
            orchard_anchor: None,
            ironwood_anchor: None,
            orchard_padding: BundlePadding::DEFAULT,
            ironwood_padding: BundlePadding::DEFAULT,
        },
    );
    builder
        .propose_version::<core::convert::Infallible>(TxVersion::V7)
        .map_err(|err| BonsaiError::Spend(err.to_string()))?;
    for (outpoint, coin) in coins {
        builder
            .add_transparent_p2pkh_input(pubkey, outpoint.clone(), coin.clone())
            .map_err(|err| BonsaiError::Spend(format!("add t1 input: {err}")))?;
    }
    builder
        .add_transparent_pq_output::<core::convert::Infallible>(
            ParameterSet::Bonsai,
            commitment,
            zatoshis(output_value)?,
        )
        .map_err(|err| BonsaiError::Spend(err.to_string()))?;
    Ok(builder)
}

struct Bind;

impl MapAuth<Unbound, TransparentAuthorized> for Bind {
    fn map_script_sig(&self, script_sig: zcash_script::script::Sig) -> Script {
        Script::from(&script_sig)
    }

    fn map_authorization(&self, _: Unbound) -> TransparentAuthorized {
        TransparentAuthorized
    }
}

/// Sign a v7 transaction sweeping all `t1` outputs in `raw_tx` paying this
/// Bonsai seed into its mainnet `tu1` Bonsai address (index 0).
pub fn sweep_t1_to_bonsai(
    seed: &[u8],
    nu8_height: u32,
    target_height: u32,
    raw_tx: &[u8],
) -> Result<SignedSpend, BonsaiError> {
    if target_height < nu8_height {
        return Err(BonsaiError::Spend(
            "the chain tip is still before the NU8 height".into(),
        ));
    }
    let key = derive_t1_key(seed, nu8_height)?;
    let to = external_key(seed, nu8_height, 0)?;
    let tx = Transaction::read(std::io::Cursor::new(raw_tx), BranchId::Nu8)
        .map_err(|err| BonsaiError::Spend(format!("could not read the t1 transaction: {err}")))?;
    let bundle = tx.transparent_bundle().ok_or(BonsaiError::Coin)?;
    let tx_hash: [u8; 32] = *tx.txid().as_ref();
    let mut coins = Vec::new();
    let mut total: u64 = 0;
    for (index, output) in bundle.vout.iter().enumerate() {
        if output.script_pubkey() != &key.script {
            continue;
        }
        let vout = u32::try_from(index).map_err(|_| BonsaiError::Coin)?;
        total = total
            .checked_add(output.value().into_u64())
            .ok_or(BonsaiError::Fee)?;
        coins.push((OutPoint::new(tx_hash, vout), output.clone()));
    }
    if coins.is_empty() {
        return Err(BonsaiError::Coin);
    }

    let probe = build_sweep(
        nu8_height,
        target_height,
        key.pubkey,
        &coins,
        &to.commitment,
        1,
    )?;
    let fee = probe
        .get_fee(&FeeRule::standard())
        .map_err(|err| BonsaiError::Spend(err.to_string()))?
        .into_u64();
    let paid = total
        .checked_sub(fee)
        .filter(|value| *value > 0)
        .ok_or(BonsaiError::Fee)?;

    let builder = build_sweep(
        nu8_height,
        target_height,
        key.pubkey,
        &coins,
        &to.commitment,
        paid,
    )?;
    let quoted = builder
        .get_fee(&FeeRule::standard())
        .map_err(|err| BonsaiError::Spend(err.to_string()))?
        .into_u64();
    if quoted != fee {
        return Err(BonsaiError::Spend(format!(
            "the fee changed from {fee} to {quoted} zatoshis once the output was added"
        )));
    }

    let built = builder
        .build_for_pczt(StdRng::seed_from_u64(1), &FeeRule::standard())
        .map_err(|err| BonsaiError::Spend(err.to_string()))?;
    let mut parts = built.pczt_parts;

    let delta = (ZatBalance::from(zatoshis(total)?) - ZatBalance::from(zatoshis(paid)?))
        .ok_or(BonsaiError::Fee)?;
    let mut value_deltas = ValueDeltas::default();
    value_deltas.transparent = delta;
    value_deltas.fee = -ZatBalance::from(parts.fee);
    value_deltas.nsm = -ZatBalance::from(parts.zip233_amount);
    let mut fields = V7Fields::default();
    fields.value_deltas = value_deltas;

    let effects = TransactionData::<Effects>::from_parts_v7_with_pq(
        parts.consensus_branch_id,
        parts.lock_time,
        parts.expiry_height,
        parts
            .transparent
            .as_ref()
            .and_then(|b| b.extract_effects().ok())
            .flatten(),
        None,
        None,
        None,
        fields.clone(),
        parts
            .pq_transparent
            .as_ref()
            .and_then(|b| b.extract_effects()),
    )
    .map_err(|err| BonsaiError::Spend(err.to_string()))?;

    let pq_coins = parts
        .pq_transparent
        .as_ref()
        .map_or_else(Vec::new, |b| b.coins());
    let sighashes = V7SignatureHashes::new(&effects, &pq_coins)
        .map_err(|err| BonsaiError::Spend(format!("v7 sighash: {err:?}")))?;

    let mut sighash_err: Option<String> = None;
    if let Some(t_bundle) = parts.transparent.as_mut() {
        for (index, input) in t_bundle.inputs_mut().iter_mut().enumerate() {
            input
                .sign(
                    index,
                    |inp| match sighashes.signature_hash(&SignableInput::Transparent(inp)) {
                        Ok(hash) => *hash.as_ref(),
                        Err(err) => {
                            sighash_err = Some(format!("transparent sighash: {err:?}"));
                            [0u8; 32]
                        }
                    },
                    &key.secret,
                )
                .map_err(|err| BonsaiError::Spend(format!("sign t1 input: {err:?}")))?;
        }
        if let Some(err) = sighash_err {
            return Err(BonsaiError::Spend(err));
        }
        t_bundle
            .finalize_spends()
            .map_err(|err| BonsaiError::Spend(format!("finalize t1 input: {err:?}")))?;
    } else {
        return Err(BonsaiError::Spend(
            "builder produced no transparent bundle".into(),
        ));
    }

    let authorized_transparent = parts
        .transparent
        .as_ref()
        .ok_or_else(|| BonsaiError::Spend("missing transparent bundle".into()))?
        .extract()
        .map_err(|err| BonsaiError::Spend(format!("extract t1 bundle: {err:?}")))?
        .map(|b| b.map_authorization(Bind));
    let authorized_pq = parts
        .pq_transparent
        .as_ref()
        .ok_or_else(|| BonsaiError::Spend("missing Bonsai bundle".into()))?
        .extract()
        .map_err(|err| BonsaiError::Spend(format!("extract Bonsai bundle: {err:?}")))?;

    let transaction = TransactionData::<Authorized>::from_parts_v7_with_pq(
        parts.consensus_branch_id,
        parts.lock_time,
        parts.expiry_height,
        authorized_transparent,
        None,
        None,
        None,
        fields,
        authorized_pq,
    )
    .map_err(|err| BonsaiError::Spend(err.to_string()))?
    .freeze()
    .map_err(|err| BonsaiError::Spend(err.to_string()))?;

    let mut raw = Vec::new();
    transaction
        .write(&mut raw)
        .map_err(|err| BonsaiError::Spend(err.to_string()))?;

    Ok(SignedSpend {
        txid: transaction.txid().to_string(),
        raw,
        recipient: to.address,
        paid_zatoshis: paid,
        fee_zatoshis: fee,
        change_zatoshis: 0,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{receive_address, receive_commitment, watch_transaction};
    use transparent::bundle::TxIn;

    #[test]
    fn derives_mainnet_t1_address() {
        let addr32 = t1_receive_address(&[7u8; 32]).unwrap();
        let addr64 = t1_receive_address(&[9u8; 64]).unwrap();
        assert!(addr32.starts_with("t1"), "got {addr32}");
        assert!(addr64.starts_with("t1"), "got {addr64}");
        assert_ne!(addr32, addr64);
    }

    #[test]
    fn sweeps_t1_coin_into_bonsai_tu1() {
        let seed = [11u8; 64];
        let nu8_height = 3_685_000;
        let key = derive_t1_key(&seed, nu8_height).unwrap();
        let funding_amount = 100_000u64;
        let funding_bundle = transparent::bundle::Bundle {
            vin: vec![TxIn::from_parts(
                OutPoint::new([1u8; 32], 0),
                Script::default(),
                0xffff_ffff,
            )],
            vout: vec![TxOut::new(
                Zatoshis::const_from_u64(funding_amount),
                key.script.clone(),
            )],
            authorization: TransparentAuthorized,
        };
        let funding_tx = TransactionData::<Authorized>::from_parts(
            TxVersion::V5,
            BranchId::Nu6,
            0,
            BlockHeight::from_u32(0),
            Some(funding_bundle),
            None,
            None,
            None,
        )
        .freeze()
        .unwrap();
        let mut funding_raw = Vec::new();
        funding_tx.write(&mut funding_raw).unwrap();

        let watched = watch_t1_transaction(&funding_raw, &seed).unwrap();
        assert_eq!(watched.received.len(), 1);
        assert_eq!(watched.received[0].zatoshis, funding_amount);

        let swept = sweep_t1_to_bonsai(&seed, nu8_height, nu8_height + 10, &funding_raw).unwrap();
        assert_eq!(swept.recipient, receive_address(&seed, nu8_height).unwrap());
        assert!(swept.fee_zatoshis > 0);
        assert_eq!(swept.paid_zatoshis + swept.fee_zatoshis, funding_amount);

        let commitment = receive_commitment(&seed, nu8_height).unwrap();
        let seen = watch_transaction(&swept.raw, &commitment).unwrap();
        assert_eq!(seen.received.len(), 1);
        assert_eq!(seen.received[0].zatoshis, swept.paid_zatoshis);
    }
}
