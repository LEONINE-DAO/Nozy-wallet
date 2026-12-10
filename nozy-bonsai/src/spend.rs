//! Spend one Bonsai coin into the next external index.
//!
//! The builder's random generator is only consumed by shielded bundles. This
//! spend has none, so the generator is a fixed seed and does not enter the
//! transaction.

use crate::address::Derived;
use crate::error::BonsaiError;
use crate::fork::ForkAt;
use rand::rngs::StdRng;
use rand::SeedableRng;
use secrecy::SecretVec;
use transparent::bundle::OutPoint;
use transparent::pq::ParameterSet;
use zakura_pq_keys::{PqSignRequest, PqSigner, SeedPqSigner};
use zcash_primitives::transaction::builder::{BuildConfig, Builder, BundlePadding};
use zcash_primitives::transaction::fees::zip317::FeeRule;
use zcash_primitives::transaction::v7::{pq_outpoint, PqTxOut, V7Fields, ValueDeltas};
use zcash_primitives::transaction::{
    Authorization, Authorized, Transaction, TransactionData, TxVersion,
};
use zcash_protocol::consensus::{BlockHeight, BranchId};
use zcash_protocol::value::{ZatBalance, Zatoshis};

/// The coin a faucet transaction paid to this seed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BonsaiCoin {
    pub prevout_txid: [u8; 32],
    pub prevout_index: u32,
    pub value_zatoshis: u64,
}

/// A signed ZIP 248 v7 transaction.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SignedSpend {
    pub txid: String,
    pub raw: Vec<u8>,
    pub recipient: String,
    pub paid_zatoshis: u64,
    pub fee_zatoshis: u64,
}

struct Effects;

impl Authorization for Effects {
    type TransparentAuth = transparent::bundle::EffectsOnly;
    type SaplingAuth = sapling::bundle::EffectsOnly;
    type OrchardAuth = orchard::bundle::EffectsOnly;
}

/// The Bonsai output in `raw_tx` whose commitment is `commitment`.
pub fn coin_paying(raw_tx: &[u8], commitment: &[u8; 32]) -> Result<BonsaiCoin, BonsaiError> {
    let tx = Transaction::read(std::io::Cursor::new(raw_tx), BranchId::Nu8).map_err(|err| {
        BonsaiError::Spend(format!("could not read the faucet transaction: {err}"))
    })?;
    let parts = tx.pq_parts().ok_or(BonsaiError::Coin)?;
    let legacy_outputs = tx
        .transparent_bundle()
        .map(|bundle| bundle.vout.len())
        .unwrap_or(0);
    for (index, output) in parts.outputs().iter().enumerate() {
        if output.parameters() != ParameterSet::Bonsai || output.commitment() != commitment {
            continue;
        }
        let outpoint = pq_outpoint(tx.txid(), legacy_outputs, index).ok_or(BonsaiError::Coin)?;
        return Ok(BonsaiCoin {
            prevout_txid: *outpoint.hash(),
            prevout_index: outpoint.n(),
            value_zatoshis: output.value().into_u64(),
        });
    }
    Err(BonsaiError::Coin)
}

/// Spend `coin`, which pays `from_index`, to `to_index` of the same throwaway seed.
///
/// `target_height` is the next block the transaction hopes to enter. It must be
/// at or after `nu8_height`.
pub fn spend_coin(
    seed: &[u8],
    nu8_height: u32,
    target_height: u32,
    coin: &BonsaiCoin,
    from_index: u32,
    to_index: u32,
) -> Result<SignedSpend, BonsaiError> {
    if target_height < nu8_height {
        return Err(BonsaiError::Spend(
            "the chain tip is still before the NU8 height".into(),
        ));
    }
    let from = crate::address::external_key(seed, nu8_height, from_index)?;
    let to = crate::address::external_key(seed, nu8_height, to_index)?;
    let fee = fee_for(nu8_height, target_height, &from, coin, &to)?;
    let paid = coin
        .value_zatoshis
        .checked_sub(fee)
        .filter(|value| *value > 0)
        .ok_or(BonsaiError::Fee)?;
    let builder = funded(nu8_height, target_height, &from, coin, Some((&to, paid)))?;
    let quoted = quote(&builder)?;
    if quoted != fee {
        return Err(BonsaiError::Spend(format!(
            "the fee changed from {fee} to {quoted} zatoshis once the output was added"
        )));
    }
    let built = builder
        .build_for_pczt(StdRng::seed_from_u64(1), &FeeRule::standard())
        .map_err(|err| BonsaiError::Spend(err.to_string()))?;
    let mut parts = built.pczt_parts;
    let pq = parts
        .pq_transparent
        .as_mut()
        .ok_or_else(|| BonsaiError::Spend("the builder produced no Bonsai bundle".into()))?;
    let fields = value_fields(coin.value_zatoshis, paid)?;
    let effects = TransactionData::<Effects>::from_parts_v7_with_pq(
        parts.consensus_branch_id,
        parts.lock_time,
        parts.expiry_height,
        None,
        None,
        None,
        None,
        fields.clone(),
        pq.extract_effects(),
    )
    .map_err(|err| BonsaiError::Spend(err.to_string()))?;

    let secret = SecretVec::new(seed.to_vec());
    let mut signer = SeedPqSigner::new(
        &secret,
        &ForkAt { nu8_height },
        BlockHeight::from_u32(target_height),
    )
    .map_err(|err| BonsaiError::Signer(err.to_string()))?;
    let origin = from.origin;
    let public_key = from.public_key;
    pq.sign(&effects, |request| {
        if request.public_key() != public_key {
            return Err(BonsaiError::Spend(
                "the spend asks for a different Bonsai key".into(),
            ));
        }
        let signature = signer
            .sign(&[PqSignRequest {
                origin,
                message: request.digest().to_vec(),
                ctx: request.signing_context().to_vec(),
            }])
            .map_err(|err| BonsaiError::Signer(err.to_string()))?;
        Ok(Some(
            signature
                .into_iter()
                .next()
                .ok_or_else(|| BonsaiError::Spend("the signer returned no signature".into()))?
                .0,
        ))
    })
    .map_err(|err| BonsaiError::Spend(err.to_string()))?;
    pq.finalize_spends()
        .map_err(|err| BonsaiError::Spend(err.to_string()))?;
    let authorized_pq = pq
        .extract()
        .map_err(|err| BonsaiError::Spend(err.to_string()))?
        .ok_or_else(|| BonsaiError::Spend("the signed bundle was empty".into()))?;
    let transaction = TransactionData::<Authorized>::from_parts_v7_with_pq(
        parts.consensus_branch_id,
        parts.lock_time,
        parts.expiry_height,
        None,
        None,
        None,
        None,
        fields,
        Some(authorized_pq),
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
    })
}

fn value_fields(input: u64, output: u64) -> Result<V7Fields, BonsaiError> {
    let input = zatoshis(input)?;
    let output = zatoshis(output)?;
    let delta = (ZatBalance::from(input) - ZatBalance::from(output)).ok_or(BonsaiError::Fee)?;
    let mut value_deltas = ValueDeltas::default();
    value_deltas.transparent = delta;
    value_deltas.fee = -delta;
    let mut fields = V7Fields::default();
    fields.value_deltas = value_deltas;
    Ok(fields)
}

fn fee_for(
    nu8_height: u32,
    target_height: u32,
    from: &Derived,
    coin: &BonsaiCoin,
    to: &Derived,
) -> Result<u64, BonsaiError> {
    // One zat output counts the same serialized size as the real output.
    let probe = funded(nu8_height, target_height, from, coin, Some((to, 1)))?;
    quote(&probe)
}

fn quote(builder: &Builder<ForkAt, ()>) -> Result<u64, BonsaiError> {
    Ok(builder
        .get_fee(&FeeRule::standard())
        .map_err(|err| BonsaiError::Spend(err.to_string()))?
        .into_u64())
}

fn funded(
    nu8_height: u32,
    target_height: u32,
    from: &Derived,
    coin: &BonsaiCoin,
    output: Option<(&Derived, u64)>,
) -> Result<Builder<ForkAt, ()>, BonsaiError> {
    let mut builder = Builder::new(
        ForkAt { nu8_height },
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
    let spent = PqTxOut::new(
        zatoshis(coin.value_zatoshis)?,
        ParameterSet::Bonsai,
        from.commitment,
    );
    builder
        .add_transparent_pq_input_external::<core::convert::Infallible>(
            &from.public_key,
            OutPoint::new(coin.prevout_txid, coin.prevout_index),
            spent,
        )
        .map_err(|err| BonsaiError::Spend(err.to_string()))?;
    if let Some((to, value)) = output {
        builder
            .add_transparent_pq_output::<core::convert::Infallible>(
                ParameterSet::Bonsai,
                &to.commitment,
                zatoshis(value)?,
            )
            .map_err(|err| BonsaiError::Spend(err.to_string()))?;
    }
    Ok(builder)
}

fn zatoshis(value: u64) -> Result<Zatoshis, BonsaiError> {
    Zatoshis::from_u64(value).map_err(|err| BonsaiError::Spend(err.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spends_a_bonsai_coin_to_the_next_index() {
        let seed = [7u8; 32];
        let height = 4_720_144;
        let from = crate::address::external_key(&seed, height, 0).unwrap();
        let coin = BonsaiCoin {
            prevout_txid: [9u8; 32],
            prevout_index: 0,
            value_zatoshis: 20_000_000,
        };
        let signed = spend_coin(&seed, height, height + 10, &coin, 0, 1).unwrap();
        assert!(signed.paid_zatoshis > 0);
        assert!(signed.fee_zatoshis < coin.value_zatoshis);
        assert!(signed.recipient.starts_with("tutest1"));
        assert_ne!(signed.recipient, from.address);

        let parsed = Transaction::read(std::io::Cursor::new(&signed.raw), BranchId::Nu8).unwrap();
        let spent = PqTxOut::new(
            Zatoshis::from_u64(coin.value_zatoshis).unwrap(),
            ParameterSet::Bonsai,
            from.commitment,
        );
        parsed
            .prepare_pq_inputs(&[], &[spent])
            .unwrap()
            .verify(0)
            .unwrap();

        let found = coin_paying(
            &signed.raw,
            &crate::address::external_key(&seed, height, 1)
                .unwrap()
                .commitment,
        )
        .unwrap();
        assert_eq!(found.value_zatoshis, signed.paid_zatoshis);
        assert_eq!(found.prevout_index, 0);
    }

    #[test]
    fn a_short_seed_is_refused_before_signing() {
        let coin = BonsaiCoin {
            prevout_txid: [1u8; 32],
            prevout_index: 0,
            value_zatoshis: 20_000_000,
        };
        assert!(spend_coin(&[1, 2, 3], 4_720_144, 4_720_154, &coin, 0, 1).is_err());
    }
}
