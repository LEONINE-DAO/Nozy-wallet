//! Unified wallet note sync: scan → merge → persist `notes.json` → balance.
//!
//! See [`docs/rfcs/WALLET_SYNC_UNIFIED_ARCHITECTURE.md`](../docs/rfcs/WALLET_SYNC_UNIFIED_ARCHITECTURE.md).

use crate::config::{
    load_config, set_last_scan_height, update_business_scan_height, update_last_scan_height,
    update_last_tip_sync_unix, WalletConfig,
};
use crate::error::{NozyError, NozyResult};
use crate::hd_wallet::HDWallet;
use crate::notes::{
    load_wallet_notes, load_wallet_scan_cursor, merge_scanned_notes, record_wallet_scan_cursor,
    save_wallet_notes, wallet_unspent_balance_for_active_account, NoteScanner,
};
use crate::orchard_tx::refresh_cached_witnesses_to_tip;
use crate::send_readiness::{max_serialized_witness_lag_blocks, MAX_SEND_WITNESS_LAG_BLOCKS};
use crate::zebra_integration::ZebraClient;
use serde::{Deserialize, Serialize};

/// Phase of [`sync_wallet_notes`] where a failure occurred (for API integrators).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WalletSyncPhase {
    Connect,
    ResolveRange,
    LoadNotes,
    Scan,
    Persist,
    Checkpoint,
}

impl WalletSyncPhase {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Connect => "connect",
            Self::ResolveRange => "resolve_range",
            Self::LoadNotes => "load_notes",
            Self::Scan => "scan",
            Self::Persist => "persist",
            Self::Checkpoint => "checkpoint",
        }
    }

    fn error_code(self) -> &'static str {
        match self {
            Self::Connect => "SYNC_CONNECT_FAILED",
            Self::ResolveRange => "SYNC_RANGE_FAILED",
            Self::LoadNotes => "SYNC_LOAD_NOTES_FAILED",
            Self::Scan => "SYNC_SCAN_FAILED",
            Self::Persist => "SYNC_PERSIST_FAILED",
            Self::Checkpoint => "SYNC_CHECKPOINT_FAILED",
        }
    }
}

/// Structured sync failure with scan context for HTTP clients.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WalletSyncError {
    pub phase: WalletSyncPhase,
    pub message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub block_height: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub scan_start: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub scan_end: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub chain_tip: Option<u32>,
    /// How the Zebra client reached (or attempted) the node — useful when connect fails.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub connection_mode: Option<String>,
}

impl WalletSyncError {
    pub fn is_zebra_unavailable(&self) -> bool {
        crate::cli_helpers::is_zebra_unavailable_error(&self.message)
    }

    pub fn api_status_code(&self) -> u16 {
        if self.is_zebra_unavailable() {
            503
        } else {
            500
        }
    }

    pub fn api_code(&self) -> &str {
        if self.phase == WalletSyncPhase::Connect {
            crate::cli_helpers::zebra_connect_api_code(&self.message)
        } else if self.is_zebra_unavailable() {
            "ZEBRA_UNAVAILABLE"
        } else {
            self.phase.error_code()
        }
    }

    pub fn to_api_json(&self) -> serde_json::Value {
        serde_json::json!({
            "error": self.message,
            "code": self.api_code(),
            "phase": self.phase.as_str(),
            "connection_mode": self.connection_mode,
            "block_height": self.block_height,
            "scan_start": self.scan_start,
            "scan_end": self.scan_end,
            "chain_tip": self.chain_tip,
        })
    }

    fn with_range(
        phase: WalletSyncPhase,
        source: NozyError,
        block_height: Option<u32>,
        scan_start: Option<u32>,
        scan_end: Option<u32>,
        chain_tip: Option<u32>,
    ) -> Self {
        Self::with_context(
            phase,
            source,
            block_height,
            scan_start,
            scan_end,
            chain_tip,
            None,
        )
    }

    fn with_connect(source: NozyError, connection_mode: &str) -> Self {
        Self::with_context(
            WalletSyncPhase::Connect,
            source,
            None,
            None,
            None,
            None,
            Some(connection_mode.to_string()),
        )
    }

    fn with_context(
        phase: WalletSyncPhase,
        source: NozyError,
        block_height: Option<u32>,
        scan_start: Option<u32>,
        scan_end: Option<u32>,
        chain_tip: Option<u32>,
        connection_mode: Option<String>,
    ) -> Self {
        Self {
            phase,
            message: source.to_string(),
            block_height: block_height.or_else(|| source.scan_block_height()),
            scan_start,
            scan_end,
            chain_tip,
            connection_mode,
        }
    }
}

impl std::fmt::Display for WalletSyncError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.message)
    }
}

impl std::error::Error for WalletSyncError {}

struct SyncRangeContext {
    scan_start: u32,
    scan_end: u32,
    chain_tip: u32,
}

impl SyncRangeContext {
    fn from_range(range: &ScanRange) -> Self {
        Self {
            scan_start: range.scan_start,
            scan_end: range.scan_end,
            chain_tip: range.chain_tip,
        }
    }

    fn scan_fields(&self) -> (Option<u32>, Option<u32>, Option<u32>) {
        (
            Some(self.scan_start),
            Some(self.scan_end),
            Some(self.chain_tip),
        )
    }
}

/// Default Orchard-heavy mainnet scan floor when no `last_scan_height` exists.
pub const MAINNET_DEFAULT_SCAN_START: u32 = 3_050_000;

fn default_first_scan_start(config: &WalletConfig) -> u32 {
    if config.network == "testnet" {
        1
    } else {
        MAINNET_DEFAULT_SCAN_START
    }
}

/// When `notes.json` is empty, scan full history to tip instead of trusting
/// `last_scan_height` (avoids "already synced" with zero balance).
///
/// A scan cursor on the note cache resumes an interrupted backfill. Without that
/// cursor, a tip checkpoint must not skip history: the cache may have been wiped.
pub(crate) fn apply_empty_cache_backfill(
    range: &mut ScanRange,
    config: &WalletConfig,
    options: &WalletSyncOptions,
    notes_before: &[crate::notes::SerializableOrchardNote],
    scanned_through: Option<u32>,
) {
    if !notes_before.is_empty() {
        return;
    }
    // User-scoped windows must not expand; plain `sync --to-tip` with an empty cache still needs
    // a full backfill (otherwise only the incremental tail is scanned and balance stays zero).
    if options.start_height.is_some() || options.end_height.is_some() {
        return;
    }
    let floor = default_first_scan_start(config);
    range.scan_start = match scanned_through {
        Some(cursor) => cursor.saturating_add(1).max(floor),
        None => floor,
    };
    range.scan_end = range.chain_tip;
}

/// Drop a tip checkpoint that the empty cache cannot justify, so the UI shows the real scan.
fn regress_checkpoint_for_empty_backfill(scan_start: u32, config: &WalletConfig) -> NozyResult<()> {
    let floor_checkpoint = scan_start.saturating_sub(1);
    if config
        .last_scan_height
        .is_some_and(|last| last > floor_checkpoint)
    {
        set_last_scan_height(floor_checkpoint)?;
        let _ = crate::wallet_profiles::set_active_profile_scan_height(floor_checkpoint);
    }
    record_wallet_scan_cursor(floor_checkpoint)?;
    Ok(())
}

/// Highest known height from cached notes (discovery block or witness tip).
pub fn notes_cache_checkpoint_height(
    notes: &[crate::notes::SerializableOrchardNote],
) -> Option<u32> {
    notes
        .iter()
        .map(|n| {
            n.block_height
                .max(n.orchard_witness_tip_height.unwrap_or(0))
                .max(n.ironwood_witness_tip_height.unwrap_or(0))
        })
        .max()
}

fn note_has_pool_witness(note: &crate::notes::SerializableOrchardNote) -> bool {
    // Tip height alone means a prior witness catch-up completed; empty hex is still
    // "progress" for resume-from-cache (hex may be rebuilt on refresh).
    note.witness_tip_height_for_pool().is_some_and(|h| h > 0)
        || note
            .witness_hex_for_pool()
            .is_some_and(|hex| !hex.is_empty())
}

/// Earliest unspent note that still needs a pool witness rebuilt via RPC scan.
pub(crate) fn unwitnessed_unspent_floor(
    notes: &[crate::notes::SerializableOrchardNote],
) -> Option<u32> {
    notes
        .iter()
        .filter(|n| !n.spent && !note_has_pool_witness(n))
        .map(|n| n.block_height)
        .min()
}

/// When notes exist but `last_scan_height` is missing, resume after the note cache
/// instead of re-scanning from the network default floor (testnet height 1).
///
/// Unspent notes without a persisted pool witness must be rescanned from their
/// discovery height — witness refresh cannot bootstrap from an empty hex blob.
pub(crate) fn apply_cached_notes_resume(
    range: &mut ScanRange,
    config: &WalletConfig,
    options: &WalletSyncOptions,
    notes_before: &[crate::notes::SerializableOrchardNote],
) {
    if options.start_height.is_some() || notes_before.is_empty() {
        return;
    }

    if let Some(floor) = unwitnessed_unspent_floor(notes_before) {
        // Near-tip catch-up must not rewind below last_scan: that turns a few hundred
        // leftover blocks into a scan_notes call that does not persist until it finishes.
        if let Some(last) = config.last_scan_height {
            let resume = last.saturating_add(1);
            if range.scan_start < resume {
                range.scan_start = resume;
            }
            if options.end_height.is_none() {
                set_open_ended_scan_end(range, options);
            }
            return;
        }
        if floor < range.scan_start {
            range.scan_start = floor;
        }
        // Bound each round so witness rebuild can persist progress and the UI can update.
        // A tip sync (API / `--to-tip`) must still reach the chain tip so a payment
        // that confirmed past the old 1,000-block window is visible.
        if options.end_height.is_none() {
            if floor < range.scan_start {
                range.scan_start = floor;
            }
            set_open_ended_scan_end(range, options);
        }
        return;
    }

    if config.last_scan_height.is_some() {
        return;
    }
    let Some(checkpoint) = notes_cache_checkpoint_height(notes_before) else {
        return;
    };
    let resume = checkpoint.saturating_add(1);
    if resume > range.scan_start {
        range.scan_start = resume;
    }
    if options.end_height.is_none() {
        set_open_ended_scan_end(range, options);
    }
}

fn set_open_ended_scan_end(range: &mut ScanRange, options: &WalletSyncOptions) {
    if options.scan_to_tip {
        range.scan_end = range.chain_tip;
        return;
    }
    let batch = options.incremental_batch.max(1);
    range.scan_end = range.scan_start.saturating_add(batch).min(range.chain_tip);
}

/// Plain incremental sync stays on [`WalletSyncOptions::incremental_batch`] blocks.
/// `scan_to_tip` is left at the chain tip so one API sync can see a new payment.
pub(crate) fn apply_incremental_batch_cap(range: &mut ScanRange, options: &WalletSyncOptions) {
    if options.scan_to_tip || range.scan_start > range.scan_end {
        return;
    }
    let batch = options.incremental_batch.max(1);
    let capped = range.scan_start.saturating_add(batch).min(range.chain_tip);
    if range.scan_end > capped {
        range.scan_end = capped;
    }
}

/// Nym baseline hygiene (V3): rewind auto-resume starts with overlap + checkpoint snap.
///
/// Skipped when the operator set an explicit `--start-height` (deterministic debug windows)
/// or an explicit `end_height` (bounded desktop/API incremental chunk).
pub(crate) fn apply_start_height_obfuscation(
    range: &mut ScanRange,
    config: &WalletConfig,
    options: &WalletSyncOptions,
) {
    if options.start_height.is_some()
        || options.end_height.is_some()
        || config.last_scan_height.is_some()
    {
        return;
    }
    if range.scan_start > range.scan_end {
        return;
    }
    let floor = default_first_scan_start(config);
    let mut rng = rand::thread_rng();
    let Some(obf) = crate::ironwood::baseline_hygiene::maybe_obfuscate_scan_start(
        range.scan_start,
        floor,
        &config.baseline_hygiene,
        &mut rng,
    ) else {
        return;
    };
    if obf.obfuscated_start >= range.scan_start {
        return;
    }
    tracing::info!(
        true_start = obf.true_start,
        obfuscated_start = obf.obfuscated_start,
        overlap_blocks = obf.overlap_blocks,
        "baseline hygiene: obfuscated sync start height"
    );
    range.scan_start = obf.obfuscated_start;
}

/// Forward-only bounds for explicit incremental chunks (`end_height` set).
pub(crate) fn clamp_incremental_chunk_range(
    range: &mut ScanRange,
    config: &WalletConfig,
    options: &WalletSyncOptions,
) {
    if options.end_height.is_none() {
        return;
    }
    if let Some(last) = config.last_scan_height {
        let forward_start = last.saturating_add(1);
        if range.scan_start < forward_start {
            range.scan_start = forward_start;
        }
    }
    if let Some(end) = options.end_height {
        range.scan_end = end.max(range.scan_start).min(range.chain_tip);
    }
}

fn record_tip_sync_if_caught_up(scan_end: u32, chain_tip: u32) {
    if scan_end < chain_tip {
        return;
    }
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    if let Err(e) = update_last_tip_sync_unix(now) {
        tracing::warn!(error = %e, "failed to persist last_tip_sync_unix");
    }
}

/// Default incremental scan window when not scanning to tip.
pub const DEFAULT_INCREMENTAL_BATCH: u32 = 1_000;

#[derive(Debug, Clone)]
pub struct WalletSyncOptions {
    pub start_height: Option<u32>,
    pub end_height: Option<u32>,
    /// Scan through chain tip when `end_height` is unset (CLI `--to-tip`).
    pub scan_to_tip: bool,
    /// Max blocks per incremental sync when not scanning to tip.
    pub incremental_batch: u32,
    pub zebra_url: Option<String>,
}

impl Default for WalletSyncOptions {
    fn default() -> Self {
        Self {
            start_height: None,
            end_height: None,
            scan_to_tip: false,
            incremental_batch: DEFAULT_INCREMENTAL_BATCH,
            zebra_url: None,
        }
    }
}

impl WalletSyncOptions {
    /// API-server style: incremental chunk from `last_scan_height + 1`.
    pub fn api_default() -> Self {
        Self::default()
    }

    /// CLI `--to-tip`.
    pub fn to_tip() -> Self {
        Self {
            scan_to_tip: true,
            ..Self::default()
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScanRange {
    pub scan_start: u32,
    pub scan_end: u32,
    pub chain_tip: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WalletSyncResult {
    pub balance_zatoshis: u64,
    pub unspent_notes: usize,
    pub total_notes: usize,
    pub new_notes_in_scan: usize,
    pub scan_start: u32,
    pub scan_end: u32,
    pub chain_tip: u32,
    pub blocks_scanned: u32,
    pub last_scan_height: u32,
    /// True when the wallet is already caught up to chain tip (no blocks scanned).
    pub already_synced: bool,
}

/// Resolve inclusive scan bounds from config + options (no network I/O).
pub fn resolve_scan_range(
    config: &WalletConfig,
    options: &WalletSyncOptions,
    chain_tip: u32,
) -> Result<ScanRange, NozyError> {
    let effective_start = options
        .start_height
        .or_else(|| config.last_scan_height.map(|h| h.saturating_add(1)));

    let scan_start = effective_start.unwrap_or_else(|| default_first_scan_start(config));

    let batch = options.incremental_batch.max(1);
    let requested_end = if let Some(end) = options.end_height {
        end.max(scan_start)
    } else if options.scan_to_tip || options.start_height.is_some() {
        chain_tip
    } else {
        scan_start.saturating_add(batch)
    };

    let scan_end = requested_end.min(chain_tip);

    Ok(ScanRange {
        scan_start,
        scan_end,
        chain_tip,
    })
}

/// Scan Orchard notes over RPC, merge into cached `notes.json`, update `last_scan_height`.
pub async fn sync_wallet_notes(
    wallet: &HDWallet,
    options: WalletSyncOptions,
) -> Result<WalletSyncResult, WalletSyncError> {
    let config = load_config();
    let zebra_client = ZebraClient::from_config_with_url(&config, options.zebra_url.as_deref());
    let connection_mode = zebra_client.connection_mode().as_str();
    let chain_tip = zebra_client
        .get_block_count()
        .await
        .map_err(|e| WalletSyncError::with_connect(e, connection_mode))?;
    let mut range = resolve_scan_range(&config, &options, chain_tip).map_err(|e| {
        WalletSyncError::with_range(
            WalletSyncPhase::ResolveRange,
            e,
            None,
            None,
            None,
            Some(chain_tip),
        )
    })?;

    let mut notes_before = load_wallet_notes().map_err(|e| {
        WalletSyncError::with_range(
            WalletSyncPhase::LoadNotes,
            e,
            None,
            None,
            None,
            Some(chain_tip),
        )
    })?;
    // A fork reset leaves cached notes whose creating tx is not in the best chain.
    // Those notes have no witness and are not a scan gap. Drop them before witness
    // work so sync can finish and the balance matches this chain.
    let absent = absent_note_txids(&zebra_client, &notes_before).await;
    let removed = remove_notes_with_txids(&mut notes_before, &absent);
    if removed > 0 {
        tracing::info!(
            removed,
            "dropped notes whose transactions are not in the active chain"
        );
        save_wallet_notes(&notes_before).map_err(|e| {
            WalletSyncError::with_range(
                WalletSyncPhase::Persist,
                e,
                None,
                None,
                None,
                Some(chain_tip),
            )
        })?;
    }
    // An emptied cache after a chain reset is not a first scan. Backfill would
    // walk from the default start height to tip.
    let scanned_through = load_wallet_scan_cursor().unwrap_or(None);
    if removed == 0 {
        apply_empty_cache_backfill(
            &mut range,
            &config,
            &options,
            &notes_before,
            scanned_through,
        );
        if notes_before.is_empty()
            && options.start_height.is_none()
            && options.end_height.is_none()
            && range.scan_start <= range.scan_end
        {
            regress_checkpoint_for_empty_backfill(range.scan_start, &config).map_err(|e| {
                WalletSyncError::with_range(
                    WalletSyncPhase::Checkpoint,
                    e,
                    None,
                    Some(range.scan_start),
                    Some(range.scan_end),
                    Some(chain_tip),
                )
            })?;
        }
    }
    apply_cached_notes_resume(&mut range, &config, &options, &notes_before);
    apply_start_height_obfuscation(&mut range, &config, &options);
    clamp_incremental_chunk_range(&mut range, &config, &options);

    apply_incremental_batch_cap(&mut range, &options);

    let ctx = SyncRangeContext::from_range(&range);
    let (scan_start, scan_end, chain_tip_opt) = ctx.scan_fields();
    let total_before = notes_before.len();

    // Block scan caught up but Orchard witnesses may still lag — refresh witnesses to tip.
    if range.scan_start > range.scan_end {
        let notes_before = catch_up_business_account(wallet, &zebra_client, notes_before).await?;
        return finish_caught_up_sync(wallet, &zebra_client, notes_before, &range, &config, 0)
            .await;
    }

    let notes_path = crate::paths::get_wallet_data_dir().join("notes.json");
    let mut note_scanner = if notes_path.exists() {
        NoteScanner::with_index_file(wallet, zebra_client.clone(), &notes_path).map_err(|e| {
            WalletSyncError::with_range(
                WalletSyncPhase::LoadNotes,
                e,
                None,
                scan_start,
                scan_end,
                chain_tip_opt,
            )
        })?
    } else {
        NoteScanner::new(wallet, zebra_client.clone())
    };
    let (scan_result, _spendable) = note_scanner
        .scan_notes(Some(range.scan_start), Some(range.scan_end))
        .await
        .map_err(|e| {
            WalletSyncError::with_range(
                WalletSyncPhase::Scan,
                e,
                None,
                scan_start,
                scan_end,
                chain_tip_opt,
            )
        })?;
    let mut cached_notes = notes_before;
    merge_scanned_notes(&mut cached_notes, &scan_result.notes);
    let missing_nfs =
        crate::notes::missing_scanned_nullifiers_after_merge(&cached_notes, &scan_result.notes);
    if !missing_nfs.is_empty() {
        return Err(WalletSyncError::with_range(
            WalletSyncPhase::Persist,
            NozyError::Storage(format!(
                "sync merge dropped {} scanned note nullifier(s); refusing to persist a \
                 under-counted cache (ZIP 318 equal-value twins must all be kept). \
                 Re-run with a current nozy binary: `nozy sync --start-height {} --to-tip`.",
                missing_nfs.len(),
                range.scan_start
            )),
            None,
            scan_start,
            scan_end,
            chain_tip_opt,
        ));
    }
    if cached_notes.is_empty() && total_before > 0 {
        return Err(WalletSyncError::with_range(
            WalletSyncPhase::Persist,
            NozyError::Storage(
                "sync would overwrite a non-empty note cache with zero notes; refusing to persist. \
                 Re-run with `nozy sync --start-height 3050000 --to-tip` to rebuild the cache."
                    .to_string(),
            ),
            None,
            scan_start,
            scan_end,
            chain_tip_opt,
        ));
    }
    let incremental_chunk =
        options.end_height.is_some() || (!options.scan_to_tip && range.scan_end < range.chain_tip);
    if incremental_chunk {
        update_last_scan_height(range.scan_end).map_err(|e| {
            WalletSyncError::with_range(
                WalletSyncPhase::Checkpoint,
                e,
                None,
                scan_start,
                scan_end,
                chain_tip_opt,
            )
        })?;
    }
    if range.scan_end >= range.chain_tip {
        bootstrap_missing_orchard_witness_hex(wallet, &zebra_client, &mut cached_notes).await;
    }
    let witness_target = if incremental_chunk {
        range.scan_end.min(witness_catchup_target_height(
            &cached_notes,
            range.chain_tip,
        ))
    } else {
        range.scan_end
    };
    refresh_and_persist_witnesses(&zebra_client, &mut cached_notes, witness_target)
        .await
        .map_err(|e| {
            WalletSyncError::with_range(
                WalletSyncPhase::Scan,
                e,
                None,
                scan_start,
                scan_end,
                chain_tip_opt,
            )
        })?;

    match crate::received_memo::backfill_unresolved_memos(wallet, &zebra_client, &mut cached_notes)
        .await
    {
        Ok(n) if n > 0 => {
            tracing::info!(memos = n, "filled shielded memos from full transactions");
        }
        Ok(_) => {}
        Err(e) => tracing::warn!(error = %e, "received memo backfill failed"),
    }

    save_wallet_notes(&cached_notes).map_err(|e| {
        WalletSyncError::with_range(
            WalletSyncPhase::Persist,
            e,
            None,
            scan_start,
            scan_end,
            chain_tip_opt,
        )
    })?;

    update_last_scan_height(range.scan_end).map_err(|e| {
        WalletSyncError::with_range(
            WalletSyncPhase::Checkpoint,
            e,
            None,
            scan_start,
            scan_end,
            chain_tip_opt,
        )
    })?;
    record_wallet_scan_cursor(range.scan_end).map_err(|e| {
        WalletSyncError::with_range(
            WalletSyncPhase::Checkpoint,
            e,
            None,
            scan_start,
            scan_end,
            chain_tip_opt,
        )
    })?;
    let checkpoint = load_config().last_scan_height.unwrap_or(range.scan_end);
    let _ = crate::wallet_profiles::touch_active_profile_scan_height(checkpoint);
    record_tip_sync_if_caught_up(checkpoint, range.chain_tip);
    note_business_scan_progress(range.scan_start, range.scan_end, &load_config());
    cached_notes = catch_up_business_account(wallet, &zebra_client, cached_notes).await?;

    let new_notes_in_scan = cached_notes.len().saturating_sub(total_before);
    let blocks_scanned = range
        .scan_end
        .saturating_sub(range.scan_start)
        .saturating_add(1);

    cached_notes = reload_wallet_notes()?;
    match_merchant_invoices(&cached_notes);

    let balance_zatoshis = wallet_unspent_balance_for_active_account(&cached_notes);
    let unspent_notes = cached_notes
        .iter()
        .filter(|n| !n.spent && n.account == load_config().active_orchard_account())
        .count();

    Ok(WalletSyncResult {
        balance_zatoshis,
        unspent_notes,
        total_notes: cached_notes.len(),
        new_notes_in_scan,
        scan_start: range.scan_start,
        scan_end: range.scan_end,
        chain_tip: range.chain_tip,
        blocks_scanned,
        last_scan_height: checkpoint,
        already_synced: false,
    })
}

async fn refresh_and_persist_witnesses(
    zebra_client: &ZebraClient,
    notes: &mut [crate::notes::SerializableOrchardNote],
    target_height: u32,
) -> NozyResult<u32> {
    let orchard_refreshed =
        refresh_cached_witnesses_to_tip(zebra_client, notes, target_height).await?;
    let ironwood_refreshed = crate::ironwood_tx::refresh_ironwood_cached_witnesses_to_tip(
        zebra_client,
        notes,
        target_height,
    )
    .await?;
    Ok(orchard_refreshed + ironwood_refreshed)
}

/// Target height for witness catch-up when RPC scan is already at tip.
///
/// Large witness lag is advanced in [`DEFAULT_INCREMENTAL_BATCH`] chunks so API sync
/// calls stay bounded instead of fetching thousands of blocks in one request.
fn witness_catchup_target_height(
    notes: &[crate::notes::SerializableOrchardNote],
    chain_tip: u32,
) -> u32 {
    let lag = max_serialized_witness_lag_blocks(notes, chain_tip);
    if lag == 0 {
        return chain_tip;
    }
    let batch = DEFAULT_INCREMENTAL_BATCH.max(1);
    if lag <= batch {
        return chain_tip;
    }
    let min_stored = notes
        .iter()
        .filter(|n| !n.spent && n.witness_hex_for_pool().is_some_and(|h| !h.is_empty()))
        .map(|n| n.witness_tip_height_for_pool().unwrap_or(0))
        .min()
        .unwrap_or(0);
    min_stored.saturating_add(batch).min(chain_tip)
}

const WITNESS_BOOTSTRAP_HEIGHTS_PER_ROUND: usize = 8;

/// Next historical chunk for business account 1, newest blocks first.
///
/// `business_scan_height` is the lowest height already covered. `None` starts at the
/// most recent window under `last_scan_height`, so a payment from the last few
/// thousand blocks shows up before the rest of history is rescanned.
pub fn business_catchup_chunk(
    business_scan_height: Option<u32>,
    last_scan_height: Option<u32>,
    network: &str,
) -> Option<(u32, u32)> {
    let target = last_scan_height?;
    let floor = if network == "testnet" {
        1
    } else {
        MAINNET_DEFAULT_SCAN_START
    };
    if target < floor {
        return None;
    }
    let batch = DEFAULT_INCREMENTAL_BATCH.max(1);
    match business_scan_height {
        Some(low) if low <= floor => None,
        Some(low) => {
            let end = low.saturating_sub(1);
            if end < floor {
                return None;
            }
            let start = end.saturating_sub(batch.saturating_sub(1)).max(floor);
            Some((start, end))
        }
        None => {
            let start = target.saturating_sub(batch.saturating_sub(1)).max(floor);
            Some((start, target))
        }
    }
}

fn note_business_scan_progress(scan_start: u32, _scan_end: u32, config: &WalletConfig) {
    let floor = default_first_scan_start(config);
    if scan_start <= floor {
        let _ = update_business_scan_height(floor);
    }
}

async fn catch_up_business_account(
    wallet: &HDWallet,
    zebra_client: &ZebraClient,
    notes_before: Vec<crate::notes::SerializableOrchardNote>,
) -> Result<Vec<crate::notes::SerializableOrchardNote>, WalletSyncError> {
    let config = load_config();
    let Some((start, end)) = business_catchup_chunk(
        config.business_scan_height,
        config.last_scan_height,
        &config.network,
    ) else {
        return Ok(notes_before);
    };

    let notes_path = crate::paths::get_wallet_data_dir().join("notes.json");
    let mut note_scanner = if notes_path.exists() {
        NoteScanner::with_index_file(wallet, zebra_client.clone(), &notes_path).map_err(|e| {
            WalletSyncError::with_range(
                WalletSyncPhase::LoadNotes,
                e,
                None,
                Some(start),
                Some(end),
                config.last_scan_height,
            )
        })?
    } else {
        NoteScanner::new(wallet, zebra_client.clone())
    };
    let (scan_result, _) = note_scanner
        .scan_notes(Some(start), Some(end))
        .await
        .map_err(|e| {
            WalletSyncError::with_range(
                WalletSyncPhase::Scan,
                e,
                None,
                Some(start),
                Some(end),
                config.last_scan_height,
            )
        })?;
    let mut cached_notes = notes_before;
    merge_scanned_notes(&mut cached_notes, &scan_result.notes);
    save_wallet_notes(&cached_notes).map_err(|e| {
        WalletSyncError::with_range(
            WalletSyncPhase::Persist,
            e,
            None,
            Some(start),
            Some(end),
            config.last_scan_height,
        )
    })?;
    update_business_scan_height(start).map_err(|e| {
        WalletSyncError::with_range(
            WalletSyncPhase::Checkpoint,
            e,
            None,
            Some(start),
            Some(end),
            config.last_scan_height,
        )
    })?;
    match_merchant_invoices(&cached_notes);
    tracing::info!(
        scan_start = start,
        scan_end = end,
        "scanned business account history"
    );
    Ok(cached_notes)
}

fn match_merchant_invoices(notes: &[crate::notes::SerializableOrchardNote]) {
    match crate::merchant_invoices::match_notes_after_sync(notes) {
        Ok(n) if n > 0 => tracing::info!(matched = n, "matched open merchant invoices"),
        Ok(_) => {}
        Err(e) => tracing::warn!(error = %e, "merchant invoice match failed"),
    }
    match crate::gift_cards::match_notes_after_sync(notes) {
        Ok(n) if n > 0 => tracing::info!(matched = n, "matched funded gift cards"),
        Ok(_) => {}
        Err(e) => tracing::warn!(error = %e, "gift card match failed"),
    }
}

fn pool_witness_hex_missing(note: &crate::notes::SerializableOrchardNote) -> bool {
    !note.spent && note.witness_hex_for_pool().is_none_or(|h| h.is_empty())
}

/// Txids of unspent notes that have no witness and are not in the active chain.
///
/// A transport error leaves the note in place. Only an explicit miss (`code -5`) drops it.
async fn absent_note_txids(
    zebra: &ZebraClient,
    notes: &[crate::notes::SerializableOrchardNote],
) -> std::collections::HashSet<String> {
    let mut seen = std::collections::HashSet::new();
    let mut absent = std::collections::HashSet::new();
    for note in notes.iter().filter(|n| pool_witness_hex_missing(n)) {
        if note.txid.is_empty() || !seen.insert(note.txid.clone()) {
            continue;
        }
        match zebra.transaction_in_active_chain(&note.txid).await {
            Ok(false) => {
                absent.insert(note.txid.clone());
            }
            Ok(true) => {}
            Err(e) => {
                tracing::warn!(
                    error = %e,
                    txid = %note.txid,
                    "left note in cache; chain membership check failed"
                );
            }
        }
    }
    absent
}

/// Remove notes created by `absent_txids`. Returns how many rows were removed.
fn remove_notes_with_txids(
    notes: &mut Vec<crate::notes::SerializableOrchardNote>,
    absent_txids: &std::collections::HashSet<String>,
) -> usize {
    if absent_txids.is_empty() {
        return 0;
    }
    let before = notes.len();
    notes.retain(|n| n.txid.is_empty() || !absent_txids.contains(&n.txid));
    before - notes.len()
}

/// Rebuild pool witness hex for unspent notes that were scanned without tracking.
async fn bootstrap_missing_orchard_witness_hex(
    wallet: &HDWallet,
    zebra_client: &ZebraClient,
    notes: &mut Vec<crate::notes::SerializableOrchardNote>,
) {
    let mut heights: Vec<u32> = notes
        .iter()
        .filter(|n| pool_witness_hex_missing(n))
        .map(|n| n.block_height)
        .collect();
    heights.sort_unstable();
    heights.dedup();
    heights.truncate(WITNESS_BOOTSTRAP_HEIGHTS_PER_ROUND);
    if heights.is_empty() {
        return;
    }
    let missing_before = notes.iter().filter(|n| pool_witness_hex_missing(n)).count();
    let mut scanner = NoteScanner::new(wallet, zebra_client.clone());
    for h in &heights {
        if let Ok((scan_result, _)) = scanner.scan_notes(Some(*h), Some(*h)).await {
            merge_scanned_notes(notes, &scan_result.notes);
        }
    }
    let missing_after = notes.iter().filter(|n| pool_witness_hex_missing(n)).count();
    if missing_after < missing_before {
        let _ = save_wallet_notes(notes);
    }
}

/// When RPC scan is caught up, advance Orchard witnesses on cached notes and report send readiness.
async fn finish_caught_up_sync(
    wallet: &HDWallet,
    zebra_client: &ZebraClient,
    notes_before: Vec<crate::notes::SerializableOrchardNote>,
    range: &ScanRange,
    config: &WalletConfig,
    blocks_scanned: u32,
) -> Result<WalletSyncResult, WalletSyncError> {
    let witness_lag_before = max_serialized_witness_lag_blocks(&notes_before, range.chain_tip);
    let mut notes_mut = notes_before;
    let missing_before = notes_mut
        .iter()
        .filter(|n| pool_witness_hex_missing(n))
        .count();
    bootstrap_missing_orchard_witness_hex(wallet, zebra_client, &mut notes_mut).await;
    // Discovery rebuild was tried here and rejected: logs showed
    // "Ironwood witness rebuild left 2 note(s) without a matching treestate root"
    // on every caught-up sync, and the desktop process stayed CPU-bound until the window blanked.
    let missing_after = notes_mut
        .iter()
        .filter(|n| pool_witness_hex_missing(n))
        .count();
    if witness_lag_before > 0 || missing_after < missing_before {
        let witness_target = witness_catchup_target_height(&notes_mut, range.chain_tip);
        refresh_and_persist_witnesses(zebra_client, &mut notes_mut, witness_target)
            .await
            .map_err(|e| {
                WalletSyncError::with_range(
                    WalletSyncPhase::Scan,
                    e,
                    None,
                    None,
                    None,
                    Some(range.chain_tip),
                )
            })?;
        save_wallet_notes(&notes_mut).map_err(|e| {
            WalletSyncError::with_range(
                WalletSyncPhase::Persist,
                e,
                None,
                None,
                None,
                Some(range.chain_tip),
            )
        })?;
    }

    let memos_filled =
        match crate::received_memo::backfill_unresolved_memos(wallet, zebra_client, &mut notes_mut)
            .await
        {
            Ok(n) => n,
            Err(e) => {
                tracing::warn!(error = %e, "received memo backfill failed");
                0
            }
        };
    if memos_filled > 0 {
        tracing::info!(
            memos = memos_filled,
            "filled shielded memos from full transactions"
        );
        save_wallet_notes(&notes_mut).map_err(|e| {
            WalletSyncError::with_range(
                WalletSyncPhase::Persist,
                e,
                None,
                None,
                None,
                Some(range.chain_tip),
            )
        })?;
    }

    let notes_after_repair = reload_wallet_notes()?;
    match_merchant_invoices(&notes_after_repair);
    // When notes exist but config never recorded a scan height (common after
    // profile/network switches), persist a checkpoint so UI progress is not stuck at 0%.
    let last_scan_height = if let Some(h) = config.last_scan_height {
        h
    } else {
        let checkpoint = notes_cache_checkpoint_height(&notes_after_repair)
            .unwrap_or(range.chain_tip)
            .min(range.chain_tip);
        let _ = update_last_scan_height(checkpoint);
        let _ = crate::wallet_profiles::touch_active_profile_scan_height(checkpoint);
        checkpoint
    };
    let witness_lag_after = max_serialized_witness_lag_blocks(&notes_after_repair, range.chain_tip);
    let scan_caught_up = last_scan_height >= range.chain_tip;
    let already_synced = scan_caught_up && witness_lag_after <= MAX_SEND_WITNESS_LAG_BLOCKS;
    if scan_caught_up {
        record_tip_sync_if_caught_up(last_scan_height, range.chain_tip);
    }

    Ok(WalletSyncResult {
        balance_zatoshis: wallet_unspent_balance_for_active_account(&notes_after_repair),
        unspent_notes: notes_after_repair
            .iter()
            .filter(|n| !n.spent && n.account == load_config().active_orchard_account())
            .count(),
        total_notes: notes_after_repair.len(),
        new_notes_in_scan: 0,
        scan_start: range.scan_start,
        scan_end: range.scan_end,
        chain_tip: range.chain_tip,
        blocks_scanned,
        last_scan_height,
        already_synced,
    })
}

fn reload_wallet_notes() -> Result<Vec<crate::notes::SerializableOrchardNote>, WalletSyncError> {
    load_wallet_notes().map_err(|e| {
        WalletSyncError::with_range(WalletSyncPhase::LoadNotes, e, None, None, None, None)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::WalletConfig;

    fn test_config(last_scan: Option<u32>, network: &str) -> WalletConfig {
        WalletConfig {
            last_scan_height: last_scan,
            network: network.to_string(),
            ..WalletConfig::default()
        }
    }

    #[test]
    fn business_catchup_starts_at_recent_blocks_when_never_scanned() {
        let chunk = business_catchup_chunk(None, Some(3_052_500), "mainnet");
        assert_eq!(chunk, Some((3_051_501, 3_052_500)));
    }

    #[test]
    fn business_catchup_walks_backward() {
        let chunk = business_catchup_chunk(Some(3_051_501), Some(3_052_500), "mainnet");
        assert_eq!(chunk, Some((3_050_501, 3_051_500)));
    }

    #[test]
    fn business_catchup_stops_when_caught_up() {
        assert_eq!(
            business_catchup_chunk(Some(3_050_000), Some(3_052_500), "mainnet"),
            None
        );
    }

    #[test]
    fn incremental_caps_at_batch_size() {
        let config = test_config(Some(3_050_000), "mainnet");
        let opts = WalletSyncOptions::default();
        let range = resolve_scan_range(&config, &opts, 3_060_000).unwrap();
        assert_eq!(range.scan_start, 3_050_001);
        assert_eq!(range.scan_end, 3_051_001);
    }

    #[test]
    fn incremental_respects_chain_tip() {
        let config = test_config(Some(3_050_000), "mainnet");
        let opts = WalletSyncOptions::default();
        let range = resolve_scan_range(&config, &opts, 3_050_500).unwrap();
        assert_eq!(range.scan_end, 3_050_500);
    }

    #[test]
    fn scan_to_tip_reaches_chain_tip() {
        let config = test_config(Some(3_050_000), "mainnet");
        let opts = WalletSyncOptions::to_tip();
        let range = resolve_scan_range(&config, &opts, 3_060_000).unwrap();
        assert_eq!(range.scan_end, 3_060_000);
    }

    #[test]
    fn scan_to_tip_is_not_cut_to_one_thousand_blocks() {
        let config = test_config(Some(3_500_000), "mainnet");
        let opts = WalletSyncOptions::to_tip();
        let mut range = resolve_scan_range(&config, &opts, 3_510_000).unwrap();
        assert_eq!(range.scan_start, 3_500_001);
        apply_incremental_batch_cap(&mut range, &opts);
        assert_eq!(range.scan_end, 3_510_000);
    }

    #[test]
    fn plain_sync_stays_on_the_thousand_block_window() {
        let config = test_config(Some(3_500_000), "mainnet");
        let opts = WalletSyncOptions::default();
        let mut range = resolve_scan_range(&config, &opts, 3_510_000).unwrap();
        apply_incremental_batch_cap(&mut range, &opts);
        assert_eq!(range.scan_end, 3_501_001);
    }

    #[test]
    fn already_at_tip_yields_empty_scan_range() {
        let config = test_config(Some(3_100_000), "mainnet");
        let opts = WalletSyncOptions::default();
        let range = resolve_scan_range(&config, &opts, 3_050_000).unwrap();
        assert!(range.scan_start > range.scan_end);
    }

    #[test]
    fn scan_error_includes_block_height_in_api_json() {
        let err = WalletSyncError::with_range(
            WalletSyncPhase::Scan,
            NozyError::ScanAtBlock {
                height: 3_050_123,
                detail: "witness append failed".to_string(),
            },
            None,
            Some(3_050_000),
            Some(3_051_000),
            Some(3_060_000),
        );
        let json = err.to_api_json();
        assert_eq!(json["phase"], "scan");
        assert_eq!(json["block_height"], 3_050_123);
        assert_eq!(json["code"], "SYNC_SCAN_FAILED");
        assert_eq!(json["scan_start"], 3_050_000);
    }

    #[test]
    fn witness_catchup_batches_large_lag() {
        use crate::notes::SerializableOrchardNote;

        let notes = vec![SerializableOrchardNote {
            note_bytes: vec![1],
            value: 250_000,
            address_bytes: vec![0; 43],
            block_height: 3_379_050,
            nullifier_bytes: vec![2; 32],
            txid: "abc".to_string(),
            spent: false,
            memo: vec![],
            orchard_incremental_witness_hex: Some("ab".to_string()),
            orchard_witness_tip_height: Some(3_379_050),
            ironwood_incremental_witness_hex: None,
            ironwood_witness_tip_height: None,
            rho_bytes: None,
            rseed_bytes: None,
            spent_in_txid: None,
            pool: crate::shielded_pool::ShieldedPool::Orchard,
            account: 0,
        }];
        let chain_tip = 3_389_822;
        let target = witness_catchup_target_height(&notes, chain_tip);
        assert_eq!(target, 3_379_050 + DEFAULT_INCREMENTAL_BATCH);
        assert!(target < chain_tip);
    }

    #[test]
    fn absent_txids_drop_only_those_notes() {
        use std::collections::HashSet;

        let mut notes = vec![
            sample_note("gone", false),
            sample_note("gone", false),
            sample_note("kept", false),
            sample_note("spent-row", true),
        ];
        notes[3].txid = "gone".to_string();
        let absent: HashSet<String> = HashSet::from(["gone".to_string()]);
        assert_eq!(remove_notes_with_txids(&mut notes, &absent), 3);
        assert_eq!(notes.len(), 1);
        assert_eq!(notes[0].txid, "kept");
    }

    fn sample_note(txid: &str, spent: bool) -> crate::notes::SerializableOrchardNote {
        use crate::notes::SerializableOrchardNote;
        SerializableOrchardNote {
            note_bytes: vec![1],
            value: 1,
            address_bytes: vec![0; 43],
            block_height: 1,
            nullifier_bytes: vec![2; 32],
            txid: txid.to_string(),
            spent,
            memo: vec![],
            orchard_incremental_witness_hex: None,
            orchard_witness_tip_height: None,
            ironwood_incremental_witness_hex: None,
            ironwood_witness_tip_height: None,
            rho_bytes: None,
            rseed_bytes: None,
            spent_in_txid: None,
            pool: crate::shielded_pool::ShieldedPool::Ironwood,
            account: 0,
        }
    }

    #[test]
    fn witness_catchup_reaches_tip_when_lag_within_batch() {
        use crate::notes::SerializableOrchardNote;

        let notes = vec![SerializableOrchardNote {
            note_bytes: vec![1],
            value: 250_000,
            address_bytes: vec![0; 43],
            block_height: 3_389_500,
            nullifier_bytes: vec![2; 32],
            txid: "abc".to_string(),
            spent: false,
            memo: vec![],
            orchard_incremental_witness_hex: Some("ab".to_string()),
            orchard_witness_tip_height: Some(3_389_500),
            ironwood_incremental_witness_hex: None,
            ironwood_witness_tip_height: None,
            rho_bytes: None,
            rseed_bytes: None,
            spent_in_txid: None,
            pool: crate::shielded_pool::ShieldedPool::Orchard,
            account: 0,
        }];
        let chain_tip = 3_389_822;
        assert_eq!(witness_catchup_target_height(&notes, chain_tip), chain_tip);
    }

    #[test]
    fn empty_cache_backfills_when_checkpoint_at_tip() {
        let config = test_config(Some(3_380_000), "mainnet");
        let opts = WalletSyncOptions::default();
        let mut range = resolve_scan_range(&config, &opts, 3_380_000).unwrap();
        assert!(range.scan_start > range.scan_end);
        apply_empty_cache_backfill(&mut range, &config, &opts, &[], None);
        assert_eq!(range.scan_start, MAINNET_DEFAULT_SCAN_START);
        assert_eq!(range.scan_end, 3_380_000);
    }

    #[test]
    fn empty_cache_to_tip_backfills_from_mainnet_default() {
        let config = test_config(Some(3_380_000), "mainnet");
        let opts = WalletSyncOptions::to_tip();
        let mut range = resolve_scan_range(&config, &opts, 3_380_000).unwrap();
        assert_eq!(range.scan_end, 3_380_000);
        apply_empty_cache_backfill(&mut range, &config, &opts, &[], None);
        assert_eq!(range.scan_start, MAINNET_DEFAULT_SCAN_START);
        assert_eq!(range.scan_end, 3_380_000);
    }

    #[test]
    fn empty_cache_resumes_from_scan_cursor() {
        let config = test_config(Some(3_380_000), "mainnet");
        let opts = WalletSyncOptions::to_tip();
        let mut range = resolve_scan_range(&config, &opts, 3_380_100).unwrap();
        apply_empty_cache_backfill(&mut range, &config, &opts, &[], Some(3_200_000));
        assert_eq!(range.scan_start, 3_200_001);
        assert_eq!(range.scan_end, 3_380_100);
    }

    #[test]
    fn empty_cache_with_cursor_at_tip_does_not_rescan_history() {
        let config = test_config(Some(3_380_000), "mainnet");
        let opts = WalletSyncOptions::to_tip();
        let mut range = resolve_scan_range(&config, &opts, 3_380_000).unwrap();
        apply_empty_cache_backfill(&mut range, &config, &opts, &[], Some(3_380_000));
        assert!(range.scan_start > range.scan_end);
    }

    #[test]
    fn empty_cache_backfill_skipped_when_notes_exist() {
        use crate::notes::SerializableOrchardNote;

        let config = test_config(Some(3_380_000), "mainnet");
        let opts = WalletSyncOptions::default();
        let mut range = resolve_scan_range(&config, &opts, 3_380_000).unwrap();
        let cached = vec![SerializableOrchardNote {
            note_bytes: vec![1],
            value: 250_000,
            address_bytes: vec![0; 43],
            block_height: 3_100_000,
            nullifier_bytes: vec![2; 32],
            txid: "abc".to_string(),
            spent: false,
            memo: vec![],
            orchard_incremental_witness_hex: None,
            orchard_witness_tip_height: None,
            ironwood_incremental_witness_hex: None,
            ironwood_witness_tip_height: None,
            rho_bytes: None,
            rseed_bytes: None,
            spent_in_txid: None,
            pool: crate::shielded_pool::ShieldedPool::Orchard,
            account: 0,
        }];
        apply_empty_cache_backfill(&mut range, &config, &opts, &cached, None);
        assert!(range.scan_start > range.scan_end);
    }

    #[test]
    fn cached_notes_resume_when_last_scan_missing() {
        use crate::notes::SerializableOrchardNote;

        let config = test_config(None, "testnet");
        let opts = WalletSyncOptions::to_tip();
        let mut range = resolve_scan_range(&config, &opts, 4_159_000).unwrap();
        assert_eq!(range.scan_start, 1);
        let cached = vec![SerializableOrchardNote {
            note_bytes: vec![1],
            value: 250_000,
            address_bytes: vec![0; 43],
            block_height: 4_100_000,
            nullifier_bytes: vec![2; 32],
            txid: "abc".to_string(),
            spent: false,
            memo: vec![],
            orchard_incremental_witness_hex: None,
            orchard_witness_tip_height: Some(4_120_000),
            ironwood_incremental_witness_hex: None,
            ironwood_witness_tip_height: None,
            rho_bytes: None,
            rseed_bytes: None,
            spent_in_txid: None,
            pool: crate::shielded_pool::ShieldedPool::Orchard,
            account: 0,
        }];
        apply_cached_notes_resume(&mut range, &config, &opts, &cached);
        assert_eq!(range.scan_start, 4_120_001);
        assert_eq!(range.scan_end, 4_159_000);
    }

    #[test]
    fn cached_notes_near_tip_does_not_rewind_below_last_scan() {
        use crate::notes::SerializableOrchardNote;

        let config = test_config(Some(4_159_000), "testnet");
        let opts = WalletSyncOptions::to_tip();
        let mut range = resolve_scan_range(&config, &opts, 4_159_100).unwrap();
        assert_eq!(range.scan_start, 4_159_001);
        let cached = vec![SerializableOrchardNote {
            note_bytes: vec![1],
            value: 250_000,
            address_bytes: vec![0; 43],
            block_height: 4_143_641,
            nullifier_bytes: vec![2; 32],
            txid: "abc".to_string(),
            spent: false,
            memo: vec![],
            orchard_incremental_witness_hex: None,
            orchard_witness_tip_height: None,
            ironwood_incremental_witness_hex: None,
            ironwood_witness_tip_height: None,
            rho_bytes: None,
            rseed_bytes: None,
            spent_in_txid: None,
            pool: crate::shielded_pool::ShieldedPool::Ironwood,
            account: 0,
        }];
        apply_cached_notes_resume(&mut range, &config, &opts, &cached);
        assert_eq!(range.scan_start, 4_159_001);
        assert_eq!(range.scan_end, 4_159_100);
    }

    #[test]
    fn tip_sync_with_unwitnessed_notes_still_reaches_a_far_tip() {
        use crate::notes::SerializableOrchardNote;

        let config = test_config(Some(3_500_000), "mainnet");
        let opts = WalletSyncOptions::to_tip();
        let mut range = resolve_scan_range(&config, &opts, 3_512_000).unwrap();
        let cached = vec![SerializableOrchardNote {
            note_bytes: vec![1],
            value: 250_000,
            address_bytes: vec![0; 43],
            block_height: 3_400_000,
            nullifier_bytes: vec![2; 32],
            txid: "abc".to_string(),
            spent: false,
            memo: vec![],
            orchard_incremental_witness_hex: None,
            orchard_witness_tip_height: None,
            ironwood_incremental_witness_hex: None,
            ironwood_witness_tip_height: None,
            rho_bytes: None,
            rseed_bytes: None,
            spent_in_txid: None,
            pool: crate::shielded_pool::ShieldedPool::Orchard,
            account: 0,
        }];
        apply_cached_notes_resume(&mut range, &config, &opts, &cached);
        apply_incremental_batch_cap(&mut range, &opts);
        assert_eq!(range.scan_start, 3_500_001);
        assert_eq!(range.scan_end, 3_512_000);
    }

    #[test]
    fn merge_preserves_cached_notes_across_incremental_scans() {
        use crate::notes::{merge_scanned_notes, SerializableOrchardNote};

        let mut cached = vec![SerializableOrchardNote {
            note_bytes: vec![1],
            value: 250_000,
            address_bytes: vec![0; 43],
            nullifier_bytes: vec![1; 32],
            block_height: 3_050_500,
            txid: "abc".to_string(),
            spent: false,
            memo: vec![],
            orchard_incremental_witness_hex: None,
            orchard_witness_tip_height: None,
            ironwood_incremental_witness_hex: None,
            ironwood_witness_tip_height: None,
            rho_bytes: None,
            rseed_bytes: None,
            spent_in_txid: None,
            pool: crate::shielded_pool::ShieldedPool::Orchard,
            account: 0,
        }];

        let scanned: Vec<SerializableOrchardNote> = vec![];
        merge_scanned_notes(&mut cached, &scanned);
        assert_eq!(cached.len(), 1);
        assert_eq!(cached[0].value, 250_000);
    }

    #[test]
    fn merge_keeps_equal_value_zip318_twin_notes() {
        use crate::notes::{merge_scanned_notes, SerializableOrchardNote};

        fn note(nf: u8, value: u64) -> SerializableOrchardNote {
            SerializableOrchardNote {
                note_bytes: vec![nf],
                value,
                address_bytes: vec![0; 43],
                nullifier_bytes: vec![nf; 32],
                block_height: 3_428_651,
                txid: "9b3b2f81".to_string(),
                spent: false,
                memo: vec![],
                orchard_incremental_witness_hex: None,
                orchard_witness_tip_height: None,
                ironwood_incremental_witness_hex: None,
                ironwood_witness_tip_height: None,
                rho_bytes: Some(vec![nf; 32]),
                rseed_bytes: None,
                spent_in_txid: None,
                pool: crate::shielded_pool::ShieldedPool::Orchard,
                account: 0,
            }
        }

        let mut cached = vec![note(1, 2_000_000)];
        merge_scanned_notes(
            &mut cached,
            &[note(1, 2_000_000), note(2, 2_000_000), note(3, 480_000)],
        );
        assert_eq!(cached.len(), 3, "equal-value twins must both be kept");
        let values: Vec<u64> = cached.iter().map(|n| n.value).collect();
        assert_eq!(values.iter().filter(|&&v| v == 2_000_000).count(), 2);
        assert_eq!(values.iter().filter(|&&v| v == 480_000).count(), 1);
        let nullifiers: std::collections::HashSet<_> =
            cached.iter().map(|n| n.nullifier_bytes.clone()).collect();
        assert_eq!(nullifiers.len(), 3);
    }

    #[test]
    fn merge_refuses_to_drop_scanned_nullifiers() {
        use crate::notes::{
            merge_scanned_notes, missing_scanned_nullifiers_after_merge, SerializableOrchardNote,
        };

        fn note(nf: u8, value: u64) -> SerializableOrchardNote {
            SerializableOrchardNote {
                note_bytes: vec![nf],
                value,
                address_bytes: vec![0; 43],
                nullifier_bytes: vec![nf; 32],
                block_height: 3_428_651,
                txid: "9b3b2f81".to_string(),
                spent: false,
                memo: vec![],
                orchard_incremental_witness_hex: None,
                orchard_witness_tip_height: None,
                ironwood_incremental_witness_hex: None,
                ironwood_witness_tip_height: None,
                rho_bytes: Some(vec![nf; 32]),
                rseed_bytes: None,
                spent_in_txid: None,
                pool: crate::shielded_pool::ShieldedPool::Orchard,
                account: 0,
            }
        }

        let scanned = vec![note(1, 2_000_000), note(2, 2_000_000)];
        let mut cached = Vec::new();
        merge_scanned_notes(&mut cached, &scanned);
        assert!(missing_scanned_nullifiers_after_merge(&cached, &scanned).is_empty());
        assert_eq!(cached.len(), 2);
    }

    #[test]
    fn note_cache_integrity_counts_equal_value_twins() {
        use crate::notes::{note_cache_integrity, SerializableOrchardNote};

        fn note(nf: u8, value: u64) -> SerializableOrchardNote {
            SerializableOrchardNote {
                note_bytes: vec![nf],
                value,
                address_bytes: vec![0; 43],
                nullifier_bytes: vec![nf; 32],
                block_height: 1,
                txid: "abc".to_string(),
                spent: false,
                memo: vec![],
                orchard_incremental_witness_hex: None,
                orchard_witness_tip_height: None,
                ironwood_incremental_witness_hex: None,
                ironwood_witness_tip_height: None,
                rho_bytes: None,
                rseed_bytes: None,
                spent_in_txid: None,
                pool: crate::shielded_pool::ShieldedPool::Orchard,
                account: 0,
            }
        }

        let notes = vec![note(1, 100), note(2, 100), note(3, 50)];
        let report = note_cache_integrity(&notes);
        assert_eq!(report.equal_value_unspent_groups, 1);
        assert_eq!(report.equal_value_unspent_extra_notes, 1);
        assert_eq!(report.unspent_zatoshis, 250);
        assert_eq!(report.duplicate_nullifier_groups, 0);
    }

    #[test]
    fn start_height_obfuscation_rewinds_auto_resume() {
        use rand::rngs::StdRng;
        use rand::SeedableRng;

        let config = test_config(Some(3_050_000), "mainnet");
        let opts = WalletSyncOptions::default();
        let mut range = resolve_scan_range(&config, &opts, 3_060_000).unwrap();
        assert_eq!(range.scan_start, 3_050_001);
        let mut rng = StdRng::seed_from_u64(99);
        let obf = crate::ironwood::baseline_hygiene::obfuscate_scan_start(
            range.scan_start,
            MAINNET_DEFAULT_SCAN_START,
            128,
            256,
            &mut rng,
        );
        assert!(obf.obfuscated_start <= range.scan_start);
        range.scan_start = obf.obfuscated_start;
        assert!(range.scan_start >= MAINNET_DEFAULT_SCAN_START);
    }

    #[test]
    fn start_height_obfuscation_skips_explicit_start() {
        let config = test_config(Some(3_050_000), "mainnet");
        let opts = WalletSyncOptions {
            start_height: Some(3_055_000),
            scan_to_tip: true,
            ..WalletSyncOptions::default()
        };
        let mut range = resolve_scan_range(&config, &opts, 3_060_000).unwrap();
        let before = range.scan_start;
        apply_start_height_obfuscation(&mut range, &config, &opts);
        assert_eq!(range.scan_start, before);
    }

    #[test]
    fn bounded_chunk_skips_obfuscation_and_stays_forward_only() {
        let config = test_config(Some(3_460_284), "mainnet");
        let opts = WalletSyncOptions {
            end_height: Some(3_460_309),
            incremental_batch: 25,
            ..WalletSyncOptions::default()
        };
        let mut range = resolve_scan_range(&config, &opts, 3_460_673).unwrap();
        assert_eq!(range.scan_start, 3_460_285);
        assert_eq!(range.scan_end, 3_460_309);
        apply_start_height_obfuscation(&mut range, &config, &opts);
        clamp_incremental_chunk_range(&mut range, &config, &opts);
        assert_eq!(range.scan_start, 3_460_285);
        assert_eq!(range.scan_end, 3_460_309);
        assert_eq!(
            range.scan_end.saturating_sub(range.scan_start) + 1,
            25,
            "bounded chunk must scan exactly 25 blocks"
        );
    }
}
