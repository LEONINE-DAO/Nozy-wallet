use crate::block_parser::ParsedTransaction;
use crate::cache::SimpleCache;
use crate::config::Protocol;
use crate::error::{NozyError, NozyResult};
use crate::hd_wallet::HDWallet;
use crate::ironwood_tree_codec::{
    ironwood_commitment_tree_from_final_state, IronwoodCommitmentTree,
};
use crate::ironwood_witness::IronwoodWitnessTracker;
use crate::key_management::{zeroize_bytes, SecureSeed};
use crate::note_index::NoteIndex;
use crate::orchard_tree_codec::orchard_commitment_tree_from_final_state;
use crate::orchard_tree_codec::OrchardCommitmentTree;
use crate::orchard_witness::{merkle_hash_from_cmx_bytes, OrchardWitnessTracker};
use crate::scan_log;
use crate::scan_verbose;
use crate::shielded_pool::ShieldedPool;
use crate::zebra_integration::ZebraClient;
use indicatif::{ProgressBar, ProgressStyle};
use serde::{Deserialize, Serialize};
use std::sync::Arc;

use orchard::{
    keys::{FullViewingKey, IncomingViewingKey, SpendingKey},
    note::{Note, Nullifier},
    Address as OrchardAddress,
};
use zip32::AccountId;

use zcash_note_encryption::try_compact_note_decryption;

/// Personal (0) and business (1) keys used in one block pass.
struct ScanAccountKeys {
    account: u32,
    fvk: FullViewingKey,
    ivk_external: IncomingViewingKey,
    ivk_internal: IncomingViewingKey,
    sk: SpendingKey,
}

fn derive_wallet_scan_accounts(wallet: &HDWallet) -> NozyResult<Vec<ScanAccountKeys>> {
    let mnemonic = wallet.get_mnemonic_object();
    let mut seed_bytes = mnemonic.to_seed("").to_vec();
    let secure_seed = SecureSeed::new(seed_bytes.clone());
    let mut accounts = Vec::with_capacity(2);
    for account in [0u32, 1u32] {
        let account_id = AccountId::try_from(account)
            .map_err(|e| NozyError::KeyDerivation(format!("Invalid account ID: {:?}", e)))?;
        let sk =
            SpendingKey::from_zip32_seed(secure_seed.as_bytes(), 133, account_id).map_err(|e| {
                NozyError::KeyDerivation(format!("Failed to derive Orchard spending key: {:?}", e))
            })?;
        let fvk = FullViewingKey::from(&sk);
        accounts.push(ScanAccountKeys {
            account,
            ivk_external: fvk.to_ivk(orchard::keys::Scope::External),
            ivk_internal: fvk.to_ivk(orchard::keys::Scope::Internal),
            fvk,
            sk,
        });
    }
    zeroize_bytes(&mut seed_bytes);
    Ok(accounts)
}

#[derive(Debug, Clone)]
pub struct OrchardNote {
    pub note: Note,
    pub value: u64,
    pub address: OrchardAddress,
    pub nullifier: Nullifier,
    pub block_height: u32,
    pub txid: String,
    pub spent: bool,
    pub memo: Vec<u8>,
    /// ZIP-32 Orchard account. Personal is 0, business is 1.
    pub account: u32,
}

#[derive(Debug, Clone)]
pub struct SpendableNote {
    pub orchard_note: OrchardNote,
    pub spending_key: SpendingKey,
    pub derivation_path: String,
    pub pool: ShieldedPool,
    pub orchard_incremental_witness_hex: Option<String>,
    pub orchard_witness_tip_height: Option<u32>,
    pub ironwood_incremental_witness_hex: Option<String>,
    pub ironwood_witness_tip_height: Option<u32>,
}

impl SpendableNote {
    pub fn witness_hex_for_pool(&self) -> Option<&String> {
        match self.pool {
            ShieldedPool::Orchard => self.orchard_incremental_witness_hex.as_ref(),
            ShieldedPool::Ironwood => self.ironwood_incremental_witness_hex.as_ref(),
        }
    }

    pub fn witness_tip_height_for_pool(&self) -> Option<u32> {
        match self.pool {
            ShieldedPool::Orchard => self.orchard_witness_tip_height,
            ShieldedPool::Ironwood => self.ironwood_witness_tip_height,
        }
    }
}

trait ShieldedWitnessTrackerOps {
    fn append_cmx(&mut self, cmx: orchard::tree::MerkleHashOrchard) -> NozyResult<()>;
    fn register_discovered_note(&mut self, nullifier_bytes: [u8; 32]) -> NozyResult<()>;
    fn serialized_witness_for_nullifier(
        &self,
        nullifier_bytes: &[u8; 32],
    ) -> NozyResult<Option<Vec<u8>>>;
}

impl ShieldedWitnessTrackerOps for OrchardWitnessTracker {
    fn append_cmx(&mut self, cmx: orchard::tree::MerkleHashOrchard) -> NozyResult<()> {
        OrchardWitnessTracker::append_cmx(self, cmx)
    }

    fn register_discovered_note(&mut self, nullifier_bytes: [u8; 32]) -> NozyResult<()> {
        OrchardWitnessTracker::register_discovered_note(self, nullifier_bytes)
    }

    fn serialized_witness_for_nullifier(
        &self,
        nullifier_bytes: &[u8; 32],
    ) -> NozyResult<Option<Vec<u8>>> {
        OrchardWitnessTracker::serialized_witness_for_nullifier(self, nullifier_bytes)
    }
}

impl ShieldedWitnessTrackerOps for IronwoodWitnessTracker {
    fn append_cmx(&mut self, cmx: orchard::tree::MerkleHashOrchard) -> NozyResult<()> {
        IronwoodWitnessTracker::append_cmx(self, cmx)
    }

    fn register_discovered_note(&mut self, nullifier_bytes: [u8; 32]) -> NozyResult<()> {
        IronwoodWitnessTracker::register_discovered_note(self, nullifier_bytes)
    }

    fn serialized_witness_for_nullifier(
        &self,
        nullifier_bytes: &[u8; 32],
    ) -> NozyResult<Option<Vec<u8>>> {
        IronwoodWitnessTracker::serialized_witness_for_nullifier(self, nullifier_bytes)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SerializableOrchardNote {
    pub note_bytes: Vec<u8>,
    pub value: u64,
    pub address_bytes: Vec<u8>,
    pub nullifier_bytes: Vec<u8>,
    pub block_height: u32,
    pub txid: String,
    pub spent: bool,
    pub memo: Vec<u8>,
    /// Hex-encoded `zcash_primitives::merkle_tree::write_incremental_witness` blob (Orchard).
    #[serde(default)]
    pub orchard_incremental_witness_hex: Option<String>,
    /// Block height through which the witness was advanced (matches chain order used during scan).
    #[serde(default)]
    pub orchard_witness_tip_height: Option<u32>,
    /// Hex-encoded `IncrementalWitness` for the Ironwood pool (NU6.3+).
    #[serde(default)]
    pub ironwood_incremental_witness_hex: Option<String>,
    /// Block height through which the Ironwood witness was advanced.
    #[serde(default)]
    pub ironwood_witness_tip_height: Option<u32>,
    /// Note rho (needed to derive the canonical Orchard nullifier; not present in compact actions).
    #[serde(default)]
    pub rho_bytes: Option<Vec<u8>>,
    /// Note rseed (needed to derive the canonical Orchard nullifier).
    #[serde(default)]
    pub rseed_bytes: Option<Vec<u8>>,
    /// When this note was spent, the broadcast txid of the spend (used to detect change outputs).
    #[serde(default)]
    pub spent_in_txid: Option<String>,
    /// Shielded value pool (Orchard legacy vs Ironwood NU6.3+). Defaults to Orchard for v2 notes.
    #[serde(default)]
    pub pool: ShieldedPool,
    /// ZIP-32 Orchard account that decrypted this note. Missing on older caches means account 0.
    #[serde(default)]
    pub account: u32,
}

impl SerializableOrchardNote {
    pub fn witness_hex_for_pool(&self) -> Option<&String> {
        match self.pool {
            ShieldedPool::Orchard => self.orchard_incremental_witness_hex.as_ref(),
            ShieldedPool::Ironwood => self.ironwood_incremental_witness_hex.as_ref(),
        }
    }

    pub fn witness_tip_height_for_pool(&self) -> Option<u32> {
        match self.pool {
            ShieldedPool::Orchard => self.orchard_witness_tip_height,
            ShieldedPool::Ironwood => self.ironwood_witness_tip_height,
        }
    }

    pub fn set_witness_for_pool(&mut self, witness_hex: Option<String>, tip_height: Option<u32>) {
        match self.pool {
            ShieldedPool::Orchard => {
                self.orchard_incremental_witness_hex = witness_hex;
                self.orchard_witness_tip_height = tip_height;
            }
            ShieldedPool::Ironwood => {
                self.ironwood_incremental_witness_hex = witness_hex;
                self.ironwood_witness_tip_height = tip_height;
            }
        }
    }

    /// Reconstruct the Orchard note when rho/rseed were persisted at discovery time.
    pub fn to_orchard_note(&self) -> Option<Note> {
        use orchard::note::{NoteVersion, RandomSeed, Rho};
        let rho_bytes: [u8; 32] = self.rho_bytes.as_ref()?.as_slice().try_into().ok()?;
        let rho = Rho::from_bytes(&rho_bytes).into_option()?;
        let rseed_bytes: [u8; 32] = self.rseed_bytes.as_ref()?.as_slice().try_into().ok()?;
        let rseed = RandomSeed::from_bytes(rseed_bytes, &rho).into_option()?;
        let addr_bytes: [u8; 43] = self.address_bytes.as_slice().try_into().ok()?;
        let recipient = OrchardAddress::from_raw_address_bytes(&addr_bytes).into_option()?;
        let value = orchard::value::NoteValue::from_raw(self.value);
        let note_version = match self.pool {
            ShieldedPool::Orchard => NoteVersion::V2,
            ShieldedPool::Ironwood => NoteVersion::V3,
        };
        Note::from_parts(recipient, value, rho, rseed, note_version).into_option()
    }

    /// Canonical nullifier for this note (matches spend builder / on-chain spends).
    pub fn canonical_nullifier_bytes(&self, fvk: &FullViewingKey) -> Option<[u8; 32]> {
        let note = self.to_orchard_note()?;
        Some(note.nullifier(fvk).to_bytes())
    }

    /// Reconstruct a wallet [`OrchardNote`] from persisted fields (history, display).
    pub fn to_wallet_orchard_note(&self) -> Option<OrchardNote> {
        use orchard::note::Nullifier;

        let note = self.to_orchard_note()?;
        let addr_bytes: [u8; 43] = self.address_bytes.as_slice().try_into().ok()?;
        let address = OrchardAddress::from_raw_address_bytes(&addr_bytes).into_option()?;
        let nullifier_bytes: [u8; 32] = self.nullifier_bytes.as_slice().try_into().ok()?;
        let nullifier = Nullifier::from_bytes(&nullifier_bytes).into_option()?;
        Some(OrchardNote {
            note,
            value: self.value,
            address,
            nullifier,
            block_height: self.block_height,
            txid: self.txid.clone(),
            spent: self.spent,
            memo: self.memo.clone(),
            account: self.account,
        })
    }
}

/// Build spendable notes from cached `notes.json` (no block scan).
///
/// Notes must have persisted Orchard witnesses; witness catch-up to chain tip happens at spend
/// build time via [`crate::orchard_tx::ZebraJsonRpcOrchardWitnessProvider`].
#[cfg(feature = "native")]
pub fn load_spendable_notes_from_wallet(wallet: &HDWallet) -> NozyResult<Vec<SpendableNote>> {
    use crate::key_management::{zeroize_bytes, SecureSeed};
    use zip32::AccountId;

    let active_account = crate::config::load_config().active_orchard_account();
    let cached = load_wallet_notes()?;
    let unspent: Vec<&SerializableOrchardNote> = cached
        .iter()
        .filter(|n| {
            n.account == active_account
                && !n.spent
                && n.witness_hex_for_pool().is_some_and(|w| !w.is_empty())
        })
        .collect();
    if unspent.is_empty() {
        return Ok(Vec::new());
    }

    let account_id = AccountId::try_from(active_account)
        .map_err(|e| NozyError::KeyDerivation(format!("Invalid account ID: {:?}", e)))?;
    let mnemonic = wallet.get_mnemonic_object();
    let mut seed_bytes = mnemonic.to_seed("").to_vec();
    let secure_seed = SecureSeed::new(seed_bytes.clone());
    let orchard_sk = SpendingKey::from_zip32_seed(secure_seed.as_bytes(), 133, account_id)
        .map_err(|e| {
            NozyError::KeyDerivation(format!("Failed to derive Orchard spending key: {:?}", e))
        })?;
    zeroize_bytes(&mut seed_bytes);

    let mut spendable = Vec::with_capacity(unspent.len());
    for sn in unspent {
        let orchard_note = sn.to_wallet_orchard_note().ok_or_else(|| {
            NozyError::InvalidOperation(format!(
                "Cached note in tx {} is missing rho/rseed; run sync before sending",
                sn.txid
            ))
        })?;
        let mut spendable_note = SpendableNote {
            orchard_note,
            spending_key: orchard_sk.clone(),
            derivation_path: format!("m/32'/133'/{active_account}'"),
            pool: sn.pool,
            orchard_incremental_witness_hex: None,
            orchard_witness_tip_height: None,
            ironwood_incremental_witness_hex: None,
            ironwood_witness_tip_height: None,
        };
        match sn.pool {
            ShieldedPool::Orchard => {
                spendable_note.orchard_incremental_witness_hex =
                    sn.orchard_incremental_witness_hex.clone();
                spendable_note.orchard_witness_tip_height = sn.orchard_witness_tip_height;
            }
            ShieldedPool::Ironwood => {
                spendable_note.ironwood_incremental_witness_hex =
                    sn.ironwood_incremental_witness_hex.clone();
                spendable_note.ironwood_witness_tip_height = sn.ironwood_witness_tip_height;
            }
        }
        spendable.push(spendable_note);
    }

    Ok(spendable)
}

impl From<&OrchardNote> for SerializableOrchardNote {
    fn from(note: &OrchardNote) -> Self {
        Self {
            note_bytes: {
                #[allow(unused_mut)]
                let mut bytes: Vec<u8> = Vec::new();
                #[allow(unused_unsafe)]
                {
                    bytes.extend_from_slice(&note.value.to_le_bytes());
                    bytes.extend_from_slice(&note.nullifier.to_bytes());
                    bytes
                }
            },
            value: note.value,
            address_bytes: note.address.to_raw_address_bytes().to_vec(),
            nullifier_bytes: note.nullifier.to_bytes().to_vec(),
            block_height: note.block_height,
            txid: note.txid.clone(),
            spent: note.spent,
            memo: note.memo.clone(),
            orchard_incremental_witness_hex: None,
            orchard_witness_tip_height: None,
            ironwood_incremental_witness_hex: None,
            ironwood_witness_tip_height: None,
            rho_bytes: Some(note.note.rho().to_bytes().to_vec()),
            rseed_bytes: Some(note.note.rseed().as_bytes().to_vec()),
            spent_in_txid: None,
            pool: ShieldedPool::Orchard,
            account: note.account,
        }
    }
}

/// Mark notes spent in `notes.json` immediately after broadcast.
///
/// Matches by canonical nullifier and, for legacy rows with a wrong stored nullifier,
/// by `(txid, block_height, value)` **plus `rho`** when equal-value twins share a tx.
#[cfg(feature = "native")]
pub fn mark_wallet_notes_spent_from_spendables(
    spent: &[SpendableNote],
    broadcast_txid: Option<&str>,
) -> NozyResult<usize> {
    use crate::paths::get_wallet_data_dir;

    if spent.is_empty() {
        return Ok(0);
    }

    let notes_path = get_wallet_data_dir().join("notes.json");
    if !notes_path.exists() {
        return Ok(0);
    }

    let mut index = NoteIndex::load_from_file(&notes_path)?;
    let mut marked = 0usize;

    for sn in spent {
        let fvk = FullViewingKey::from(&sn.spending_key);
        let nf = sn.orchard_note.note.nullifier(&fvk).to_bytes();

        if index.mark_note_spent_on_chain(&nf, &fvk, broadcast_txid) {
            if let Some(txid) = broadcast_txid {
                index.tag_spent_in_txid(&nf, txid);
            }
            marked += 1;
            continue;
        }

        if index.mark_note_spent_by_spend_metadata(
            &sn.orchard_note.txid,
            sn.orchard_note.block_height,
            sn.orchard_note.value,
            &fvk,
            Some(sn.orchard_note.note.rho().to_bytes().as_slice()),
            Some(sn.orchard_note.note.rseed().as_bytes()),
        ) {
            if let Some(txid) = broadcast_txid {
                index.tag_spent_in_txid_by_identity(
                    &sn.orchard_note.txid,
                    sn.orchard_note.block_height,
                    sn.orchard_note.value,
                    txid,
                    Some(sn.orchard_note.note.rho().to_bytes().as_slice()),
                );
            }
            marked += 1;
        }
    }

    if marked > 0 {
        index.save_to_file(&notes_path)?;
    }

    Ok(marked)
}

/// Load cached wallet notes from `notes.json`, supporting legacy array and v2 index formats.
#[cfg(feature = "native")]
pub fn load_wallet_notes() -> NozyResult<Vec<SerializableOrchardNote>> {
    use crate::note_index::NoteIndex;
    use crate::paths::get_wallet_data_dir;

    let notes_path = get_wallet_data_dir().join("notes.json");
    Ok(NoteIndex::load_from_file(&notes_path)?
        .get_all_notes()
        .to_vec())
}

/// Highest block recorded on the note cache, if the v2 index has one.
#[cfg(feature = "native")]
pub fn load_wallet_scan_cursor() -> NozyResult<Option<u32>> {
    use crate::note_index::NoteIndex;
    use crate::paths::get_wallet_data_dir;

    let notes_path = get_wallet_data_dir().join("notes.json");
    if !notes_path.exists() {
        return Ok(None);
    }
    Ok(NoteIndex::load_from_file(&notes_path)?.scanned_through())
}

/// Persist wallet notes to `notes.json` using the v2 index format (atomic write).
/// Keeps any existing scan cursor so an empty-cache backfill can resume.
#[cfg(feature = "native")]
pub fn save_wallet_notes(notes: &[SerializableOrchardNote]) -> NozyResult<()> {
    use crate::note_index::NoteIndex;
    use crate::paths::get_wallet_data_dir;

    let notes_path = get_wallet_data_dir().join("notes.json");
    let cursor = if notes_path.exists() {
        NoteIndex::load_from_file(&notes_path)
            .ok()
            .and_then(|index| index.scanned_through())
    } else {
        None
    };
    let mut index = NoteIndex::from_notes(notes.to_vec());
    if let Some(height) = cursor {
        index.set_scanned_through(height);
    }
    index.save_to_file(&notes_path)
}

/// Record that the note cache has been scanned through `height`.
#[cfg(feature = "native")]
pub fn record_wallet_scan_cursor(height: u32) -> NozyResult<()> {
    use crate::note_index::NoteIndex;
    use crate::paths::get_wallet_data_dir;

    let notes_path = get_wallet_data_dir().join("notes.json");
    let mut index = if notes_path.exists() {
        NoteIndex::load_from_file(&notes_path)?
    } else {
        NoteIndex::new()
    };
    index.set_scanned_through(height);
    index.save_to_file(&notes_path)
}

/// Sum unspent note values from an in-memory note list.
#[cfg(feature = "native")]
pub fn wallet_unspent_balance_zatoshis(notes: &[SerializableOrchardNote]) -> u64 {
    notes
        .iter()
        .filter(|note| !note.spent)
        .map(|note| note.value)
        .sum()
}

/// Unspent notes for one ZIP-32 Orchard account.
#[cfg(feature = "native")]
pub fn notes_for_account(
    notes: &[SerializableOrchardNote],
    account: u32,
) -> Vec<SerializableOrchardNote> {
    notes
        .iter()
        .filter(|note| note.account == account)
        .cloned()
        .collect()
}

/// Unspent balance for the active Personal (0) or Business (1) account.
#[cfg(feature = "native")]
pub fn wallet_unspent_balance_for_active_account(notes: &[SerializableOrchardNote]) -> u64 {
    let account = crate::config::load_config().active_orchard_account();
    notes
        .iter()
        .filter(|note| !note.spent && note.account == account)
        .map(|note| note.value)
        .sum()
}

/// Release notes marked spent locally when a pilot tx expires unmined.
#[cfg(feature = "native")]
pub fn release_wallet_notes_by_nullifier_hex(nullifier_hexes: &[String]) -> NozyResult<usize> {
    use std::collections::HashSet;

    if nullifier_hexes.is_empty() {
        return Ok(0);
    }

    let targets: HashSet<Vec<u8>> = nullifier_hexes
        .iter()
        .filter_map(|h| hex::decode(h.trim()).ok())
        .collect();
    if targets.is_empty() {
        return Ok(0);
    }

    let mut notes = load_wallet_notes()?;
    let mut released = 0usize;
    for note in &mut notes {
        if note.spent && targets.contains(&note.nullifier_bytes) {
            note.spent = false;
            // Clear spend tag so reconcile cannot re-lock from a stale `spent_in_txid`.
            note.spent_in_txid = None;
            released += 1;
        }
    }

    if released > 0 {
        save_wallet_notes(&notes)?;
    }

    Ok(released)
}

/// Ensure local `notes.json` reflects outbound sends recorded in `sent_transactions.json`
/// and notes already tagged with `spent_in_txid`.
///
/// Only **Pending** and **Confirmed** sent records may lock notes. Expired/Failed sends
/// release their inputs **unless** another Pending/Confirmed record still claims them
/// (e.g. speed-up replacement), so available balance / Ironwood unspent notes recover.
#[cfg(feature = "native")]
pub fn reconcile_wallet_spends_from_local_state() -> NozyResult<usize> {
    use crate::transaction_history::{SentTransactionStorage, TransactionStatus};
    use std::collections::HashSet;

    let mut marked = 0usize;
    if let Ok(storage) = SentTransactionStorage::new() {
        let records = storage.get_all_transactions();
        let claimed: HashSet<String> = records
            .iter()
            .filter(|r| {
                matches!(
                    r.status,
                    TransactionStatus::Pending | TransactionStatus::Confirmed
                )
            })
            .flat_map(|r| r.spent_note_ids.iter().cloned())
            .collect();

        for record in &records {
            if record.spent_note_ids.is_empty() {
                continue;
            }
            match record.status {
                TransactionStatus::Pending | TransactionStatus::Confirmed => {
                    marked += mark_wallet_notes_spent_by_nullifier_hex(
                        &record.spent_note_ids,
                        Some(&record.txid),
                    )?;
                }
                TransactionStatus::Expired | TransactionStatus::Failed => {
                    let releasable: Vec<String> = record
                        .spent_note_ids
                        .iter()
                        .filter(|nf| !claimed.contains(nf.as_str()))
                        .cloned()
                        .collect();
                    let _ = release_wallet_notes_by_nullifier_hex(&releasable);
                }
            }
        }
    }

    let notes = load_wallet_notes()?;
    let mut by_spend_tx: std::collections::HashMap<String, Vec<String>> =
        std::collections::HashMap::new();
    for note in &notes {
        if note.spent {
            if let Some(txid) = &note.spent_in_txid {
                by_spend_tx
                    .entry(txid.clone())
                    .or_default()
                    .push(hex::encode(&note.nullifier_bytes));
            }
        }
    }
    for (txid, nullifiers) in by_spend_tx {
        marked += mark_wallet_notes_spent_by_nullifier_hex(&nullifiers, Some(&txid))?;
    }

    Ok(marked)
}

/// Mark notes spent in `notes.json` by canonical nullifier hex (post-broadcast).
#[cfg(feature = "native")]
pub fn mark_wallet_notes_spent_by_nullifier_hex(
    nullifier_hexes: &[String],
    broadcast_txid: Option<&str>,
) -> NozyResult<usize> {
    use std::collections::HashSet;

    if nullifier_hexes.is_empty() {
        return Ok(0);
    }

    let targets: HashSet<Vec<u8>> = nullifier_hexes
        .iter()
        .filter_map(|h| hex::decode(h.trim()).ok())
        .collect();
    if targets.is_empty() {
        return Ok(0);
    }

    let mut notes = load_wallet_notes()?;
    let mut marked = 0usize;
    for note in &mut notes {
        if !note.spent && targets.contains(&note.nullifier_bytes) {
            note.spent = true;
            if let Some(txid) = broadcast_txid {
                note.spent_in_txid = Some(txid.to_string());
            }
            marked += 1;
        }
    }

    if marked > 0 {
        save_wallet_notes(&notes)?;
    }

    Ok(marked)
}

/// Merge notes discovered during a scan into an existing cache.
///
/// Identity is **nullifier** (and `note_bytes` when nullifiers are empty). Never key on
/// `(txid, height, value)` alone — ZIP 318 splits routinely emit multiple equal-value
/// notes in one transaction; collapsing those twins under-reports balance.
#[cfg(feature = "native")]
pub fn merge_scanned_notes(
    existing: &mut Vec<SerializableOrchardNote>,
    new_notes: &[SerializableOrchardNote],
) {
    use std::collections::HashSet;

    let mut existing_nullifiers: HashSet<Vec<u8>> = existing
        .iter()
        .filter(|n| !n.nullifier_bytes.is_empty())
        .map(|n| n.nullifier_bytes.clone())
        .collect();
    let mut existing_note_bytes: HashSet<Vec<u8>> = existing
        .iter()
        .filter(|n| !n.note_bytes.is_empty())
        .map(|n| n.note_bytes.clone())
        .collect();

    for new_note in new_notes {
        if !new_note.nullifier_bytes.is_empty() {
            if let Some(row) = existing
                .iter_mut()
                .find(|n| n.nullifier_bytes == new_note.nullifier_bytes)
            {
                merge_note_scan_fields(row, new_note);
                continue;
            }
            if existing_nullifiers.contains(&new_note.nullifier_bytes) {
                continue;
            }
            existing_nullifiers.insert(new_note.nullifier_bytes.clone());
            if !new_note.note_bytes.is_empty() {
                existing_note_bytes.insert(new_note.note_bytes.clone());
            }
            existing.push(new_note.clone());
            continue;
        }

        // Legacy / incomplete rows without a nullifier: fall back to note ciphertext bytes.
        if !new_note.note_bytes.is_empty() {
            if let Some(row) = existing
                .iter_mut()
                .find(|n| !n.note_bytes.is_empty() && n.note_bytes == new_note.note_bytes)
            {
                merge_note_scan_fields(row, new_note);
                continue;
            }
            if existing_note_bytes.contains(&new_note.note_bytes) {
                continue;
            }
            existing_note_bytes.insert(new_note.note_bytes.clone());
            existing.push(new_note.clone());
            continue;
        }

        // No nullifier and no note bytes — cannot safely identity-merge (F-14).
        // Drop instead of appending opaque rows that inflate / corrupt the cache.
        eprintln!(
            "⚠️  Skipping scanned note with empty nullifier and empty note_bytes \
             (txid={}, height={}, value={}) — run `nozy notes-doctor` if balance looks wrong.",
            new_note.txid, new_note.block_height, new_note.value
        );
    }
}

/// Nullifiers present in `scanned` but missing from `existing` after a merge (should be empty).
#[cfg(feature = "native")]
pub fn missing_scanned_nullifiers_after_merge(
    existing: &[SerializableOrchardNote],
    scanned: &[SerializableOrchardNote],
) -> Vec<Vec<u8>> {
    use std::collections::HashSet;

    let have: HashSet<&[u8]> = existing
        .iter()
        .filter(|n| !n.nullifier_bytes.is_empty())
        .map(|n| n.nullifier_bytes.as_slice())
        .collect();

    let mut missing = Vec::new();
    let mut seen = HashSet::new();
    for note in scanned {
        if note.nullifier_bytes.is_empty() {
            continue;
        }
        if !have.contains(note.nullifier_bytes.as_slice())
            && seen.insert(note.nullifier_bytes.clone())
        {
            missing.push(note.nullifier_bytes.clone());
        }
    }
    missing
}

/// Snapshot of note-cache hazards that historically hid ZEC (collapsed twins, empty ids).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NoteCacheIntegrity {
    pub total_notes: usize,
    pub unspent_notes: usize,
    pub unspent_zatoshis: u64,
    pub empty_nullifier_notes: usize,
    pub duplicate_nullifier_groups: usize,
    /// Groups of unspent notes that share (txid, height, value) with distinct nullifiers.
    /// Count ≥ 2 is **healthy** for ZIP 318; the bug was dropping these to 1.
    pub equal_value_unspent_groups: usize,
    pub equal_value_unspent_extra_notes: usize,
}

#[cfg(feature = "native")]
pub fn note_cache_integrity(notes: &[SerializableOrchardNote]) -> NoteCacheIntegrity {
    use std::collections::{HashMap, HashSet};

    let unspent: Vec<&SerializableOrchardNote> = notes.iter().filter(|n| !n.spent).collect();
    let unspent_zatoshis = unspent.iter().map(|n| n.value).sum();

    let empty_nullifier_notes = notes
        .iter()
        .filter(|n| n.nullifier_bytes.is_empty())
        .count();

    let mut by_nf: HashMap<&[u8], usize> = HashMap::new();
    for note in notes {
        if note.nullifier_bytes.is_empty() {
            continue;
        }
        *by_nf.entry(note.nullifier_bytes.as_slice()).or_insert(0) += 1;
    }
    let duplicate_nullifier_groups = by_nf.values().filter(|&&c| c > 1).count();

    let mut by_value_key: HashMap<(String, u32, u64), HashSet<Vec<u8>>> = HashMap::new();
    for note in &unspent {
        if note.nullifier_bytes.is_empty() {
            continue;
        }
        by_value_key
            .entry((note.txid.clone(), note.block_height, note.value))
            .or_default()
            .insert(note.nullifier_bytes.clone());
    }
    let mut equal_value_unspent_groups = 0usize;
    let mut equal_value_unspent_extra_notes = 0usize;
    for nfs in by_value_key.values() {
        if nfs.len() >= 2 {
            equal_value_unspent_groups += 1;
            equal_value_unspent_extra_notes += nfs.len() - 1;
        }
    }

    NoteCacheIntegrity {
        total_notes: notes.len(),
        unspent_notes: unspent.len(),
        unspent_zatoshis,
        empty_nullifier_notes,
        duplicate_nullifier_groups,
        equal_value_unspent_groups,
        equal_value_unspent_extra_notes,
    }
}

#[cfg(feature = "native")]
fn take_newer_witness(
    existing_hex: &mut Option<String>,
    existing_tip: &mut Option<u32>,
    new_hex: &Option<String>,
    new_tip: Option<u32>,
) {
    let Some(new) = new_hex.as_ref().filter(|w| !w.is_empty()) else {
        return;
    };
    let old_empty = existing_hex.as_ref().is_none_or(|h| h.is_empty());
    let new_t = new_tip.unwrap_or(0);
    let old_t = existing_tip.unwrap_or(0);
    if old_empty || new_t >= old_t {
        *existing_hex = Some(new.clone());
        *existing_tip = new_tip;
    }
}

#[cfg(feature = "native")]
fn merge_note_scan_fields(
    existing: &mut SerializableOrchardNote,
    new_note: &SerializableOrchardNote,
) {
    existing.spent = existing.spent || new_note.spent;
    if new_note.rho_bytes.is_some() {
        existing.nullifier_bytes = new_note.nullifier_bytes.clone();
        existing.rho_bytes = new_note.rho_bytes.clone();
        existing.rseed_bytes = new_note.rseed_bytes.clone();
    }
    take_newer_witness(
        &mut existing.orchard_incremental_witness_hex,
        &mut existing.orchard_witness_tip_height,
        &new_note.orchard_incremental_witness_hex,
        new_note.orchard_witness_tip_height,
    );
    take_newer_witness(
        &mut existing.ironwood_incremental_witness_hex,
        &mut existing.ironwood_witness_tip_height,
        &new_note.ironwood_incremental_witness_hex,
        new_note.ironwood_witness_tip_height,
    );
    if existing.spent_in_txid.is_none() {
        existing.spent_in_txid = new_note.spent_in_txid.clone();
    }
    if existing.memo.is_empty() && !new_note.memo.is_empty() {
        existing.memo = new_note.memo.clone();
    }
    if existing.account == 0 && new_note.account != 0 {
        existing.account = new_note.account;
    }
}

/// Notes found for a spending key that is not this wallet's seed.
#[derive(Debug, Default)]
pub struct ExternalKeyScan {
    pub spendable: Vec<SpendableNote>,
    pub found_notes: usize,
    pub spent_notes: usize,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct NoteScanResult {
    pub notes: Vec<SerializableOrchardNote>,
    pub total_balance: u64,
    pub unspent_count: usize,
    pub spendable_count: usize,
}

pub struct NoteScanner<'a> {
    wallet: &'a HDWallet,
    zebra_client: ZebraClient,
    note_index: Option<NoteIndex>,
    block_cache: Option<Arc<SimpleCache<Vec<ParsedTransaction>>>>,
    parallel_blocks: usize,
    index_path: Option<std::path::PathBuf>,
}

impl<'a> NoteScanner<'a> {
    pub fn new(wallet: &'a HDWallet, zebra_client: ZebraClient) -> Self {
        Self {
            wallet,
            zebra_client,
            note_index: None,
            block_cache: None,
            parallel_blocks: 5,
            index_path: None,
        }
    }

    pub fn set_parallel_blocks(&mut self, count: usize) {
        self.parallel_blocks = count.max(1).min(50);
    }

    pub fn enable_block_cache(&mut self) {
        if self.block_cache.is_none() {
            self.block_cache = Some(Arc::new(SimpleCache::new(3600))); // 1 hour TTL
        }
    }

    pub fn with_index(wallet: &'a HDWallet, zebra_client: ZebraClient, index: NoteIndex) -> Self {
        Self {
            wallet,
            zebra_client,
            note_index: Some(index),
            block_cache: None,
            parallel_blocks: 5,
            index_path: None,
        }
    }

    pub fn with_index_file(
        wallet: &'a HDWallet,
        zebra_client: ZebraClient,
        index_path: &std::path::PathBuf,
    ) -> NozyResult<Self> {
        let index = NoteIndex::load_from_file(index_path)?;
        Ok(Self {
            wallet,
            zebra_client,
            note_index: Some(index),
            block_cache: None,
            parallel_blocks: 5,
            index_path: Some(index_path.clone()),
        })
    }

    pub fn get_index(&self) -> Option<&NoteIndex> {
        self.note_index.as_ref()
    }

    pub fn get_index_mut(&mut self) -> Option<&mut NoteIndex> {
        self.note_index.as_mut()
    }

    pub fn take_index(self) -> Option<NoteIndex> {
        self.note_index
    }

    pub fn save_index(&self, path: &std::path::PathBuf) -> NozyResult<()> {
        if let Some(ref index) = self.note_index {
            index.save_to_file(path)
        } else {
            Ok(())
        }
    }

    pub async fn scan_notes(
        &mut self,
        start_height: Option<u32>,
        end_height: Option<u32>,
    ) -> NozyResult<(NoteScanResult, Vec<SpendableNote>)> {
        let start_height = if let Some(start) = start_height {
            start
        } else {
            3050000
        };

        let chain_tip = self.zebra_client.get_block_count().await?;
        let requested_end = if let Some(end) = end_height {
            end
        } else {
            let max_scan = start_height + 1000;
            max_scan
        };
        let end_height = requested_end.min(chain_tip);

        let start_height = start_height.min(end_height);
        // Full-range in-scan trees hung this Zebrad path. Only single-block rescan is used
        // to bootstrap witnesses for notes that were persisted without hex.
        let track_in_scan_witnesses = start_height == end_height;

        let total_blocks = (end_height - start_height + 1) as u64;
        if scan_log::scan_progress_enabled() {
            println!(
                "Scanning blocks {} to {} for Orchard notes... ({} blocks)",
                start_height, end_height, total_blocks
            );
        } else {
            tracing::info!(
                start_height,
                end_height,
                total_blocks,
                "Scanning Orchard notes"
            );
        }

        let pb = if scan_log::scan_progress_enabled() {
            let pb = ProgressBar::new(total_blocks);
            pb.set_style(
                ProgressStyle::default_bar()
                    .template("{spinner:.green} [{elapsed_precise}] [{wide_bar:.cyan/blue}] {pos}/{len} blocks ({percent}%) | {msg}")
                    .unwrap_or_else(|_| ProgressStyle::default_bar())
                    .progress_chars("#>-"),
            );
            pb.set_message("Scanning blocks...");
            pb
        } else {
            ProgressBar::hidden()
        };

        let scan_accounts = derive_wallet_scan_accounts(self.wallet)?;

        if scan_log::scan_progress_enabled() {
            pb.println(
                "Generated scanning keys for personal and business accounts (Orchard only; External and Internal scopes)",
            );
        }

        let mut note_index = self.note_index.take().unwrap_or_else(NoteIndex::new);
        let mut all_notes = Vec::new();
        let mut spendable_notes = Vec::new();

        let block_cache = self
            .block_cache
            .clone()
            .unwrap_or_else(|| Arc::new(SimpleCache::new(3600)));

        let mut current_height = start_height;
        let zebra_client = &self.zebra_client;

        let mut witness_tracker: Option<OrchardWitnessTracker> =
            if track_in_scan_witnesses && matches!(zebra_client.protocol(), Protocol::JsonRpc) {
                let initial_tree: OrchardCommitmentTree = if start_height <= 1 {
                    OrchardCommitmentTree::empty()
                } else {
                    let cp = start_height.saturating_sub(1);
                    let parsed = zebra_client.get_orchard_treestate_parsed(cp).await?;
                    if let Some(fs) = parsed.final_state {
                        orchard_commitment_tree_from_final_state(&fs)?
                    } else {
                        OrchardCommitmentTree::empty()
                    }
                };
                Some(OrchardWitnessTracker::new(initial_tree))
            } else {
                None
            };
        let mut ironwood_witness_tracker: Option<IronwoodWitnessTracker> =
            if track_in_scan_witnesses && matches!(zebra_client.protocol(), Protocol::JsonRpc) {
                let initial_tree: Option<IronwoodCommitmentTree> = if start_height <= 1 {
                    Some(IronwoodCommitmentTree::empty())
                } else {
                    let cp = start_height.saturating_sub(1);
                    match zebra_client.get_ironwood_treestate_parsed(cp).await {
                        Ok(parsed) => {
                            if let Some(fs) = parsed.final_state {
                                Some(ironwood_commitment_tree_from_final_state(&fs)?)
                            } else {
                                Some(IronwoodCommitmentTree::empty())
                            }
                        }
                        Err(e) => {
                            tracing::debug!(
                                error = %e,
                                checkpoint_height = cp,
                                "Ironwood treestate unavailable; skipping Ironwood witness tracking for this scan"
                            );
                            None
                        }
                    }
                };
                initial_tree.map(IronwoodWitnessTracker::new)
            } else {
                None
            };

        // One block at a time: overlapping verbosity-2 getblock calls hung Zebrad after the
        // first height.
        while current_height <= end_height {
            let height = current_height;
            pb.set_message(format!("Block {}", height));
            let cache_key = format!("block_{}", height);
            let block_result = if let Some(cached) = block_cache.get(&cache_key) {
                Ok(cached)
            } else {
                match zebra_client.get_block(height).await {
                    Ok(block_data) => match serde_json::to_value(&block_data) {
                        Ok(block_value) => {
                            let result = Self::parse_block_data(&block_value, height);
                            if let Ok(ref txs) = result {
                                block_cache.set(cache_key, txs.clone());
                            }
                            result
                        }
                        Err(e) => Err(NozyError::InvalidOperation(format!(
                            "Failed to serialize block data: {}",
                            e
                        ))),
                    },
                    Err(e) => Err(NozyError::NetworkError(format!(
                        "Failed to fetch block while scanning notes: {}",
                        e
                    ))),
                }
            };

            match block_result {
                Ok(transactions) => {
                    if let Err(e) = self.process_block_orchard_actions(
                        &transactions,
                        height,
                        &scan_accounts,
                        witness_tracker.as_mut(),
                        &mut note_index,
                        &mut all_notes,
                        &mut spendable_notes,
                        &pb,
                    ) {
                        return Err(NozyError::ScanAtBlock {
                            height,
                            detail: e.to_string(),
                        });
                    }
                    if let Err(e) = self.process_block_ironwood_actions(
                        &transactions,
                        height,
                        &scan_accounts,
                        ironwood_witness_tracker.as_mut(),
                        &mut note_index,
                        &mut all_notes,
                        &mut spendable_notes,
                        &pb,
                    ) {
                        return Err(NozyError::ScanAtBlock {
                            height,
                            detail: e.to_string(),
                        });
                    }
                }
                Err(e) => {
                    return Err(NozyError::ScanAtBlock {
                        height,
                        detail: e.to_string(),
                    });
                }
            }

            pb.inc(1);
            if !track_in_scan_witnesses && (height == end_height || height % 25 == 0) {
                let _ = crate::config::update_last_scan_height(height);
                let _ = crate::wallet_profiles::touch_active_profile_scan_height(height);
                note_index.set_scanned_through(height);
                if let Some(path) = self.index_path.as_ref() {
                    let _ = note_index.save_to_file(path);
                }
            }
            current_height += 1;
        }

        if let Some(ref tr) = witness_tracker {
            note_index.apply_orchard_witnesses_from_tracker(tr, end_height)?;
            for sn in &mut spendable_notes {
                if sn.pool != ShieldedPool::Orchard {
                    continue;
                }
                let nf = sn.orchard_note.nullifier.to_bytes();
                if let Some(w) = tr.serialized_witness_for_nullifier(&nf)? {
                    sn.orchard_incremental_witness_hex = Some(hex::encode(w));
                    sn.orchard_witness_tip_height = Some(end_height);
                }
            }
        }
        if let Some(ref tr) = ironwood_witness_tracker {
            note_index.apply_ironwood_witnesses_from_tracker(tr, end_height)?;
            for sn in &mut spendable_notes {
                if sn.pool != ShieldedPool::Ironwood {
                    continue;
                }
                let nf = sn.orchard_note.nullifier.to_bytes();
                if let Some(w) = tr.serialized_witness_for_nullifier(&nf)? {
                    sn.ironwood_incremental_witness_hex = Some(hex::encode(w));
                    sn.ironwood_witness_tip_height = Some(end_height);
                }
            }
        }

        spendable_notes.retain(|sn| {
            let nf = sn.orchard_note.nullifier.to_bytes();
            note_index
                .get_note_by_nullifier(&nf)
                .map(|n| !n.spent)
                .unwrap_or(!sn.orchard_note.spent)
        });

        if scan_log::scan_progress_enabled() {
            pb.finish_with_message("Scanning complete!");
        }

        let total_balance = note_index.total_balance();
        let unspent_count = note_index.unspent_count();
        let spendable_count = spendable_notes.len();

        let serializable_notes: Vec<SerializableOrchardNote> = note_index.get_all_notes().to_vec();

        self.note_index = Some(note_index);

        let result = NoteScanResult {
            notes: serializable_notes,
            total_balance,
            unspent_count,
            spendable_count,
        };

        if scan_log::scan_progress_enabled() {
            println!(
                "Scan complete: Orchard {} notes ({} spendable, {} ZAT)",
                result.notes.len(),
                spendable_count,
                total_balance
            );
        } else {
            tracing::info!(
                notes = result.notes.len(),
                spendable = spendable_count,
                balance_zat = total_balance,
                "Orchard scan complete"
            );
        }

        Ok((result, spendable_notes))
    }

    /// Scan `start_height..=end_height` for notes controlled by `spending_key`.
    ///
    /// Does not write the wallet note cache or move the user's scan checkpoint.
    /// Used to redeem a gift card whose key is not part of this wallet's seed.
    pub async fn scan_for_spending_key(
        &self,
        spending_key: &SpendingKey,
        start_height: u32,
        end_height: u32,
    ) -> NozyResult<ExternalKeyScan> {
        if start_height > end_height {
            return Ok(ExternalKeyScan::default());
        }

        let orchard_fvk = FullViewingKey::from(spending_key);
        let orchard_ivk_external = orchard_fvk.to_ivk(orchard::keys::Scope::External);
        let orchard_ivk_internal = orchard_fvk.to_ivk(orchard::keys::Scope::Internal);
        let scan_accounts = [ScanAccountKeys {
            account: 0,
            fvk: orchard_fvk,
            ivk_external: orchard_ivk_external,
            ivk_internal: orchard_ivk_internal,
            sk: spending_key.clone(),
        }];
        let pb = ProgressBar::hidden();
        let mut note_index = NoteIndex::new();
        let mut all_notes = Vec::new();
        let mut spendable_notes = Vec::new();

        let mut witness_tracker: Option<OrchardWitnessTracker> =
            if matches!(self.zebra_client.protocol(), Protocol::JsonRpc) {
                let initial_tree: OrchardCommitmentTree = if start_height <= 1 {
                    OrchardCommitmentTree::empty()
                } else {
                    let cp = start_height.saturating_sub(1);
                    let parsed = self.zebra_client.get_orchard_treestate_parsed(cp).await?;
                    if let Some(fs) = parsed.final_state {
                        orchard_commitment_tree_from_final_state(&fs)?
                    } else {
                        OrchardCommitmentTree::empty()
                    }
                };
                Some(OrchardWitnessTracker::new(initial_tree))
            } else {
                None
            };
        let mut ironwood_witness_tracker: Option<IronwoodWitnessTracker> =
            if matches!(self.zebra_client.protocol(), Protocol::JsonRpc) {
                let initial_tree: Option<IronwoodCommitmentTree> = if start_height <= 1 {
                    Some(IronwoodCommitmentTree::empty())
                } else {
                    let cp = start_height.saturating_sub(1);
                    match self.zebra_client.get_ironwood_treestate_parsed(cp).await {
                        Ok(parsed) => {
                            if let Some(fs) = parsed.final_state {
                                Some(ironwood_commitment_tree_from_final_state(&fs)?)
                            } else {
                                Some(IronwoodCommitmentTree::empty())
                            }
                        }
                        Err(e) => {
                            tracing::debug!(
                                error = %e,
                                checkpoint_height = cp,
                                "Ironwood treestate unavailable during gift-card scan"
                            );
                            None
                        }
                    }
                };
                initial_tree.map(IronwoodWitnessTracker::new)
            } else {
                None
            };

        let mut current_height = start_height;
        while current_height <= end_height {
            let height = current_height;
            let block_data =
                self.zebra_client
                    .get_block(height)
                    .await
                    .map_err(|e| NozyError::ScanAtBlock {
                        height,
                        detail: format!("Failed to fetch block: {e}"),
                    })?;
            let block_value =
                serde_json::to_value(&block_data).map_err(|e| NozyError::ScanAtBlock {
                    height,
                    detail: format!("Failed to serialize block data: {e}"),
                })?;
            let transactions = Self::parse_block_data(&block_value, height).map_err(|e| {
                NozyError::ScanAtBlock {
                    height,
                    detail: e.to_string(),
                }
            })?;
            self.process_block_orchard_actions(
                &transactions,
                height,
                &scan_accounts,
                witness_tracker.as_mut(),
                &mut note_index,
                &mut all_notes,
                &mut spendable_notes,
                &pb,
            )
            .map_err(|e| NozyError::ScanAtBlock {
                height,
                detail: e.to_string(),
            })?;
            self.process_block_ironwood_actions(
                &transactions,
                height,
                &scan_accounts,
                ironwood_witness_tracker.as_mut(),
                &mut note_index,
                &mut all_notes,
                &mut spendable_notes,
                &pb,
            )
            .map_err(|e| NozyError::ScanAtBlock {
                height,
                detail: e.to_string(),
            })?;
            current_height += 1;
        }

        if let Some(ref tr) = witness_tracker {
            note_index.apply_orchard_witnesses_from_tracker(tr, end_height)?;
            for sn in &mut spendable_notes {
                if sn.pool != ShieldedPool::Orchard {
                    continue;
                }
                let nf = sn.orchard_note.nullifier.to_bytes();
                if let Some(w) = tr.serialized_witness_for_nullifier(&nf)? {
                    sn.orchard_incremental_witness_hex = Some(hex::encode(w));
                    sn.orchard_witness_tip_height = Some(end_height);
                }
            }
        }
        if let Some(ref tr) = ironwood_witness_tracker {
            note_index.apply_ironwood_witnesses_from_tracker(tr, end_height)?;
            for sn in &mut spendable_notes {
                if sn.pool != ShieldedPool::Ironwood {
                    continue;
                }
                let nf = sn.orchard_note.nullifier.to_bytes();
                if let Some(w) = tr.serialized_witness_for_nullifier(&nf)? {
                    sn.ironwood_incremental_witness_hex = Some(hex::encode(w));
                    sn.ironwood_witness_tip_height = Some(end_height);
                }
            }
        }

        spendable_notes.retain(|sn| {
            let nf = sn.orchard_note.nullifier.to_bytes();
            note_index
                .get_note_by_nullifier(&nf)
                .map(|n| !n.spent)
                .unwrap_or(!sn.orchard_note.spent)
        });

        let notes = note_index.get_all_notes();
        Ok(ExternalKeyScan {
            spendable: spendable_notes,
            found_notes: notes.len(),
            spent_notes: notes.iter().filter(|n| n.spent).count(),
        })
    }

    fn process_block_orchard_actions(
        &self,
        transactions: &[ParsedTransaction],
        block_height: u32,
        accounts: &[ScanAccountKeys],
        mut witness_tracker: Option<&mut OrchardWitnessTracker>,
        note_index: &mut NoteIndex,
        all_notes: &mut Vec<OrchardNote>,
        spendable_notes: &mut Vec<SpendableNote>,
        pb: &ProgressBar,
    ) -> NozyResult<()> {
        for tx in transactions {
            self.process_shielded_actions(
                &tx.txid,
                &tx.orchard_actions,
                ShieldedPool::Orchard,
                block_height,
                accounts,
                witness_tracker.as_mut().map(|tr| &mut **tr),
                note_index,
                all_notes,
                spendable_notes,
                pb,
            )?;
        }
        Ok(())
    }

    fn process_block_ironwood_actions(
        &self,
        transactions: &[ParsedTransaction],
        block_height: u32,
        accounts: &[ScanAccountKeys],
        mut witness_tracker: Option<&mut IronwoodWitnessTracker>,
        note_index: &mut NoteIndex,
        all_notes: &mut Vec<OrchardNote>,
        spendable_notes: &mut Vec<SpendableNote>,
        pb: &ProgressBar,
    ) -> NozyResult<()> {
        for tx in transactions {
            self.process_shielded_actions(
                &tx.txid,
                &tx.ironwood_actions,
                ShieldedPool::Ironwood,
                block_height,
                accounts,
                witness_tracker.as_mut().map(|tr| &mut **tr),
                note_index,
                all_notes,
                spendable_notes,
                pb,
            )?;
        }
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    fn process_shielded_actions<T: ShieldedWitnessTrackerOps>(
        &self,
        txid: &str,
        actions: &[OrchardActionData],
        pool: ShieldedPool,
        block_height: u32,
        accounts: &[ScanAccountKeys],
        mut witness_tracker: Option<&mut T>,
        note_index: &mut NoteIndex,
        all_notes: &mut Vec<OrchardNote>,
        spendable_notes: &mut Vec<SpendableNote>,
        pb: &ProgressBar,
    ) -> NozyResult<()> {
        for (action_idx, action) in actions.iter().enumerate() {
            if action.nullifier.len() == 32 {
                for keys in accounts {
                    if note_index.mark_note_spent_on_chain(&action.nullifier, &keys.fvk, Some(txid))
                    {
                        spendable_notes.retain(|sn| {
                            sn.orchard_note.nullifier.to_bytes().as_slice() != action.nullifier
                        });
                    }
                }
            }

            let cmx_node = merkle_hash_from_cmx_bytes(&action.cmx)?;
            if let Some(tr) = witness_tracker.as_mut() {
                tr.append_cmx(cmx_node)?;
            }

            let mut chosen: Option<(OrchardNote, orchard::keys::Scope, &ScanAccountKeys)> = None;
            for keys in accounts {
                let found = match self.decrypt_shielded_action(
                    action,
                    pool,
                    &keys.fvk,
                    &keys.ivk_external,
                    block_height,
                    txid,
                    orchard::keys::Scope::External,
                    keys.account,
                ) {
                    Ok(Some(n)) => Some((n, orchard::keys::Scope::External)),
                    Ok(None) => match self.decrypt_shielded_action(
                        action,
                        pool,
                        &keys.fvk,
                        &keys.ivk_internal,
                        block_height,
                        txid,
                        orchard::keys::Scope::Internal,
                        keys.account,
                    ) {
                        Ok(Some(n)) => Some((n, orchard::keys::Scope::Internal)),
                        Ok(None) => None,
                        Err(e) => return Err(e),
                    },
                    Err(e) => return Err(e),
                };
                if let Some((note, scope)) = found {
                    chosen = Some((note, scope, keys));
                    break;
                }
            }

            if let Some((orchard_note, scope, keys)) = chosen {
                if let Some(tr) = witness_tracker.as_mut() {
                    tr.register_discovered_note(orchard_note.nullifier.to_bytes())?;
                }

                if scan_log::scan_progress_enabled() {
                    pb.println(format!(
                        "Found {} note in block {} (scope: {:?})",
                        pool, block_height, scope
                    ));
                } else {
                    tracing::info!(block_height, ?scope, %pool, "Found shielded note");
                }

                let nf = orchard_note.nullifier.to_bytes();
                let witness_hex = if let Some(t) = witness_tracker.as_ref() {
                    match t.serialized_witness_for_nullifier(&nf) {
                        Ok(Some(b)) => Some(hex::encode(b)),
                        Ok(None) => None,
                        Err(e) => return Err(e),
                    }
                } else {
                    None
                };

                let mut serializable: SerializableOrchardNote = (&orchard_note).into();
                serializable.pool = pool;
                serializable.set_witness_for_pool(witness_hex.clone(), Some(block_height));
                note_index.add_note(serializable);

                all_notes.push(orchard_note.clone());

                {
                    let mut spendable = SpendableNote {
                        orchard_note,
                        spending_key: keys.sk.clone(),
                        derivation_path: format!("m/32'/133'/{}'/0/{}", keys.account, action_idx),
                        pool,
                        orchard_incremental_witness_hex: None,
                        orchard_witness_tip_height: None,
                        ironwood_incremental_witness_hex: None,
                        ironwood_witness_tip_height: None,
                    };
                    match pool {
                        ShieldedPool::Orchard => {
                            spendable.orchard_incremental_witness_hex = witness_hex.clone();
                            spendable.orchard_witness_tip_height = Some(block_height);
                        }
                        ShieldedPool::Ironwood => {
                            spendable.ironwood_incremental_witness_hex = witness_hex.clone();
                            spendable.ironwood_witness_tip_height = Some(block_height);
                        }
                    }
                    spendable_notes.push(spendable);
                }
            }
        }
        Ok(())
    }

    fn decrypt_shielded_action(
        &self,
        action: &OrchardActionData,
        pool: ShieldedPool,
        orchard_fvk: &FullViewingKey,
        ivk: &IncomingViewingKey,
        block_height: u32,
        txid: &str,
        scope: orchard::keys::Scope,
        account: u32,
    ) -> NozyResult<Option<OrchardNote>> {
        use orchard::{
            keys::PreparedIncomingViewingKey,
            note::{ExtractedNoteCommitment, Nullifier},
            note_encryption::{CompactAction, IronwoodDomain, OrchardDomain},
        };
        use zcash_note_encryption::EphemeralKeyBytes;

        scan_verbose!(
            "Attempting {:?} action decryption in transaction {} (scope: {:?})",
            pool,
            txid,
            scope
        );

        let nullifier_result = Nullifier::from_bytes(&action.nullifier);
        let nullifier = match nullifier_result.into_option() {
            Some(n) => n,
            None => {
                scan_verbose!("Invalid nullifier bytes");
                return Ok(None);
            }
        };

        let cmx_result = ExtractedNoteCommitment::from_bytes(&action.cmx);
        let cmx = match cmx_result.into_option() {
            Some(c) => c,
            None => {
                scan_verbose!("Invalid cmx bytes");
                return Ok(None);
            }
        };

        let ephemeral_key = EphemeralKeyBytes::from(action.ephemeral_key);

        let mut compact_enc_ciphertext = [0u8; 52];
        if action.encrypted_note.len() >= 52 {
            compact_enc_ciphertext.copy_from_slice(&action.encrypted_note[..52]);
        } else {
            scan_verbose!("Encrypted note too short for CompactAction");
            return Ok(None);
        }

        let compact_action =
            CompactAction::from_parts(nullifier, cmx, ephemeral_key, compact_enc_ciphertext);

        if let Some((note, address, memo)) = crate::received_memo::try_decrypt_full_action(
            pool,
            ivk,
            &action.nullifier,
            &action.cmx,
            &action.ephemeral_key,
            &action.encrypted_note,
        ) {
            scan_verbose!("Decrypted full note (with memo) in transaction {}", txid);
            let canonical_nullifier = note.nullifier(orchard_fvk);
            return Ok(Some(OrchardNote {
                value: note.value().inner(),
                address,
                nullifier: canonical_nullifier,
                block_height,
                txid: txid.to_string(),
                spent: false,
                memo,
                note,
                account,
            }));
        }

        let prepared_ivk = PreparedIncomingViewingKey::new(ivk);

        let decrypted = match pool {
            ShieldedPool::Orchard => {
                let domain = OrchardDomain::for_compact_action(&compact_action);
                try_compact_note_decryption(&domain, &prepared_ivk, &compact_action)
            }
            ShieldedPool::Ironwood => {
                let domain = IronwoodDomain::for_compact_action(&compact_action);
                try_compact_note_decryption(&domain, &prepared_ivk, &compact_action)
            }
        };

        match decrypted {
            Some((note, address)) => {
                scan_verbose!("Successfully decrypted note: {} ZAT", note.value().inner());

                let canonical_nullifier = note.nullifier(orchard_fvk);

                let orchard_note = OrchardNote {
                    note: note.clone(),
                    value: note.value().inner(),
                    address: address.clone(),
                    nullifier: canonical_nullifier,
                    block_height,
                    txid: txid.to_string(),
                    spent: false,
                    memo: Vec::new(),
                    account,
                };

                Ok(Some(orchard_note))
            }
            None => Ok(None),
        }
    }

    pub(crate) fn parse_block_data(
        block_data: &serde_json::Value,
        height: u32,
    ) -> NozyResult<Vec<ParsedTransaction>> {
        let block_json: serde_json::Value = serde_json::to_value(block_data).map_err(|e| {
            NozyError::InvalidOperation(format!("Failed to serialize block data: {}", e))
        })?;

        let mut transactions = Vec::new();

        if let Some(tx_array) = block_json.get("tx").and_then(|v| v.as_array()) {
            for (i, tx) in tx_array.iter().enumerate() {
                if let Some(txid) = tx.get("txid").and_then(|v| v.as_str()) {
                    let orchard_actions = tx
                        .get("orchard")
                        .map(Self::parse_orchard_actions_from_json_static)
                        .transpose()?
                        .unwrap_or_default();
                    let ironwood_actions = tx
                        .get("ironwood")
                        .or_else(|| tx.get("ironwoodActions"))
                        .or_else(|| tx.get("ironwood_actions"))
                        .map(Self::parse_orchard_actions_from_json_static)
                        .transpose()?
                        .unwrap_or_default();

                    if !orchard_actions.is_empty() || !ironwood_actions.is_empty() {
                        let raw_hex = tx.get("hex").and_then(|v| v.as_str()).unwrap_or("");
                        let parsed_tx = ParsedTransaction {
                            txid: txid.to_string(),
                            height,
                            index: i as u32,
                            raw_data: hex::decode(raw_hex).unwrap_or_default(),
                            orchard_actions,
                            ironwood_actions,
                        };

                        transactions.push(parsed_tx);
                    }
                }
            }
        }

        Ok(transactions)
    }

    #[allow(dead_code)] // Reserved for future block transaction parsing functionality
    async fn get_block_transactions(&self, height: u32) -> NozyResult<Vec<ParsedTransaction>> {
        let block_hash = self.zebra_client.get_block_hash(height).await?;
        let block_data = self.zebra_client.get_block_by_hash(&block_hash, 2).await?;
        let block_value = serde_json::to_value(&block_data).map_err(|e| {
            NozyError::InvalidOperation(format!("Failed to serialize block data: {}", e))
        })?;
        Self::parse_block_data(&block_value, height)
    }

    #[allow(dead_code)] // Reserved for future Orchard action parsing functionality
    fn parse_orchard_actions_from_json(
        &self,
        orchard_json: &serde_json::Value,
    ) -> NozyResult<Vec<OrchardActionData>> {
        Self::parse_orchard_actions_from_json_static(orchard_json)
    }

    fn parse_orchard_actions_from_json_static(
        orchard_json: &serde_json::Value,
    ) -> NozyResult<Vec<OrchardActionData>> {
        let mut actions = Vec::new();

        if let Some(actions_array) = orchard_json
            .get("actions")
            .and_then(|a| a.as_array())
            .or_else(|| orchard_json.as_array())
        {
            scan_verbose!("Found {} shielded actions to parse", actions_array.len());
            for (idx, action) in actions_array.iter().enumerate() {
                let nullifier_hex = action["nullifier"].as_str().unwrap_or("");
                let cmx_hex = action["cmx"].as_str().unwrap_or("");
                let ephemeral_key_hex = action["ephemeralKey"].as_str().unwrap_or("");
                let enc_ciphertext_hex = action["encCiphertext"].as_str().unwrap_or("");
                let out_ciphertext_hex = action["outCiphertext"].as_str().unwrap_or("");

                let cv_hex = action["cv"].as_str().unwrap_or("");
                let rk_hex = action["rk"].as_str().unwrap_or("");

                let nullifier = hex::decode(nullifier_hex).map_err(|e| {
                    NozyError::InvalidOperation(format!("Failed to decode nullifier hex: {}", e))
                })?;
                let cmx = hex::decode(cmx_hex).map_err(|e| {
                    NozyError::InvalidOperation(format!("Failed to decode cmx hex: {}", e))
                })?;
                let ephemeral_key = hex::decode(ephemeral_key_hex).map_err(|e| {
                    NozyError::InvalidOperation(format!(
                        "Failed to decode ephemeral_key hex: {}",
                        e
                    ))
                })?;
                let enc_ciphertext = hex::decode(enc_ciphertext_hex).map_err(|e| {
                    NozyError::InvalidOperation(format!(
                        "Failed to decode encCiphertext hex: {}",
                        e
                    ))
                })?;
                let out_ciphertext = hex::decode(out_ciphertext_hex).map_err(|e| {
                    NozyError::InvalidOperation(format!(
                        "Failed to decode outCiphertext hex: {}",
                        e
                    ))
                })?;
                let cv = hex::decode(cv_hex).map_err(|e| {
                    NozyError::InvalidOperation(format!("Failed to decode cv hex: {}", e))
                })?;
                let rk = hex::decode(rk_hex).map_err(|e| {
                    NozyError::InvalidOperation(format!("Failed to decode rk hex: {}", e))
                })?;

                if nullifier.len() == 32
                    && cmx.len() == 32
                    && ephemeral_key.len() == 32
                    && enc_ciphertext.len() >= 52
                    && out_ciphertext.len() == 80
                    && cv.len() == 32
                    && rk.len() == 32
                {
                    let mut nullifier_bytes = [0u8; 32];
                    let mut cmx_bytes = [0u8; 32];
                    let mut ephemeral_key_bytes = [0u8; 32];
                    let mut encrypted_note_bytes = [0u8; 580];
                    let mut enc_ciphertext_bytes = [0u8; 80];
                    let mut cv_bytes = [0u8; 32];
                    let mut rk_bytes = [0u8; 32];

                    nullifier_bytes.copy_from_slice(&nullifier);
                    cmx_bytes.copy_from_slice(&cmx);
                    ephemeral_key_bytes.copy_from_slice(&ephemeral_key);
                    let enc_len = enc_ciphertext.len().min(580);
                    encrypted_note_bytes[..enc_len].copy_from_slice(&enc_ciphertext[..enc_len]);
                    enc_ciphertext_bytes.copy_from_slice(&out_ciphertext);
                    cv_bytes.copy_from_slice(&cv);
                    rk_bytes.copy_from_slice(&rk);

                    let action_data = OrchardActionData {
                        nullifier: nullifier_bytes,
                        cmx: cmx_bytes,
                        ephemeral_key: ephemeral_key_bytes,
                        encrypted_note: encrypted_note_bytes,
                        enc_ciphertext: enc_ciphertext_bytes,
                        cv: cv_bytes,
                        rk: rk_bytes,
                    };

                    actions.push(action_data);
                    scan_verbose!("Parsed action {} successfully", idx);
                } else {
                    scan_verbose!("Skipping action {} with invalid field sizes", idx);
                    scan_verbose!(
                        "    nullifier: {} bytes (expected 32), cmx: {} bytes (expected 32), ephemeral_key: {} bytes (expected 32)",
                        nullifier.len(),
                        cmx.len(),
                        ephemeral_key.len()
                    );
                    scan_verbose!(
                        "    enc_ciphertext: {} bytes (expected >= 52), out_ciphertext: {} bytes (expected 80)",
                        enc_ciphertext.len(),
                        out_ciphertext.len()
                    );
                    scan_verbose!(
                        "    cv: {} bytes (expected 32), rk: {} bytes (expected 32)",
                        cv.len(),
                        rk.len()
                    );
                }
            }
        } else {
            scan_verbose!("No 'actions' array found in shielded action JSON");
        }

        Ok(actions)
    }
}

#[derive(Debug, Clone)]
pub struct OrchardActionData {
    pub nullifier: [u8; 32],
    pub cmx: [u8; 32],
    pub ephemeral_key: [u8; 32],
    pub encrypted_note: [u8; 580],
    pub enc_ciphertext: [u8; 80],
    pub cv: [u8; 32],
    pub rk: [u8; 32],
}

pub async fn scan_real_notes(
    zebra_client: &ZebraClient,
    wallet: &HDWallet,
    start_height: u32,
    end_height: u32,
) -> NozyResult<Vec<SpendableNote>> {
    if scan_log::scan_progress_enabled() {
        println!(
            "Scanning blockchain for Orchard notes from height {} to {}",
            start_height, end_height
        );
    } else {
        tracing::info!(start_height, end_height, "Scanning Orchard notes");
    }

    let mut scanner = NoteScanner::new(wallet, zebra_client.clone());
    let (_, spendable_notes) = scanner
        .scan_notes(Some(start_height), Some(end_height))
        .await?;

    if scan_log::scan_progress_enabled() {
        println!(
            "Note scanning completed. Found {} spendable notes",
            spendable_notes.len()
        );
    } else {
        tracing::info!(
            spendable = spendable_notes.len(),
            "Orchard note scan completed"
        );
    }
    Ok(spendable_notes)
}

#[cfg(test)]
mod scan_parser_tests {
    use super::*;

    fn action_json() -> serde_json::Value {
        serde_json::json!({
            "nullifier": "00".repeat(32),
            "cmx": "11".repeat(32),
            "ephemeralKey": "22".repeat(32),
            "encCiphertext": "33".repeat(580),
            "outCiphertext": "44".repeat(80),
            "cv": "55".repeat(32),
            "rk": "66".repeat(32)
        })
    }

    #[test]
    fn parse_block_data_preserves_ironwood_actions() {
        let block = serde_json::json!({
            "tx": [{
                "txid": "tx-with-ironwood",
                "hex": "",
                "ironwood": { "actions": [action_json()] }
            }]
        });

        let txs = NoteScanner::parse_block_data(&block, 3_500_000).unwrap();

        assert_eq!(txs.len(), 1);
        assert!(txs[0].orchard_actions.is_empty());
        assert_eq!(txs[0].ironwood_actions.len(), 1);
    }

    #[test]
    fn parse_block_data_accepts_ironwood_actions_array_alias() {
        let block = serde_json::json!({
            "tx": [{
                "txid": "tx-with-ironwood-actions",
                "hex": "",
                "ironwoodActions": [action_json()]
            }]
        });

        let txs = NoteScanner::parse_block_data(&block, 3_500_000).unwrap();

        assert_eq!(txs.len(), 1);
        assert!(txs[0].orchard_actions.is_empty());
        assert_eq!(txs[0].ironwood_actions.len(), 1);
    }
}
