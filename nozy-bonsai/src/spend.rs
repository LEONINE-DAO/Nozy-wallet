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
    pub change_zatoshis: u64,
}

/// One Bonsai output in a transaction that pays `commitment`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WatchedOutput {
    pub txid: String,
    pub vout: u32,
    pub zatoshis: u64,
    /// `hex(prevout hash):index`, matched against [`WatchedInput::outpoint`].
    pub outpoint: String,
}

/// One Bonsai input, as the outpoint it spends.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WatchedInput {
    pub outpoint: String,
}

/// Bonsai outputs and inputs in one raw transaction.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WatchedTx {
    pub txid: String,
    pub received: Vec<WatchedOutput>,
    pub spent: Vec<WatchedInput>,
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
    let fee = fee_for(
        nu8_height,
        target_height,
        &from,
        coin,
        &[(to.commitment, 1)],
    )?;
    let paid = coin
        .value_zatoshis
        .checked_sub(fee)
        .filter(|value| *value > 0)
        .ok_or(BonsaiError::Fee)?;
    let builder = funded(
        nu8_height,
        target_height,
        &from,
        coin,
        &[(to.commitment, paid)],
    )?;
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
        &ForkAt::main(nu8_height),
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
    pq.finalize_spends(&effects)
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
        change_zatoshis: 0,
    })
}

/// What a payment to `recipient` would cost, before it is signed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PaymentQuote {
    pub recipient: String,
    pub paid_zatoshis: u64,
    pub fee_zatoshis: u64,
    pub change_zatoshis: u64,
}

/// Spend `coin` to a testnet Bonsai address.
///
/// `amount` is what the recipient receives. The ZIP 317 fee comes out of the
/// same coin. Any remainder returns to the address that spent it. The key that
/// signs stays the throwaway seed.
pub fn quote_payment(
    seed: &[u8],
    nu8_height: u32,
    target_height: u32,
    coin: &BonsaiCoin,
    from_index: u32,
    recipient: &str,
    amount: u64,
) -> Result<PaymentQuote, BonsaiError> {
    let quote = plan_payment(
        seed,
        nu8_height,
        target_height,
        coin,
        from_index,
        recipient,
        amount,
    )?;
    Ok(PaymentQuote {
        recipient: recipient.trim().to_string(),
        paid_zatoshis: quote.paid,
        fee_zatoshis: quote.fee,
        change_zatoshis: quote.change,
    })
}

/// Sign the payment [`quote_payment`] describes. Broadcast stays with the caller.
pub fn spend_payment(
    seed: &[u8],
    nu8_height: u32,
    target_height: u32,
    coin: &BonsaiCoin,
    from_index: u32,
    recipient: &str,
    amount: u64,
) -> Result<SignedSpend, BonsaiError> {
    let quote = plan_payment(
        seed,
        nu8_height,
        target_height,
        coin,
        from_index,
        recipient,
        amount,
    )?;
    let builder = funded(
        nu8_height,
        target_height,
        &quote.from,
        coin,
        quote.outputs.as_slice(),
    )?;
    let signed = sign_funded(
        seed,
        nu8_height,
        target_height,
        builder,
        &quote.from,
        coin,
        recipient.trim(),
        quote.paid,
        quote.fee,
    )?;
    if signed.fee_zatoshis != quote.fee {
        return Err(BonsaiError::Spend(format!(
            "the fee changed from {} to {} zatoshis once the payment was built",
            quote.fee, signed.fee_zatoshis
        )));
    }
    Ok(SignedSpend {
        change_zatoshis: quote.change,
        ..signed
    })
}

/// Outputs that pay `commitment`, and every Bonsai input in the same transaction.
pub fn watch_transaction(raw_tx: &[u8], commitment: &[u8; 32]) -> Result<WatchedTx, BonsaiError> {
    let tx = Transaction::read(std::io::Cursor::new(raw_tx), BranchId::Nu8)
        .map_err(|err| BonsaiError::Spend(format!("could not read the transaction: {err}")))?;
    let txid = tx.txid().to_string();
    let Some(parts) = tx.pq_parts() else {
        return Ok(WatchedTx {
            txid,
            received: Vec::new(),
            spent: Vec::new(),
        });
    };
    let legacy_outputs = tx
        .transparent_bundle()
        .map(|bundle| bundle.vout.len())
        .unwrap_or(0);
    let mut received = Vec::new();
    for (index, output) in parts.outputs().iter().enumerate() {
        if output.parameters() != ParameterSet::Bonsai || output.commitment() != commitment {
            continue;
        }
        let outpoint = pq_outpoint(tx.txid(), legacy_outputs, index).ok_or(BonsaiError::Coin)?;
        received.push(WatchedOutput {
            txid: txid.clone(),
            vout: outpoint.n(),
            zatoshis: output.value().into_u64(),
            outpoint: outpoint_key(outpoint.hash(), outpoint.n()),
        });
    }
    let spent = parts
        .inputs()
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

fn outpoint_key(hash: &[u8; 32], index: u32) -> String {
    format!("{}:{index}", hex::encode(hash))
}

struct PaymentPlan {
    from: Derived,
    paid: u64,
    fee: u64,
    change: u64,
    outputs: Vec<([u8; 32], u64)>,
}

fn plan_payment(
    seed: &[u8],
    nu8_height: u32,
    target_height: u32,
    coin: &BonsaiCoin,
    from_index: u32,
    recipient: &str,
    amount: u64,
) -> Result<PaymentPlan, BonsaiError> {
    if amount == 0 {
        return Err(BonsaiError::Spend(
            "Enter an amount for the Bonsai address.".into(),
        ));
    }
    let from = crate::address::external_key(seed, nu8_height, from_index)?;
    let recipient_commitment = crate::address::commitment_of_address(recipient)?;
    let one = fee_for(
        nu8_height,
        target_height,
        &from,
        coin,
        &[(recipient_commitment, 1)],
    )?;
    let change_commitment = from.commitment;
    let two = fee_for(
        nu8_height,
        target_height,
        &from,
        coin,
        &[(recipient_commitment, 1), (change_commitment, 1)],
    )?;
    let rest = coin
        .value_zatoshis
        .checked_sub(amount)
        .ok_or(BonsaiError::Fee)?;
    if rest >= one && rest <= two {
        return Ok(PaymentPlan {
            from,
            paid: amount,
            fee: rest,
            change: 0,
            outputs: vec![(recipient_commitment, amount)],
        });
    }
    let change = rest.checked_sub(two).filter(|change| *change > 0);
    let Some(change) = change else {
        return Err(BonsaiError::Spend(
            "That coin does not cover the amount and the public Bonsai fee.".into(),
        ));
    };
    Ok(PaymentPlan {
        from,
        paid: amount,
        fee: two,
        change,
        outputs: vec![(recipient_commitment, amount), (change_commitment, change)],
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
    outputs: &[([u8; 32], u64)],
) -> Result<u64, BonsaiError> {
    // A 1-zat output has the same serialized size as the real output.
    let probe = funded(nu8_height, target_height, from, coin, outputs)?;
    quote(&probe)
}

fn quote(builder: &Builder<ForkAt, ()>) -> Result<u64, BonsaiError> {
    Ok(builder
        .get_fee(&FeeRule::standard())
        .map_err(|err| BonsaiError::Spend(err.to_string()))?
        .into_u64())
}

fn sign_funded(
    seed: &[u8],
    nu8_height: u32,
    target_height: u32,
    builder: Builder<ForkAt, ()>,
    from: &Derived,
    coin: &BonsaiCoin,
    recipient: &str,
    paid: u64,
    fee: u64,
) -> Result<SignedSpend, BonsaiError> {
    let quoted = quote(&builder)?;
    if quoted > fee {
        return Err(BonsaiError::Spend(format!(
            "the public fee rose from {fee} to {quoted} zatoshis"
        )));
    }
    let output_total = coin
        .value_zatoshis
        .checked_sub(fee)
        .ok_or(BonsaiError::Fee)?;
    let built = builder
        .build_for_pczt(StdRng::seed_from_u64(1), &FeeRule::standard())
        .map_err(|err| BonsaiError::Spend(err.to_string()))?;
    let mut parts = built.pczt_parts;
    let pq = parts
        .pq_transparent
        .as_mut()
        .ok_or_else(|| BonsaiError::Spend("the builder produced no Bonsai bundle".into()))?;
    let fields = value_fields(coin.value_zatoshis, output_total)?;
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
        &ForkAt::main(nu8_height),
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
    pq.finalize_spends(&effects)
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
        recipient: recipient.to_string(),
        paid_zatoshis: paid,
        fee_zatoshis: fee,
        change_zatoshis: 0,
    })
}

fn funded(
    nu8_height: u32,
    target_height: u32,
    from: &Derived,
    coin: &BonsaiCoin,
    outputs: &[([u8; 32], u64)],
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
    for (commitment, value) in outputs {
        builder
            .add_transparent_pq_output::<core::convert::Infallible>(
                ParameterSet::Bonsai,
                commitment,
                zatoshis(*value)?,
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
        assert!(signed.recipient.starts_with("tu1"));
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
    fn pays_part_of_a_coin_and_returns_the_change() {
        let seed = [7u8; 32];
        let height = 4_720_144;
        let coin = BonsaiCoin {
            prevout_txid: [9u8; 32],
            prevout_index: 0,
            value_zatoshis: 20_000_000,
        };
        let recipient = crate::address::external_key(&seed, height, 1)
            .unwrap()
            .address;
        let amount = 1_000_000;
        let quote =
            quote_payment(&seed, height, height + 10, &coin, 0, &recipient, amount).unwrap();
        assert_eq!(quote.paid_zatoshis, amount);
        assert!(quote.fee_zatoshis > 0);
        assert!(quote.change_zatoshis > 0);
        assert_eq!(
            quote.paid_zatoshis + quote.fee_zatoshis + quote.change_zatoshis,
            coin.value_zatoshis
        );

        let signed =
            spend_payment(&seed, height, height + 10, &coin, 0, &recipient, amount).unwrap();
        assert_eq!(signed.paid_zatoshis, amount);
        assert_eq!(signed.fee_zatoshis, quote.fee_zatoshis);
        assert_eq!(signed.change_zatoshis, quote.change_zatoshis);
        assert_eq!(signed.recipient, recipient);

        let own = crate::address::external_key(&seed, height, 0)
            .unwrap()
            .commitment;
        let watched = watch_transaction(&signed.raw, &own).unwrap();
        assert_eq!(watched.received.len(), 1);
        assert_eq!(watched.received[0].zatoshis, signed.change_zatoshis);
        assert_eq!(watched.spent.len(), 1);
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
