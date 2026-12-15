use crate::error::{NozyError, NozyResult};
use crate::fee_policy::{pilot_expiry_height, PILOT_EXPIRY_MAX_REBUILD_ATTEMPTS};
use crate::ironwood::IronwoodAwareMainNetwork;
use crate::notes::{NoteScanner, SpendableNote};
use crate::nu8::Nu8AwareTestNetwork;
use crate::orchard_tree_codec::{
    orchard_incremental_witness_from_bytes, OrchardIncrementalWitness,
};
use crate::orchard_witness::{
    advance_witness_with_cmxs, merkle_hash_from_cmx_bytes, merkle_path_from_witness,
    witness_root_matches_anchor,
};
use crate::proving::{OrchardProvingManager, ProvingStatus};
use crate::send_readiness::WITNESS_CATCHUP_PARALLEL_BLOCKS;
use crate::zebra_integration::ZebraClient;
use async_trait::async_trait;
use futures::future::join_all;
use orchard::{
    builder::Builder as OrchardBuilder,
    builder::BundleType,
    bundle::BundleVersion,
    circuit::{OrchardCircuitVersion, ProvingKey},
    keys::FullViewingKey,
    keys::SpendAuthorizingKey,
    tree::Anchor,
    tree::MerklePath,
    value::NoteValue,
    Address as OrchardAddress,
};
use rand::rngs::OsRng;
use std::sync::{Arc, OnceLock};
use zcash_address::unified::{Container, Encoding};
use zcash_primitives::transaction::sighash::{signature_hash, SignableInput};
use zcash_primitives::transaction::txid::TxIdDigester;
use zcash_primitives::transaction::{Authorized, TransactionData, TxVersion, Unauthorized};
use zcash_protocol::consensus::{BlockHeight, BranchId, NetworkType};
use zcash_protocol::value::ZatBalance;

static ORCHARD_PROVING_KEY: OnceLock<Arc<ProvingKey>> = OnceLock::new();

fn orchard_proving_key() -> &'static Arc<ProvingKey> {
    ORCHARD_PROVING_KEY
        .get_or_init(|| Arc::new(ProvingKey::build(OrchardCircuitVersion::FixedPostNu6_2)))
}

/// Eagerly build the global Orchard Halo2 proving key (CPU-heavy; cached after first call).
///
/// Call on wallet unlock or api-server startup so the first send skips cold-start proving setup.
pub fn warm_orchard_proving_key() {
    let _ = orchard_proving_key();
}

/// Result of building a single Orchard spend: canonical v5 raw bytes and ZIP-244 txid hex.
#[derive(Debug, Clone)]
pub struct OrchardBuiltSpend {
    pub raw_transaction: Vec<u8>,
    pub txid: String,
    /// Encoded on-chain expiry height (mempool build context + pilot delta).
    pub expiry_height: u32,
}

/// Supplies Orchard anchor + Merkle path for a spend (local witness + `z_gettreestate` verification).
#[async_trait]
pub trait OrchardWitnessProvider: Send + Sync {
    async fn prepare_spend_anchor_and_path(
        &self,
        zebra: &ZebraClient,
        note: &SpendableNote,
        anchor_height: u32,
    ) -> NozyResult<(Anchor, MerklePath)>;
}

/// Default: deserialize incremental witness from the note, catch up to `anchor_height` via Zebra blocks, verify root.
pub struct ZebraJsonRpcOrchardWitnessProvider;

async fn fetch_orchard_cmx_nodes_for_height(
    zebra: &ZebraClient,
    height: u32,
) -> NozyResult<Vec<orchard::tree::MerkleHashOrchard>> {
    let hash = zebra.get_block_hash(height).await?;
    let block_data = zebra.get_block_by_hash(&hash, 2).await?;
    let v = serde_json::to_value(&block_data)
        .map_err(|e| NozyError::InvalidOperation(format!("block JSON: {}", e)))?;
    let txs = NoteScanner::parse_block_data(&v, height)?;
    let mut nodes = Vec::new();
    for tx in &txs {
        for action in &tx.orchard_actions {
            nodes.push(merkle_hash_from_cmx_bytes(&action.cmx)?);
        }
    }
    Ok(nodes)
}

async fn advance_orchard_witness_from_zebra_blocks(
    witness: &mut OrchardIncrementalWitness,
    zebra: &ZebraClient,
    from_height_exclusive: u32,
    to_height_inclusive: u32,
) -> NozyResult<()> {
    if from_height_exclusive >= to_height_inclusive {
        return Ok(());
    }
    let heights: Vec<u32> = (from_height_exclusive + 1..=to_height_inclusive).collect();
    let parallel = WITNESS_CATCHUP_PARALLEL_BLOCKS.max(1);
    for chunk in heights.chunks(parallel) {
        let fetch_futures: Vec<_> = chunk
            .iter()
            .map(|&h| fetch_orchard_cmx_nodes_for_height(zebra, h))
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

/// Advance persisted note witnesses through chain tip (used when block scan is caught up but witnesses lag).
pub async fn refresh_cached_witnesses_to_tip(
    zebra: &ZebraClient,
    notes: &mut [crate::notes::SerializableOrchardNote],
    chain_tip: u32,
) -> NozyResult<u32> {
    use crate::orchard_tree_codec::orchard_incremental_witness_to_bytes;

    let mut updated = 0u32;
    for note in notes.iter_mut().filter(|n| !n.spent) {
        let Some(ref witness_hex) = note.orchard_incremental_witness_hex else {
            continue;
        };
        if witness_hex.is_empty() {
            continue;
        }
        let stored_tip = note.orchard_witness_tip_height.unwrap_or(0);
        if stored_tip >= chain_tip {
            continue;
        }
        let bytes = hex::decode(witness_hex).map_err(|e| {
            NozyError::InvalidOperation(format!("orchard_incremental_witness_hex decode: {e}"))
        })?;
        let mut witness = orchard_incremental_witness_from_bytes(&bytes)?;
        advance_orchard_witness_from_zebra_blocks(&mut witness, zebra, stored_tip, chain_tip)
            .await?;
        note.orchard_incremental_witness_hex =
            Some(hex::encode(orchard_incremental_witness_to_bytes(&witness)?));
        note.orchard_witness_tip_height = Some(chain_tip);
        updated += 1;
    }
    Ok(updated)
}

#[async_trait]
impl OrchardWitnessProvider for ZebraJsonRpcOrchardWitnessProvider {
    async fn prepare_spend_anchor_and_path(
        &self,
        zebra: &ZebraClient,
        note: &SpendableNote,
        anchor_height: u32,
    ) -> NozyResult<(Anchor, MerklePath)> {
        let witness_hex = note.orchard_incremental_witness_hex.as_ref().ok_or_else(|| {
            NozyError::InvalidOperation(
                "Missing Orchard incremental witness on note: scan with JSON-RPC Zebra (rescan if needed)."
                    .to_string(),
            )
        })?;
        let bytes = hex::decode(witness_hex).map_err(|e| {
            NozyError::InvalidOperation(format!("orchard_incremental_witness_hex decode: {}", e))
        })?;
        let mut witness = orchard_incremental_witness_from_bytes(&bytes)?;

        let stored_tip = note.orchard_witness_tip_height.unwrap_or(0);
        if stored_tip < anchor_height {
            advance_orchard_witness_from_zebra_blocks(
                &mut witness,
                zebra,
                stored_tip,
                anchor_height,
            )
            .await?;
        }

        let ts = zebra.get_orchard_tree_state(anchor_height).await?;
        if !witness_root_matches_anchor(&witness, &ts.anchor) {
            return Err(NozyError::InvalidOperation(
                "Orchard witness does not match z_gettreestate (rescan or wait for sync)."
                    .to_string(),
            ));
        }

        merkle_path_from_witness(&witness)
    }
}

/// Pick one unspent note that covers `amount + fee`, preferring the smallest sufficient note.
///
/// `build_single_spend` only creates one Orchard spend action today. Change must be derived
/// from that note's value alone — not the sum of every spendable note in the wallet.
pub fn select_single_spend_note<'a>(
    spendable_notes: &'a [SpendableNote],
    amount_zatoshis: u64,
    fee_zatoshis: u64,
) -> NozyResult<&'a SpendableNote> {
    let needed = amount_zatoshis.saturating_add(fee_zatoshis);
    let mut best: Option<&SpendableNote> = None;
    let mut skipped_gift = false;
    let gift_selection = crate::gift_cards::spend_selection();
    for note in spendable_notes.iter().filter(|n| !n.orchard_note.spent) {
        let nullifier_hex = hex::encode(note.orchard_note.nullifier.to_bytes());
        if !gift_selection.allows(&nullifier_hex) {
            if note.orchard_note.value >= needed {
                skipped_gift = true;
            }
            continue;
        }
        if note.orchard_note.value >= needed {
            best = match best {
                None => Some(note),
                Some(current) if note.orchard_note.value < current.orchard_note.value => Some(note),
                _ => best,
            };
        }
    }
    best.ok_or_else(|| {
        if skipped_gift {
            NozyError::InvalidOperation(
                "That amount is locked in a gift card. Redeem or cancel the card before spending it."
                    .into(),
            )
        } else {
            NozyError::InvalidOperation(format!(
                "No single Orchard note covers {needed} zats (multi-note spends are not supported yet)"
            ))
        }
    })
}

/// Indices of `values` that sum to at least `needed`.
///
/// A single note is used when one note is large enough, and it is the smallest
/// such note. Otherwise the fewest largest notes are taken until the sum covers
/// `needed`.
pub fn select_covering_value_indices(values: &[u64], needed: u64) -> Result<Vec<usize>, ()> {
    if needed == 0 || values.is_empty() {
        return Err(());
    }
    let mut single: Option<(usize, u64)> = None;
    for (index, &value) in values.iter().enumerate() {
        if value >= needed {
            single = match single {
                None => Some((index, value)),
                Some((best_index, best))
                    if value < best || (value == best && index < best_index) =>
                {
                    Some((index, value))
                }
                other => other,
            };
        }
    }
    if let Some((index, _)) = single {
        return Ok(vec![index]);
    }
    let mut order: Vec<usize> = (0..values.len()).collect();
    order.sort_by(|&a, &b| values[b].cmp(&values[a]).then(a.cmp(&b)));
    let mut chosen = Vec::new();
    let mut sum = 0u64;
    for index in order {
        if values[index] == 0 {
            continue;
        }
        chosen.push(index);
        sum = sum.saturating_add(values[index]);
        if sum >= needed {
            return Ok(chosen);
        }
    }
    Err(())
}

/// Spend one note when one note covers `amount + fee`. Otherwise spend the fewest
/// largest unspent notes that cover it. Gift-card notes stay locked.
pub fn select_covering_spend_notes<'a>(
    spendable_notes: &'a [SpendableNote],
    amount_zatoshis: u64,
    fee_zatoshis: u64,
) -> NozyResult<Vec<&'a SpendableNote>> {
    let needed = amount_zatoshis.saturating_add(fee_zatoshis);
    let gift_selection = crate::gift_cards::spend_selection();
    let mut eligible: Vec<&SpendableNote> = Vec::new();
    let mut skipped_gift = false;
    for note in spendable_notes.iter().filter(|n| !n.orchard_note.spent) {
        let nullifier_hex = hex::encode(note.orchard_note.nullifier.to_bytes());
        if !gift_selection.allows(&nullifier_hex) {
            skipped_gift = true;
            continue;
        }
        eligible.push(note);
    }
    let values: Vec<u64> = eligible.iter().map(|n| n.orchard_note.value).collect();
    match select_covering_value_indices(&values, needed) {
        Ok(indexes) => Ok(indexes.into_iter().map(|index| eligible[index]).collect()),
        Err(()) => {
            let eligible_sum: u64 = values.iter().copied().sum();
            if skipped_gift {
                let all_sum: u64 = spendable_notes
                    .iter()
                    .filter(|n| !n.orchard_note.spent)
                    .map(|n| n.orchard_note.value)
                    .sum();
                if all_sum >= needed && eligible_sum < needed {
                    return Err(NozyError::InvalidOperation(
                        "That amount is locked in a gift card. Redeem or cancel the card before spending it."
                            .into(),
                    ));
                }
            }
            let needed_zec = needed as f64 / 100_000_000.0;
            let total_zec = eligible_sum as f64 / 100_000_000.0;
            Err(NozyError::InvalidOperation(format!(
                "Not enough spendable notes for this send: need {needed_zec:.8} ZEC including fee, have {total_zec:.8} ZEC across {} notes.",
                eligible.len()
            )))
        }
    }
}

/// Pick notes for `amount`, raising the fee when a third note adds a ZIP-317 action.
///
/// One or two notes stay on the grace-floor fee. Each note after the second is
/// another logical action, so the fee is recomputed and selection runs again.
pub fn resolve_covering_send<'a>(
    notes: &'a [SpendableNote],
    amount_zatoshis: u64,
    offered_fee: u64,
    memo: Option<&[u8]>,
    block: crate::fee_policy::FeeBlock,
) -> NozyResult<(Vec<&'a SpendableNote>, u64)> {
    let floor = crate::fee_policy::estimate_orchard_send_fee_zatoshis(memo, true, block);
    let mut fee = offered_fee.max(floor);
    let limit = notes.len().saturating_add(2).max(2);
    for _ in 0..limit {
        let selected = select_covering_spend_notes(notes, amount_zatoshis, fee)?;
        let sum: u64 = selected.iter().map(|n| n.orchard_note.value).sum();
        let needed = amount_zatoshis.saturating_add(fee);
        if sum < needed {
            return Err(NozyError::InvalidOperation(
                "Selected notes do not cover the amount and fee.".into(),
            ));
        }
        let change = sum - needed;
        let shape = crate::fee_policy::OrchardSendFeeShape::for_spends(
            selected.len() as u32,
            change > 0,
            memo,
        );
        let required = crate::fee_policy::fee_zatoshis(&shape, true, block);
        if fee >= required {
            return Ok((selected, fee));
        }
        fee = required;
    }
    Err(NozyError::InvalidOperation(
        "Could not find notes that cover this amount and the ZIP-317 fee.".into(),
    ))
}

pub fn spend_nullifier_hex(note: &SpendableNote) -> String {
    let fvk = FullViewingKey::from(&note.spending_key);
    hex::encode(note.orchard_note.note.nullifier(&fvk).to_bytes())
}

#[derive(Debug)]
pub struct OrchardTransactionBuilder {
    proving_manager: OrchardProvingManager,
}

impl OrchardTransactionBuilder {
    pub fn new(_download_params: bool) -> Self {
        let params_dir = std::path::PathBuf::from("orchard_params");
        let proving_manager = OrchardProvingManager::new(params_dir);

        Self { proving_manager }
    }

    pub async fn new_async(download_params: bool) -> NozyResult<Self> {
        let params_dir = std::path::PathBuf::from("orchard_params");
        let mut proving_manager = OrchardProvingManager::new(params_dir);

        proving_manager.initialize().await?;

        if download_params {
            proving_manager.download_parameters().await?;
        }

        Ok(Self { proving_manager })
    }

    /// Build, prove, and sign a single-note Orchard v5 transaction (ZIP-225 serialization, ZIP-244 txid).
    pub async fn build_single_spend(
        &self,
        zebra_client: &ZebraClient,
        witness_provider: &dyn OrchardWitnessProvider,
        spendable_notes: &[SpendableNote],
        recipient_address: &str,
        amount_zatoshis: u64,
        fee_zatoshis: u64,
        memo: Option<&[u8]>,
        expiry_delta_blocks: u32,
        prepared: Option<(u32, Anchor, MerklePath)>,
    ) -> NozyResult<OrchardBuiltSpend> {
        self.build_spend_inner(
            zebra_client,
            witness_provider,
            spendable_notes,
            recipient_address,
            amount_zatoshis,
            fee_zatoshis,
            memo,
            expiry_delta_blocks,
            false,
            prepared,
        )
        .await
    }

    /// Same as [`Self::build_single_spend`], spending as many notes as the amount needs.
    pub async fn build_covering_spend(
        &self,
        zebra_client: &ZebraClient,
        witness_provider: &dyn OrchardWitnessProvider,
        spendable_notes: &[SpendableNote],
        recipient_address: &str,
        amount_zatoshis: u64,
        fee_zatoshis: u64,
        memo: Option<&[u8]>,
        expiry_delta_blocks: u32,
    ) -> NozyResult<OrchardBuiltSpend> {
        self.build_spend_inner(
            zebra_client,
            witness_provider,
            spendable_notes,
            recipient_address,
            amount_zatoshis,
            fee_zatoshis,
            memo,
            expiry_delta_blocks,
            true,
            None,
        )
        .await
    }

    async fn build_spend_inner(
        &self,
        zebra_client: &ZebraClient,
        witness_provider: &dyn OrchardWitnessProvider,
        spendable_notes: &[SpendableNote],
        recipient_address: &str,
        amount_zatoshis: u64,
        fee_zatoshis: u64,
        memo: Option<&[u8]>,
        expiry_delta_blocks: u32,
        combine_notes: bool,
        prepared: Option<(u32, Anchor, MerklePath)>,
    ) -> NozyResult<OrchardBuiltSpend> {
        println!("Building Orchard transaction...");

        let (network_type, _, recipient_decoded) =
            zcash_address::unified::Address::decode(recipient_address).map_err(|e| {
                NozyError::InvalidOperation(format!("Invalid recipient address: {}", e))
            })?;
        let network_type = crate::address_network::from_address_network(network_type);

        let selected: Vec<&SpendableNote> = if combine_notes {
            select_covering_spend_notes(spendable_notes, amount_zatoshis, fee_zatoshis)?
        } else {
            vec![select_single_spend_note(
                spendable_notes,
                amount_zatoshis,
                fee_zatoshis,
            )?]
        };
        let total_input_value: u64 = selected.iter().map(|n| n.orchard_note.value).sum();
        let needed = amount_zatoshis.saturating_add(fee_zatoshis);
        if total_input_value < needed {
            return Err(NozyError::InvalidOperation(
                "Selected notes do not cover the amount and fee.".into(),
            ));
        }
        let change_amount = total_input_value - needed;

        let bundle_type = BundleType::Transactional {
            bundle_required: true,
        };
        let bundle_version = BundleVersion::orchard_v2();

        let status = self.proving_manager.get_status();
        if !status.can_prove {
            return Err(NozyError::InvalidOperation(
                "Cannot create proofs: proving parameters not available. Run 'nozy proving --download' first.".to_string()
            ));
        }

        println!("🔧 Proving Status: {}", status.status_message());

        let recipient_orchard_address = {
            let mut orchard_receiver = None;
            for item in recipient_decoded.items() {
                if let zcash_address::unified::Receiver::Orchard(data) = item {
                    orchard_receiver = Some(data);
                    break;
                }
            }

            match orchard_receiver {
                Some(data) => OrchardAddress::from_raw_address_bytes(&data)
                    .into_option()
                    .ok_or_else(|| {
                        NozyError::AddressParsing(
                            "Invalid Orchard receiver in unified address".to_string(),
                        )
                    })?,
                None => {
                    let has_sapling = recipient_decoded
                        .items()
                        .iter()
                        .any(|i| matches!(i, zcash_address::unified::Receiver::Sapling(_)));
                    return Err(NozyError::AddressParsing(if has_sapling {
                        "Unified address has no Orchard receiver (Sapling-only UAs are not supported). Use a unified address that includes Orchard."
                            .to_string()
                    } else {
                        "No Orchard receiver found in unified address".to_string()
                    }));
                }
            }
        };
        let recipient_note_value = NoteValue::from_raw(amount_zatoshis);
        let recipient_memo = memo
            .map(|m| {
                let mut memo_bytes = [0u8; 512];
                let len = m.len().min(512);
                memo_bytes[..len].copy_from_slice(&m[..len]);
                memo_bytes
            })
            .unwrap_or([0u8; 512]);

        let mut rng = OsRng;

        for attempt in 1..=PILOT_EXPIRY_MAX_REBUILD_ATTEMPTS {
            if attempt > 1 {
                println!(
                    "⚠️  Orchard proof outran pilot expiry; rebuilding ({attempt}/{})",
                    PILOT_EXPIRY_MAX_REBUILD_ATTEMPTS
                );
            }

            let tip_height = if let Some((tip, _, _)) = &prepared {
                *tip
            } else {
                zebra_client.get_best_block_height().await?
            };

            println!(
                "Spending {} note(s), {} zatoshis in",
                selected.len(),
                total_input_value
            );

            let block = crate::fee_policy::FeeBlock::next_block(
                network_type == NetworkType::Main,
                tip_height,
            );
            let shape = crate::fee_policy::OrchardSendFeeShape::for_spends(
                selected.len() as u32,
                change_amount > 0,
                memo,
            );
            let required_fee = crate::fee_policy::fee_zatoshis(&shape, true, block);
            if fee_zatoshis < required_fee {
                return Err(NozyError::InvalidOperation(format!(
                    "Fee {fee_zatoshis} zats is below ZIP-317 minimum {required_fee} zats for a {}-note send",
                    selected.len()
                )));
            }

            let mut spend_paths: Vec<(&SpendableNote, MerklePath)> =
                Vec::with_capacity(selected.len());
            let mut bundle_anchor: Option<Anchor> = None;
            for note in &selected {
                let (anchor, merkle_path) = if !combine_notes {
                    if let Some((_, anchor, path)) = &prepared {
                        (anchor.clone(), path.clone())
                    } else {
                        witness_provider
                            .prepare_spend_anchor_and_path(zebra_client, note, tip_height)
                            .await?
                    }
                } else {
                    witness_provider
                        .prepare_spend_anchor_and_path(zebra_client, note, tip_height)
                        .await?
                };
                if let Some(expected) = &bundle_anchor {
                    if anchor != *expected {
                        return Err(NozyError::InvalidOperation(
                            "Note witnesses disagree on the Orchard anchor. Rescan and retry the send."
                                .into(),
                        ));
                    }
                } else {
                    bundle_anchor = Some(anchor);
                }
                spend_paths.push((*note, merkle_path));
            }
            let anchor = bundle_anchor.ok_or_else(|| {
                NozyError::InvalidOperation("No notes selected for this send.".into())
            })?;

            let mut builder = OrchardBuilder::new(
                bundle_type,
                bundle_version,
                bundle_version.default_flags(),
                anchor,
            )
            .map_err(|e| {
                NozyError::InvalidOperation(format!("Failed to initialize Orchard builder: {e:?}"))
            })?;

            for (note, merkle_path) in &spend_paths {
                let fvk = FullViewingKey::from(&note.spending_key);
                builder
                    .add_spend(fvk, note.orchard_note.note.clone(), merkle_path.clone())
                    .map_err(|e| {
                        NozyError::InvalidOperation(format!("Failed to add spend action: {}", e))
                    })?;
            }

            builder
                .add_output(
                    None,
                    recipient_orchard_address.clone(),
                    recipient_note_value,
                    recipient_memo,
                )
                .map_err(|e| {
                    NozyError::InvalidOperation(format!("Failed to add recipient output: {}", e))
                })?;

            if change_amount > 0 {
                let change_orchard_address = selected[0].orchard_note.address;
                let change_note_value = NoteValue::from_raw(change_amount);
                let change_memo = [0u8; 512];

                builder
                    .add_output(None, change_orchard_address, change_note_value, change_memo)
                    .map_err(|e| {
                        NozyError::InvalidOperation(format!("Failed to add change output: {}", e))
                    })?;
            }

            let bundle_result = builder.build::<i64>(&mut rng);

            let (unauthorized, _metadata) = match bundle_result {
                Ok(Some((bundle, metadata))) => (bundle, metadata),
                Ok(None) => {
                    return Err(NozyError::InvalidOperation(
                        "Failed to build Orchard bundle - no bundle returned".to_string(),
                    ))
                }
                Err(e) => {
                    return Err(NozyError::InvalidOperation(format!(
                        "Failed to build Orchard bundle: {}",
                        e
                    )))
                }
            };

            println!("✅ Orchard bundle built successfully!");

            // Refresh tip immediately before encoding expiry — witness fetch + bundle build can
            // span multiple blocks on slow hosts (VPS/WSL proving stacks).
            let expiry_tip = if let Some((tip, _, _)) = &prepared {
                *tip
            } else {
                zebra_client.get_best_block_height().await?
            };
            let tx_build_height = expiry_tip.saturating_add(1);
            let expiry_height_u32 = pilot_expiry_height(expiry_tip, expiry_delta_blocks);
            let expiry_height = BlockHeight::from_u32(expiry_height_u32);

            crate::nu8::prepare_nu8_for(network_type).await;
            let branch_height = BlockHeight::from_u32(tx_build_height);
            let branch_id = match network_type {
                NetworkType::Main => BranchId::for_height(&IronwoodAwareMainNetwork, branch_height),
                NetworkType::Test | NetworkType::Regtest => {
                    BranchId::for_height(&Nu8AwareTestNetwork, branch_height)
                }
            };

            let unauthorized_zat = unauthorized.clone().try_map_value_balance(|vb| {
                ZatBalance::from_i64(vb).map_err(|e| {
                    NozyError::InvalidOperation(format!(
                        "Orchard unauthorized value balance out of range: {:?}",
                        e
                    ))
                })
            })?;
            let unauthed_tx_data = TransactionData::<Unauthorized>::from_parts(
                TxVersion::V5,
                branch_id,
                0,
                expiry_height,
                None,
                None,
                None,
                Some(unauthorized_zat),
            );
            let txid_parts = unauthed_tx_data.digest(TxIdDigester);
            let zip244_shielded_sighash =
                signature_hash(&unauthed_tx_data, &SignableInput::Shielded, &txid_parts);
            let zip244_sighash_arr = *zip244_shielded_sighash.as_ref();

            let sighash: [u8; 32] = zip244_sighash_arr;
            let pk = orchard_proving_key();
            let proven = unauthorized
                .create_proof(pk.as_ref(), &mut rng)
                .map_err(|e| {
                    NozyError::InvalidOperation(format!("Orchard proof generation failed: {:?}", e))
                })?;

            let signing_keys: Vec<SpendAuthorizingKey> = spend_paths
                .iter()
                .map(|(note, _)| SpendAuthorizingKey::from(&note.spending_key))
                .collect();
            let authorized_bundle = proven
                .apply_signatures(&mut rng, sighash, &signing_keys)
                .map_err(|e| {
                    NozyError::InvalidOperation(format!(
                        "Orchard spend authorization failed: {}",
                        e
                    ))
                })?;

            let bundle_zat = authorized_bundle.try_map_value_balance(|vb| {
                ZatBalance::from_i64(vb).map_err(|e| {
                    NozyError::InvalidOperation(format!(
                        "Orchard value balance out of range: {:?}",
                        e
                    ))
                })
            })?;

            let bundle_actions_count = bundle_zat.actions().len();

            let tx_data = TransactionData::<Authorized>::from_parts(
                TxVersion::V5,
                branch_id,
                0,
                expiry_height,
                None,
                None,
                None,
                Some(bundle_zat),
            );

            let tx = tx_data
                .freeze()
                .map_err(|e| NozyError::InvalidOperation(format!("transaction freeze: {}", e)))?;

            let txid = tx.txid().to_string();

            let mut raw_transaction = Vec::new();
            tx.write(&mut raw_transaction).map_err(|e| {
                NozyError::InvalidOperation(format!("transaction serialization: {}", e))
            })?;

            println!("🔐 Bundle authorized (Orchard proof + binding + spend signatures)");
            println!("✅ Transaction signed and serialized (ZIP-225 v5)");
            println!("   Bundle contains {} actions", bundle_actions_count);
            println!("   TXID: {}", txid);
            println!("   Transaction size: {} bytes", raw_transaction.len());
            println!("   Expiry height: {}", expiry_height_u32);

            let tip_now = if let Some((tip, _, _)) = &prepared {
                *tip
            } else {
                zebra_client.get_best_block_height().await?
            };
            if !crate::fee_policy::pilot_transaction_expired(tip_now, expiry_height_u32) {
                return Ok(OrchardBuiltSpend {
                    raw_transaction,
                    txid,
                    expiry_height: expiry_height_u32,
                });
            }

            if attempt >= PILOT_EXPIRY_MAX_REBUILD_ATTEMPTS {
                return Err(NozyError::InvalidOperation(format!(
                    "Orchard proof outran pilot expiry after {} rebuild attempts (tip {tip_now}, expiry {expiry_height_u32}). Retry send.",
                    PILOT_EXPIRY_MAX_REBUILD_ATTEMPTS
                )));
            }
        }

        Err(NozyError::InvalidOperation(
            "Failed to build Orchard transaction within pilot expiry window".to_string(),
        ))
    }

    pub fn get_proving_status(&self) -> ProvingStatus {
        self.proving_manager.get_status()
    }

    pub fn can_prove(&self) -> bool {
        self.proving_manager.can_prove()
    }

    pub async fn initialize_proving(&mut self) -> NozyResult<()> {
        self.proving_manager.initialize().await?;
        Ok(())
    }

    pub async fn download_parameters(&mut self) -> NozyResult<()> {
        self.proving_manager.download_parameters().await?;
        Ok(())
    }

    pub fn get_proving_key_info(&self) -> Option<String> {
        self.proving_manager.can_prove().then_some(
            "Orchard Halo2 ProvingKey: built in-process on first spend (cached globally)"
                .to_string(),
        )
    }
}

#[cfg(test)]
mod covering_tests {
    use super::select_covering_value_indices;

    #[test]
    fn one_note_is_used_when_one_note_covers() {
        let indexes = select_covering_value_indices(&[3, 10, 6], 5).unwrap();
        assert_eq!(indexes, vec![2]);
    }

    #[test]
    fn equal_covering_notes_pick_the_earlier_one() {
        let indexes = select_covering_value_indices(&[5, 6, 5], 5).unwrap();
        assert_eq!(indexes, vec![0]);
    }

    #[test]
    fn split_notes_are_combined_largest_first() {
        let indexes = select_covering_value_indices(&[4, 3, 5], 7).unwrap();
        assert_eq!(indexes, vec![2, 0]);
    }

    #[test]
    fn short_total_is_rejected() {
        assert!(select_covering_value_indices(&[2, 2], 5).is_err());
    }
}
