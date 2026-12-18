//! Ironwood (NU6.3) V6 transaction building for normal sends.

use crate::error::{NozyError, NozyResult};
use crate::fee_policy::{pilot_expiry_height, PILOT_EXPIRY_MAX_REBUILD_ATTEMPTS};
use crate::ironwood::IronwoodAwareMainNetwork;
use crate::ironwood_tree_codec::{
    ironwood_incremental_witness_from_bytes, ironwood_incremental_witness_to_bytes,
};
use crate::ironwood_witness::ironwood_merkle_path_from_witness;
use crate::notes::{NoteScanner, SpendableNote};
use crate::nu8::Nu8AwareTestNetwork;
use crate::orchard_tx::{
    decode_orchard_outputs, select_covering_spend_notes, OrchardBuiltSpend, PaymentOutput,
};
use crate::orchard_witness::{
    advance_witness_with_cmxs, merkle_hash_from_cmx_bytes, witness_root_matches_anchor,
};
use crate::shielded_pool::ShieldedPool;
use crate::zebra_integration::ZebraClient;
use async_trait::async_trait;
use futures::future::join_all;
use orchard::circuit::{OrchardCircuitVersion, ProvingKey};
use orchard::keys::{FullViewingKey, SpendAuthorizingKey};
use orchard::tree::{Anchor, MerklePath};
use orchard::Address as OrchardAddress;
use pczt::roles::{
    creator::Creator, io_finalizer::IoFinalizer, prover::Prover, signer::Signer,
    tx_extractor::TransactionExtractor,
};
use std::sync::{Arc, OnceLock};
use zcash_primitives::transaction::builder::{BuildConfig, Builder};
use zcash_primitives::transaction::fees::{transparent::InputSize, FeeRule};
use zcash_protocol::consensus::{BlockHeight, NetworkType, Parameters};
use zcash_protocol::memo::MemoBytes;
use zcash_protocol::value::Zatoshis;

static IRONWOOD_PROVING_KEY: OnceLock<Arc<ProvingKey>> = OnceLock::new();

fn ironwood_proving_key() -> &'static Arc<ProvingKey> {
    IRONWOOD_PROVING_KEY
        .get_or_init(|| Arc::new(ProvingKey::build(OrchardCircuitVersion::PostNu6_3)))
}

/// Eagerly build the global Ironwood Halo2 proving key (CPU-heavy; cached after first call).
pub fn warm_ironwood_proving_key() {
    let _ = ironwood_proving_key();
}

struct FixedSendFeeRule {
    fee: Zatoshis,
}

impl FeeRule for FixedSendFeeRule {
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

/// Supplies Ironwood anchor + Merkle path for a spend.
#[async_trait]
pub trait IronwoodWitnessProvider: Send + Sync {
    async fn prepare_spend_anchor_and_path(
        &self,
        zebra: &ZebraClient,
        note: &SpendableNote,
        anchor_height: u32,
    ) -> NozyResult<(Anchor, MerklePath)>;
}

pub struct ZebraJsonRpcIronwoodWitnessProvider;

pub(crate) async fn fetch_ironwood_cmx_nodes_for_height(
    zebra: &ZebraClient,
    height: u32,
) -> NozyResult<Vec<orchard::tree::MerkleHashOrchard>> {
    let hash = zebra.get_block_hash(height).await?;
    let block_data = zebra.get_block_by_hash(&hash, 2).await?;
    let v = serde_json::to_value(&block_data)
        .map_err(|e| NozyError::InvalidOperation(format!("block JSON: {e}")))?;
    let txs = NoteScanner::parse_block_data(&v, height)?;
    let mut nodes = Vec::new();
    for tx in &txs {
        for action in &tx.ironwood_actions {
            nodes.push(merkle_hash_from_cmx_bytes(&action.cmx)?);
        }
    }
    Ok(nodes)
}

async fn advance_ironwood_witness_from_zebra_blocks(
    witness: &mut crate::ironwood_tree_codec::IronwoodIncrementalWitness,
    zebra: &ZebraClient,
    from_height_exclusive: u32,
    to_height_inclusive: u32,
) -> NozyResult<()> {
    if from_height_exclusive >= to_height_inclusive {
        return Ok(());
    }
    let heights: Vec<u32> = (from_height_exclusive + 1..=to_height_inclusive).collect();
    let parallel = crate::send_readiness::WITNESS_CATCHUP_PARALLEL_BLOCKS.max(1);
    for chunk in heights.chunks(parallel) {
        let fetch_futures: Vec<_> = chunk
            .iter()
            .map(|&h| fetch_ironwood_cmx_nodes_for_height(zebra, h))
            .collect();
        let batch = join_all(fetch_futures).await;
        for nodes in batch {
            for node in nodes? {
                advance_witness_with_cmxs(witness, std::iter::once(node))?;
            }
        }
    }
    Ok(())
}

#[async_trait]
impl IronwoodWitnessProvider for ZebraJsonRpcIronwoodWitnessProvider {
    async fn prepare_spend_anchor_and_path(
        &self,
        zebra: &ZebraClient,
        note: &SpendableNote,
        anchor_height: u32,
    ) -> NozyResult<(Anchor, MerklePath)> {
        let witness_hex = note.ironwood_incremental_witness_hex.as_ref().ok_or_else(|| {
            NozyError::InvalidOperation(
                "Missing Ironwood incremental witness on note: scan with JSON-RPC Zebra (rescan if needed)."
                    .to_string(),
            )
        })?;
        let bytes = hex::decode(witness_hex).map_err(|e| {
            NozyError::InvalidOperation(format!("ironwood_incremental_witness_hex decode: {e}"))
        })?;
        let mut witness = ironwood_incremental_witness_from_bytes(&bytes)?;

        let stored_tip = note.ironwood_witness_tip_height.unwrap_or(0);
        if stored_tip < anchor_height {
            advance_ironwood_witness_from_zebra_blocks(
                &mut witness,
                zebra,
                stored_tip,
                anchor_height,
            )
            .await?;
        }

        let ts = zebra.get_ironwood_tree_state(anchor_height).await?;
        let witness_matches = witness_root_matches_anchor(&witness, &ts.anchor);
        if !witness_matches {
            return Err(NozyError::InvalidOperation(
                "Ironwood witness does not match z_gettreestate (rescan or wait for sync)."
                    .to_string(),
            ));
        }

        ironwood_merkle_path_from_witness(&witness)
    }
}

pub fn select_single_ironwood_spend_note<'a>(
    spendable_notes: &'a [SpendableNote],
    amount_zatoshis: u64,
    fee_zatoshis: u64,
) -> NozyResult<&'a SpendableNote> {
    let needed = amount_zatoshis.saturating_add(fee_zatoshis);
    let mut best: Option<&SpendableNote> = None;
    for note in spendable_notes
        .iter()
        .filter(|n| !n.orchard_note.spent && n.pool == ShieldedPool::Ironwood)
    {
        if note.orchard_note.value >= needed {
            best = match best {
                None => Some(note),
                Some(current) if note.orchard_note.value < current.orchard_note.value => Some(note),
                _ => best,
            };
        }
    }
    best.ok_or_else(|| {
        let ironwood_values: Vec<u64> = spendable_notes
            .iter()
            .filter(|n| !n.orchard_note.spent && n.pool == ShieldedPool::Ironwood)
            .map(|n| n.orchard_note.value)
            .collect();
        let ironwood_total: u64 = ironwood_values.iter().copied().sum();
        let ironwood_max = ironwood_values.iter().copied().max().unwrap_or(0);
        let needed_zec = needed as f64 / 100_000_000.0;
        let max_zec = ironwood_max as f64 / 100_000_000.0;
        let total_zec = ironwood_total as f64 / 100_000_000.0;
        let suggested = ironwood_max.saturating_sub(fee_zatoshis);
        let suggested_zec = suggested as f64 / 100_000_000.0;
        NozyError::InvalidOperation(format!(
            "Largest Ironwood note is {max_zec:.8} ZEC; this send needs {needed_zec:.8} ZEC including fee. Combined Ironwood is {total_zec:.8} ZEC (still short of amount + fee). Multi-note spends are not supported yet. Send at most {suggested_zec:.8} ZEC."
        ))
    })
}

pub async fn build_single_ironwood_spend(
    zebra_client: &ZebraClient,
    witness_provider: &dyn IronwoodWitnessProvider,
    spendable_notes: &[SpendableNote],
    recipient_address: &str,
    amount_zatoshis: u64,
    fee_zatoshis: u64,
    memo: Option<&[u8]>,
    expiry_delta_blocks: u32,
) -> NozyResult<OrchardBuiltSpend> {
    let output = PaymentOutput::new(recipient_address, amount_zatoshis, memo.map(Vec::from));
    build_ironwood_spend_inner(
        zebra_client,
        witness_provider,
        spendable_notes,
        std::slice::from_ref(&output),
        fee_zatoshis,
        expiry_delta_blocks,
        None,
    )
    .await
}

/// Build, prove, and sign a multi-recipient Ironwood V6 transaction, spending as many
/// Ironwood notes as the combined recipient amounts and fee require.
pub async fn build_batch_ironwood_spend(
    zebra_client: &ZebraClient,
    witness_provider: &dyn IronwoodWitnessProvider,
    spendable_notes: &[SpendableNote],
    outputs: &[PaymentOutput],
    fee_zatoshis: u64,
    expiry_delta_blocks: u32,
) -> NozyResult<OrchardBuiltSpend> {
    build_ironwood_spend_inner(
        zebra_client,
        witness_provider,
        spendable_notes,
        outputs,
        fee_zatoshis,
        expiry_delta_blocks,
        None,
    )
    .await
}

/// Same spend as [`build_single_ironwood_spend`], with the anchor and tip already
/// taken from lightwalletd. The zebra client is not contacted.
pub async fn build_single_ironwood_spend_prepared(
    zebra_client: &ZebraClient,
    spend_note: &SpendableNote,
    recipient_address: &str,
    amount_zatoshis: u64,
    fee_zatoshis: u64,
    memo: Option<&[u8]>,
    expiry_delta_blocks: u32,
    tip_height: u32,
    anchor: Anchor,
    merkle_path: MerklePath,
) -> NozyResult<OrchardBuiltSpend> {
    let output = PaymentOutput::new(recipient_address, amount_zatoshis, memo.map(Vec::from));
    build_ironwood_spend_inner(
        zebra_client,
        &ZebraJsonRpcIronwoodWitnessProvider,
        std::slice::from_ref(spend_note),
        std::slice::from_ref(&output),
        fee_zatoshis,
        expiry_delta_blocks,
        Some((tip_height, anchor, merkle_path)),
    )
    .await
}

async fn build_ironwood_spend_inner(
    zebra_client: &ZebraClient,
    witness_provider: &dyn IronwoodWitnessProvider,
    spendable_notes: &[SpendableNote],
    outputs: &[PaymentOutput],
    fee_zatoshis: u64,
    expiry_delta_blocks: u32,
    prepared: Option<(u32, Anchor, MerklePath)>,
) -> NozyResult<OrchardBuiltSpend> {
    let (network_type, decoded_outputs, total_amount_zatoshis) = decode_orchard_outputs(outputs)?;
    crate::nu8::prepare_nu8_for(network_type).await;

    let selected_notes: Vec<SpendableNote> = if prepared.is_some() {
        vec![select_single_ironwood_spend_note(
            spendable_notes,
            total_amount_zatoshis,
            fee_zatoshis,
        )?
        .clone()]
    } else {
        let candidates: Vec<SpendableNote> = spendable_notes
            .iter()
            .filter(|n| !n.orchard_note.spent && n.pool == ShieldedPool::Ironwood)
            .cloned()
            .collect();
        select_covering_spend_notes(&candidates, total_amount_zatoshis, fee_zatoshis)?
            .into_iter()
            .cloned()
            .collect()
    };
    let total_input_value: u64 = selected_notes.iter().map(|n| n.orchard_note.value).sum();
    let needed = total_amount_zatoshis
        .checked_add(fee_zatoshis)
        .ok_or_else(|| {
            NozyError::InvalidOperation("Total amount and fee overflow maximum value.".into())
        })?;
    if selected_notes.is_empty() || total_input_value < needed {
        return Err(NozyError::InvalidOperation(
            "Selected notes do not cover the amount and fee.".into(),
        ));
    }
    let change_amount = total_input_value - needed;

    let mut prepared_outputs: Vec<(OrchardAddress, Zatoshis, MemoBytes)> =
        Vec::with_capacity(decoded_outputs.len());
    let mut max_memo_len: usize = 0;
    for out in decoded_outputs {
        let value = Zatoshis::from_u64(out.amount_zatoshis)
            .map_err(|_| NozyError::InvalidOperation("Invalid Ironwood send amount".to_string()))?;
        let raw_memo = out.memo.as_deref().unwrap_or(&[]);
        max_memo_len = max_memo_len.max(raw_memo.len());
        let memo_bytes = MemoBytes::from_bytes(raw_memo).map_err(|e| {
            NozyError::InvalidOperation(format!("Invalid memo for Ironwood send: {e:?}"))
        })?;
        prepared_outputs.push((out.address, value, memo_bytes));
    }
    let fee = Zatoshis::from_u64(fee_zatoshis)
        .map_err(|_| NozyError::InvalidOperation("Invalid Ironwood send fee".to_string()))?;
    let fee_rule = FixedSendFeeRule { fee };

    let change_address = selected_notes[0].orchard_note.address.clone();

    for attempt in 1..=PILOT_EXPIRY_MAX_REBUILD_ATTEMPTS {
        if attempt > 1 {
            println!(
                "Ironwood proof outran pilot expiry; rebuilding ({attempt}/{PILOT_EXPIRY_MAX_REBUILD_ATTEMPTS})"
            );
        }

        let chain_tip = if let Some((tip, _, _)) = &prepared {
            *tip
        } else {
            zebra_client.get_best_block_height().await?
        };
        println!(
            "Spending {} Ironwood note(s), {} zatoshis in",
            selected_notes.len(),
            total_input_value
        );
        let block =
            crate::fee_policy::FeeBlock::next_block(network_type == NetworkType::Main, chain_tip);
        let out_count = u32::try_from(prepared_outputs.len()).unwrap_or(u32::MAX);
        let shape = crate::fee_policy::OrchardSendFeeShape::for_batch(
            selected_notes.len() as u32,
            out_count,
            change_amount > 0,
            max_memo_len,
        );
        let required_fee = crate::fee_policy::fee_zatoshis(&shape, true, block);
        if fee_zatoshis < required_fee {
            return Err(NozyError::InvalidOperation(format!(
                "Fee {fee_zatoshis} zats is below ZIP-317 minimum {required_fee} zats for a {}-note, {}-recipient send",
                selected_notes.len(),
                prepared_outputs.len()
            )));
        }

        let mut spend_parts = Vec::with_capacity(selected_notes.len());
        let mut shared_anchor: Option<Anchor> = None;
        if let Some((_, anchor, path)) = &prepared {
            let note = &selected_notes[0];
            shared_anchor = Some(anchor.clone());
            spend_parts.push((
                FullViewingKey::from(&note.spending_key),
                note.orchard_note.note.clone(),
                path.clone(),
                SpendAuthorizingKey::from(&note.spending_key),
            ));
        } else {
            for note in &selected_notes {
                let (anchor, path) = witness_provider
                    .prepare_spend_anchor_and_path(zebra_client, note, chain_tip)
                    .await?;
                if let Some(expected) = &shared_anchor {
                    if anchor != *expected {
                        return Err(NozyError::InvalidOperation(
                            "Note witnesses disagree on the Ironwood anchor. Rescan and retry the send."
                                .into(),
                        ));
                    }
                } else {
                    shared_anchor = Some(anchor);
                }
                spend_parts.push((
                    FullViewingKey::from(&note.spending_key),
                    note.orchard_note.note.clone(),
                    path,
                    SpendAuthorizingKey::from(&note.spending_key),
                ));
            }
        }
        let ironwood_anchor = shared_anchor.ok_or_else(|| {
            NozyError::InvalidOperation("No notes selected for this send.".into())
        })?;
        let target_height = BlockHeight::from_u32(chain_tip.saturating_add(1));
        let build_config = BuildConfig::Standard {
            sapling_anchor: None,
            orchard_anchor: None,
            ironwood_anchor: Some(ironwood_anchor),
        };

        macro_rules! build_pczt_for_network {
            ($params:expr) => {{
                let mut builder = Builder::new($params, target_height, build_config);
                for (fvk, note, path, _) in &spend_parts {
                    builder
                        .add_ironwood_spend::<core::convert::Infallible>(
                            fvk.clone(),
                            note.clone(),
                            path.clone(),
                        )
                        .map_err(|e| {
                            NozyError::InvalidOperation(format!("add_ironwood_spend: {e:?}"))
                        })?;
                }
                for (addr, value, memo_bytes) in &prepared_outputs {
                    builder
                        .add_ironwood_output::<core::convert::Infallible>(
                            None,
                            addr.clone(),
                            *value,
                            memo_bytes.clone(),
                        )
                        .map_err(|e| {
                            NozyError::InvalidOperation(format!("add_ironwood_output: {e:?}"))
                        })?;
                }

                if change_amount > 0 {
                    let change_value = Zatoshis::from_u64(change_amount).map_err(|_| {
                        NozyError::InvalidOperation("Invalid Ironwood change amount".to_string())
                    })?;
                    builder
                        .add_ironwood_output::<core::convert::Infallible>(
                            None,
                            change_address.clone(),
                            change_value,
                            MemoBytes::empty(),
                        )
                        .map_err(|e| {
                            NozyError::InvalidOperation(format!(
                                "add_ironwood_output (change): {e:?}"
                            ))
                        })?;
                }

                let parts = builder
                    .build_for_pczt(rand::rngs::OsRng, &fee_rule)
                    .map_err(|e| NozyError::InvalidOperation(format!("build_for_pczt: {e:?}")))?
                    .pczt_parts;
                Creator::build_from_parts(parts).ok_or_else(|| {
                    NozyError::InvalidOperation(
                        "PCZT creator: incompatible V6 Ironwood send parts".to_string(),
                    )
                })
            }};
        }

        let pczt = match network_type {
            NetworkType::Main => build_pczt_for_network!(IronwoodAwareMainNetwork)?,
            NetworkType::Test | NetworkType::Regtest => {
                build_pczt_for_network!(Nu8AwareTestNetwork)?
            }
        };

        let proving_key = ironwood_proving_key();
        let pczt = Prover::new(pczt)
            .create_ironwood_proof(proving_key.as_ref())
            .map_err(|e| NozyError::InvalidOperation(format!("create_ironwood_proof: {e:?}")))?
            .finish();

        let pczt = IoFinalizer::new(pczt).finalize_io().map_err(|e| {
            NozyError::InvalidOperation(format!("ironwood send io_finalize: {e:?}"))
        })?;

        let ironwood_action_count = pczt.ironwood().actions().len();
        let mut signer = Signer::new(pczt)
            .map_err(|e| NozyError::InvalidOperation(format!("ironwood signer init: {e:?}")))?;
        let mut signed_count = 0usize;
        for index in 0..ironwood_action_count {
            for (_, _, _, ask) in &spend_parts {
                if signer.sign_ironwood(index, ask).is_ok() {
                    signed_count += 1;
                    break;
                }
            }
        }
        if signed_count < selected_notes.len() {
            return Err(NozyError::InvalidOperation(
                "Ironwood spend signatures did not cover every selected note.".to_string(),
            ));
        }
        let pczt = signer.finish();

        let verifying_key = orchard::circuit::VerifyingKey::build(
            orchard::circuit::OrchardCircuitVersion::PostNu6_3,
        );
        let tx = TransactionExtractor::new(pczt)
            .with_orchard(&verifying_key)
            .extract()
            .map_err(|e| NozyError::InvalidOperation(format!("ironwood tx extract: {e:?}")))?;

        let expiry_tip = if let Some((tip, _, _)) = &prepared {
            *tip
        } else {
            zebra_client.get_best_block_height().await?
        };
        let expiry_height_u32 = pilot_expiry_height(expiry_tip, expiry_delta_blocks);
        let txid = tx.txid().to_string();
        let mut raw_transaction = Vec::new();
        tx.write(&mut raw_transaction)
            .map_err(|e| NozyError::InvalidOperation(format!("ironwood tx serialize: {e}")))?;

        return Ok(OrchardBuiltSpend {
            raw_transaction,
            txid,
            expiry_height: expiry_height_u32,
        });
    }

    Err(NozyError::InvalidOperation(
        "Ironwood send exceeded pilot expiry rebuild attempts".to_string(),
    ))
}

/// Advance persisted Ironwood note witnesses through chain tip.
///
/// After catch-up, the witness root is checked against `z_gettreestate`. On mismatch the
/// witness hex is cleared so a discovery-height rebuild can run instead of leaving a
/// tip height that claims sync while the Merkle root is wrong.
pub async fn refresh_ironwood_cached_witnesses_to_tip(
    zebra: &ZebraClient,
    notes: &mut [crate::notes::SerializableOrchardNote],
    chain_tip: u32,
) -> NozyResult<u32> {
    let mut updated = 0u32;
    for note in notes
        .iter_mut()
        .filter(|n| !n.spent && n.pool == ShieldedPool::Ironwood)
    {
        let Some(ref witness_hex) = note.ironwood_incremental_witness_hex else {
            continue;
        };
        if witness_hex.is_empty() {
            continue;
        }
        let stored_tip = note.ironwood_witness_tip_height.unwrap_or(0);
        if stored_tip >= chain_tip {
            let bytes = hex::decode(witness_hex).map_err(|e| {
                NozyError::InvalidOperation(format!("ironwood_incremental_witness_hex decode: {e}"))
            })?;
            let witness = ironwood_incremental_witness_from_bytes(&bytes)?;
            let ts = zebra
                .get_ironwood_tree_state(stored_tip.min(chain_tip))
                .await?;
            if !witness_root_matches_anchor(&witness, &ts.anchor) {
                note.set_witness_for_pool(None, None);
            }
            continue;
        }
        let bytes = hex::decode(witness_hex).map_err(|e| {
            NozyError::InvalidOperation(format!("ironwood_incremental_witness_hex decode: {e}"))
        })?;
        let mut witness = ironwood_incremental_witness_from_bytes(&bytes)?;
        advance_ironwood_witness_from_zebra_blocks(&mut witness, zebra, stored_tip, chain_tip)
            .await?;
        let ts = zebra.get_ironwood_tree_state(chain_tip).await?;
        if !witness_root_matches_anchor(&witness, &ts.anchor) {
            note.set_witness_for_pool(None, None);
            continue;
        }
        note.ironwood_incremental_witness_hex = Some(hex::encode(
            ironwood_incremental_witness_to_bytes(&witness)?,
        ));
        note.ironwood_witness_tip_height = Some(chain_tip);
        updated += 1;
    }
    Ok(updated)
}

/// Clear Ironwood witnesses and rebuild them from each note's discovery block, then
/// catch up to `chain_tip` with a treestate check.
///
/// Multi-block `scan_notes` does not track witnesses (`start == end` only). Call this
/// when persisted Ironwood hex is missing or known bad.
pub async fn rebuild_ironwood_witnesses_from_discovery(
    wallet: &crate::hd_wallet::HDWallet,
    zebra: &ZebraClient,
    notes: &mut Vec<crate::notes::SerializableOrchardNote>,
    chain_tip: u32,
) -> NozyResult<u32> {
    use crate::notes::{merge_scanned_notes, NoteScanner};

    let mut heights: Vec<u32> = notes
        .iter()
        .filter(|n| !n.spent && n.pool == ShieldedPool::Ironwood)
        .map(|n| n.block_height)
        .collect();
    heights.sort_unstable();
    heights.dedup();
    if heights.is_empty() {
        return Ok(0);
    }

    for note in notes
        .iter_mut()
        .filter(|n| !n.spent && n.pool == ShieldedPool::Ironwood)
    {
        note.set_witness_for_pool(None, None);
    }

    let mut scanner = NoteScanner::new(wallet, zebra.clone());
    for h in &heights {
        let (scan_result, _) = scanner.scan_notes(Some(*h), Some(*h)).await?;
        merge_scanned_notes(notes, &scan_result.notes);
    }

    let updated = refresh_ironwood_cached_witnesses_to_tip(zebra, notes, chain_tip).await?;

    let still_missing = notes
        .iter()
        .filter(|n| {
            !n.spent
                && n.pool == ShieldedPool::Ironwood
                && !n.witness_hex_for_pool().is_some_and(|w| !w.is_empty())
        })
        .count();

    if still_missing > 0 {
        return Err(NozyError::InvalidOperation(format!(
            "Ironwood witness rebuild left {still_missing} note(s) without a matching treestate root"
        )));
    }
    Ok(updated)
}
