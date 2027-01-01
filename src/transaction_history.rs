use crate::error::{NozyError, NozyResult};
use crate::notes::OrchardNote;
use crate::paths::get_wallet_data_dir;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs;
use std::sync::{Arc, Mutex};

#[derive(Debug, Clone)]
pub struct NoteForHistory {
    pub id: String,
    pub note: OrchardNote,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SentTransactionRecord {
    pub txid: String,

    pub recipient_address: String,

    pub amount_zatoshis: u64,

    pub fee_zatoshis: u64,

    pub memo: Option<Vec<u8>>,

    pub created_at: DateTime<Utc>,

    pub broadcast_at: Option<DateTime<Utc>>,

    pub status: TransactionStatus,

    pub block_height: Option<u32>,

    pub block_time: Option<DateTime<Utc>>,

    pub confirmations: u32,

    pub spent_note_ids: Vec<String>,

    /// Dynamic-fee pilot: user opted into priority (fee ×4).
    #[serde(default)]
    pub priority: bool,

    /// Absolute chain height after which the tx must not be mined (pilot: tip + 2).
    #[serde(default)]
    pub expiry_height: Option<u32>,

    /// When this tx is a speed-up replacement, the original txid it replaces.
    #[serde(default)]
    pub speed_up_of_txid: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TransactionView {
    pub txid: String,

    pub transaction_type: TransactionType,

    pub net_amount_zatoshis: i64,

    pub fee_zatoshis: Option<u64>,

    pub recipient_address: Option<String>,

    pub my_addresses: Vec<String>,

    pub block_height: Option<u32>,

    pub block_time: Option<DateTime<Utc>>,

    pub confirmations: u32,

    pub status: TransactionStatus,

    pub memo: Option<String>,

    pub notes_involved: Vec<String>,

    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub enum TransactionType {
    Sent,

    Received,

    Change,

    Mixed,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub enum TransactionStatus {
    Pending,

    Confirmed,

    Failed,

    /// Broadcast but never mined before [`SentTransactionRecord::expiry_height`].
    Expired,
}

impl TransactionStatus {
    pub fn is_confirmed(&self) -> bool {
        matches!(self, TransactionStatus::Confirmed)
    }

    pub fn is_pending(&self) -> bool {
        matches!(self, TransactionStatus::Pending)
    }

    pub fn is_expired(&self) -> bool {
        matches!(self, TransactionStatus::Expired)
    }
}

impl TransactionType {
    pub fn label(&self) -> &'static str {
        match self {
            TransactionType::Sent => "Sent",
            TransactionType::Received => "Received",
            TransactionType::Change => "Change",
            TransactionType::Mixed => "Mixed",
        }
    }
}

impl SentTransactionRecord {
    pub fn new(
        txid: String,
        recipient_address: String,
        amount_zatoshis: u64,
        fee_zatoshis: u64,
        memo: Option<Vec<u8>>,
        spent_note_ids: Vec<String>,
    ) -> Self {
        Self {
            txid,
            recipient_address,
            amount_zatoshis,
            fee_zatoshis,
            memo,
            created_at: Utc::now(),
            broadcast_at: None,
            status: TransactionStatus::Pending,
            block_height: None,
            block_time: None,
            confirmations: 0,
            spent_note_ids,
            priority: false,
            expiry_height: None,
            speed_up_of_txid: None,
        }
    }

    pub fn new_pilot(
        txid: String,
        recipient_address: String,
        amount_zatoshis: u64,
        fee_zatoshis: u64,
        memo: Option<Vec<u8>>,
        spent_note_ids: Vec<String>,
        priority: bool,
        expiry_height: u32,
    ) -> Self {
        Self {
            txid,
            recipient_address,
            amount_zatoshis,
            fee_zatoshis,
            memo,
            created_at: Utc::now(),
            broadcast_at: None,
            status: TransactionStatus::Pending,
            block_height: None,
            block_time: None,
            confirmations: 0,
            spent_note_ids,
            priority,
            expiry_height: Some(expiry_height),
            speed_up_of_txid: None,
        }
    }

    pub fn new_speed_up(
        txid: String,
        original: &SentTransactionRecord,
        fee_zatoshis: u64,
        expiry_height: u32,
        spent_note_ids: Vec<String>,
    ) -> Self {
        Self {
            txid,
            recipient_address: original.recipient_address.clone(),
            amount_zatoshis: original.amount_zatoshis,
            fee_zatoshis,
            memo: original.memo.clone(),
            created_at: Utc::now(),
            broadcast_at: None,
            status: TransactionStatus::Pending,
            block_height: None,
            block_time: None,
            confirmations: 0,
            spent_note_ids,
            priority: true,
            expiry_height: Some(expiry_height),
            speed_up_of_txid: Some(original.txid.clone()),
        }
    }

    pub fn mark_broadcast(&mut self) {
        self.broadcast_at = Some(Utc::now());
    }

    pub fn mark_confirmed(
        &mut self,
        block_height: u32,
        block_time: DateTime<Utc>,
        current_height: u32,
    ) {
        self.status = TransactionStatus::Confirmed;
        self.block_height = Some(block_height);
        self.block_time = Some(block_time);
        self.confirmations = current_height.saturating_sub(block_height) + 1;
    }

    pub fn mark_failed(&mut self) {
        self.status = TransactionStatus::Failed;
    }

    pub fn mark_expired(&mut self) {
        self.status = TransactionStatus::Expired;
        self.confirmations = 0;
    }
}

impl TransactionView {
    pub fn from_received_notes(notes: &[&NoteForHistory], current_height: u32) -> Option<Self> {
        Self::from_received_notes_on_network(notes, current_height, history_network())
    }

    pub fn from_received_notes_on_network(
        notes: &[&NoteForHistory],
        current_height: u32,
        network: zcash_protocol::consensus::NetworkType,
    ) -> Option<Self> {
        if notes.is_empty() {
            return None;
        }

        let first_note = notes[0];
        let txid = first_note.note.txid.clone();

        let total_received: u64 = notes.iter().map(|n| n.note.value).sum();

        let block_height = Some(first_note.note.block_height);
        let block_time = None;

        let memo = notes
            .iter()
            .find_map(|n| crate::received_memo::memo_note_bytes_to_history_string(&n.note.memo));

        let my_addresses: Vec<String> = notes
            .iter()
            .map(|n| {
                crate::hd_wallet::unified_address_from_orchard_raw(
                    n.note.address.to_raw_address_bytes(),
                    network,
                )
                .unwrap_or_else(|_| hex::encode(n.note.address.to_raw_address_bytes()))
            })
            .collect();

        let confirmations = if let Some(height) = block_height {
            current_height.saturating_sub(height) + 1
        } else {
            0
        };

        Some(Self {
            txid,
            transaction_type: TransactionType::Received,
            net_amount_zatoshis: total_received as i64,
            fee_zatoshis: None,
            recipient_address: None,
            my_addresses,
            block_height,
            block_time,
            confirmations,
            status: TransactionStatus::Confirmed,
            memo,
            notes_involved: notes.iter().map(|n| n.id.clone()).collect(),
            created_at: DateTime::UNIX_EPOCH,
        })
    }

    pub fn from_sent_record(record: &SentTransactionRecord) -> Self {
        Self {
            txid: record.txid.clone(),
            transaction_type: TransactionType::Sent,
            net_amount_zatoshis: -(record.amount_zatoshis as i64),
            fee_zatoshis: Some(record.fee_zatoshis),
            recipient_address: Some(record.recipient_address.clone()),
            my_addresses: vec![],
            block_height: record.block_height,
            block_time: record.block_time,
            confirmations: record.confirmations,
            status: record.status.clone(),
            memo: record
                .memo
                .as_deref()
                .and_then(crate::received_memo::memo_note_bytes_to_history_string),
            notes_involved: record.spent_note_ids.clone(),
            created_at: record.created_at,
        }
    }

    pub fn merge_with_received(&mut self, received_amount: u64) {
        self.transaction_type = TransactionType::Mixed;
        self.net_amount_zatoshis += received_amount as i64;
    }

    pub fn amount_zec(&self) -> f64 {
        (self.net_amount_zatoshis.abs() as f64) / 100_000_000.0
    }

    pub fn fee_zec(&self) -> Option<f64> {
        self.fee_zatoshis.map(|f| (f as f64) / 100_000_000.0)
    }
}

fn history_network() -> zcash_protocol::consensus::NetworkType {
    #[cfg(feature = "native")]
    {
        if crate::load_config().network == "testnet" {
            return zcash_protocol::consensus::NetworkType::Test;
        }
    }
    zcash_protocol::consensus::NetworkType::Main
}

/// Merge sent transaction records with received deposits from persisted `notes.json`.
pub fn collect_wallet_transaction_views(current_height: u32) -> NozyResult<Vec<TransactionView>> {
    collect_wallet_transaction_views_inner(current_height, None)
}

/// Same as [`collect_wallet_transaction_views`], using `wallet` to tell an external
/// deposit from an internal change output.
pub fn collect_wallet_transaction_views_with_wallet(
    current_height: u32,
    wallet: &crate::hd_wallet::HDWallet,
) -> NozyResult<Vec<TransactionView>> {
    collect_wallet_transaction_views_inner(current_height, Some(wallet))
}

/// Notes whose Orchard receiver matches `receiver`.
pub fn notes_paid_to_receiver<'a>(
    notes: &'a [crate::notes::SerializableOrchardNote],
    receiver: &[u8; 43],
) -> Vec<&'a crate::notes::SerializableOrchardNote> {
    notes
        .iter()
        .filter(|note| note.address_bytes.as_slice() == receiver.as_slice())
        .collect()
}

/// Received deposits paid to one diversified unified address.
///
/// Amounts include only notes whose Orchard receiver matches `address`. A
/// transaction that paid two deposit addresses is not credited in full to either.
pub fn collect_received_views_for_deposit_address(
    current_height: u32,
    address: &str,
) -> NozyResult<Vec<TransactionView>> {
    let receiver = crate::deposit_addresses::orchard_receiver_for_deposit_query(address)?;
    #[cfg(feature = "native")]
    {
        use crate::notes::load_wallet_notes;
        use std::collections::HashMap;

        let wallet_notes = load_wallet_notes().unwrap_or_default();
        let mut by_txid: HashMap<String, Vec<NoteForHistory>> = HashMap::new();
        for sn in notes_paid_to_receiver(&wallet_notes, &receiver) {
            let Some(orchard_note) = sn.to_wallet_orchard_note() else {
                continue;
            };
            by_txid
                .entry(sn.txid.clone())
                .or_default()
                .push(NoteForHistory {
                    id: hex::encode(&sn.nullifier_bytes),
                    note: orchard_note,
                    created_at: DateTime::UNIX_EPOCH,
                });
        }

        let mut views = Vec::new();
        for notes in by_txid.into_values() {
            let note_refs: Vec<&NoteForHistory> = notes.iter().collect();
            if let Some(view) = TransactionView::from_received_notes_on_network(
                &note_refs,
                current_height,
                history_network(),
            ) {
                views.push(view);
            }
        }
        views.sort_by(|a, b| {
            let a_key = (a.block_height.unwrap_or(0), a.created_at, a.txid.clone());
            let b_key = (b.block_height.unwrap_or(0), b.created_at, b.txid.clone());
            b_key.cmp(&a_key)
        });
        Ok(views)
    }
    #[cfg(not(feature = "native"))]
    {
        let _ = (current_height, receiver);
        Ok(Vec::new())
    }
}

fn collect_wallet_transaction_views_inner(
    current_height: u32,
    wallet: Option<&crate::hd_wallet::HDWallet>,
) -> NozyResult<Vec<TransactionView>> {
    use std::collections::HashMap;

    let _ = crate::wallet_profiles::migrate_orphaned_sent_transactions();

    let mut views = Vec::new();

    let tx_storage = SentTransactionStorage::new()?;
    for record in tx_storage.get_all_transactions() {
        views.push(TransactionView::from_sent_record(&record));
    }

    #[cfg(feature = "native")]
    {
        use crate::notes::load_wallet_notes;
        use std::collections::HashSet;

        let wallet_notes = load_wallet_notes().unwrap_or_default();
        let mut by_txid: HashMap<String, Vec<NoteForHistory>> = HashMap::new();

        for sn in &wallet_notes {
            let Some(orchard_note) = sn.to_wallet_orchard_note() else {
                continue;
            };
            let id = hex::encode(&sn.nullifier_bytes);
            by_txid
                .entry(sn.txid.clone())
                .or_default()
                .push(NoteForHistory {
                    id,
                    note: orchard_note,
                    created_at: DateTime::UNIX_EPOCH,
                });
        }

        let mut known_sent: HashSet<String> = views
            .iter()
            .filter(|view| view.transaction_type == TransactionType::Sent)
            .map(|view| view.txid.clone())
            .collect();

        for sn in &wallet_notes {
            if !sn.spent {
                continue;
            }
            let Some(spend_txid) = sn.spent_in_txid.as_deref() else {
                continue;
            };
            if known_sent.contains(spend_txid) {
                continue;
            }
            let change_same_tx: u64 = wallet_notes
                .iter()
                .filter(|n| !n.spent && n.txid == spend_txid)
                .map(|n| n.value)
                .sum();
            let amount_zatoshis = sn.value.saturating_sub(change_same_tx);
            if amount_zatoshis == 0 {
                continue;
            }
            views.push(TransactionView {
                txid: spend_txid.to_string(),
                transaction_type: TransactionType::Sent,
                net_amount_zatoshis: -(amount_zatoshis as i64),
                fee_zatoshis: None,
                recipient_address: None,
                my_addresses: vec![],
                block_height: Some(sn.block_height),
                block_time: None,
                confirmations: current_height.saturating_sub(sn.block_height),
                status: TransactionStatus::Confirmed,
                memo: None,
                notes_involved: vec![hex::encode(&sn.nullifier_bytes)],
                created_at: DateTime::UNIX_EPOCH,
            });
            known_sent.insert(spend_txid.to_string());
        }

        for notes in by_txid.into_values() {
            let note_refs: Vec<&NoteForHistory> = notes.iter().collect();
            let Some(mut received_view) = TransactionView::from_received_notes_on_network(
                &note_refs,
                current_height,
                history_network(),
            ) else {
                continue;
            };
            let txid = received_view.txid.clone();
            if views.iter().any(|v| v.txid == txid) {
                // Sent record already covers this tx (amount sent + fee); skip change duplicate.
                continue;
            }
            if outputs_are_change(&txid, &wallet_notes, wallet) {
                received_view.transaction_type = TransactionType::Change;
            }
            views.push(received_view);
        }
    }

    views.sort_by(|a, b| {
        let a_key = (a.block_height.unwrap_or(0), a.created_at, a.txid.clone());
        let b_key = (b.block_height.unwrap_or(0), b.created_at, b.txid.clone());
        b_key.cmp(&a_key)
    });

    Ok(views)
}

/// True when notes mined in `txid` are change from our own spend, not an external deposit.
///
/// A payment to our external receiver is a deposit even when its rho equals some older
/// note's nullifier. Without the wallet, change is only a note this transaction spent.
#[cfg(feature = "native")]
fn outputs_are_change(
    txid: &str,
    all: &[crate::notes::SerializableOrchardNote],
    wallet: Option<&crate::hd_wallet::HDWallet>,
) -> bool {
    let incoming: Vec<_> = all.iter().filter(|note| note.txid == txid).collect();
    if let Some(wallet) = wallet {
        if let Ok(scope) = crate::received_memo::ReceiverScopeIndex::from_wallet(wallet) {
            let mut paid_external = false;
            let mut paid_internal = false;
            let mut unknown = false;
            for note in &incoming {
                match scope.is_change(&note.address_bytes) {
                    Some(false) => paid_external = true,
                    Some(true) => paid_internal = true,
                    None => unknown = true,
                }
            }
            // A checkout pays the unified address's external receiver.
            if paid_external {
                return false;
            }
            if paid_internal && !unknown {
                return true;
            }
        }
    }

    all.iter()
        .any(|note| note.spent && note.spent_in_txid.as_deref() == Some(txid) && note.txid != txid)
}

/// Lookup a history row by txid (sent record or received/change from notes).
pub fn transaction_view_for_txid(
    txid: &str,
    current_height: u32,
) -> NozyResult<Option<TransactionView>> {
    let views = collect_wallet_transaction_views(current_height)?;
    Ok(views.into_iter().find(|v| v.txid == txid))
}

/// Minimum plausible Zcash mainnet block time (Oct 2016).
const MIN_PLAUSIBLE_BLOCK_TIME_SECS: i64 = 1_477_000_000;

fn is_plausible_block_time(dt: DateTime<Utc>) -> bool {
    dt.timestamp() >= MIN_PLAUSIBLE_BLOCK_TIME_SECS
}

fn optional_history_timestamp(dt: DateTime<Utc>) -> Option<String> {
    if is_plausible_block_time(dt) {
        Some(dt.to_rfc3339())
    } else {
        None
    }
}

async fn block_time_for_height(
    zebra_client: &crate::zebra_integration::ZebraClient,
    height: u32,
    cache: &mut HashMap<u32, Option<DateTime<Utc>>>,
) -> Option<DateTime<Utc>> {
    if let Some(cached) = cache.get(&height) {
        return *cached;
    }
    let resolved = match zebra_client.get_block(height).await {
        Ok(block_data) => block_data
            .get("time")
            .and_then(|v| v.as_u64())
            .and_then(|t| DateTime::from_timestamp(t as i64, 0))
            .filter(|dt| is_plausible_block_time(*dt)),
        Err(_) => None,
    };
    cache.insert(height, resolved);
    resolved
}

/// Fill missing block times for received deposits using on-chain block header times.
pub async fn enrich_block_times_for_views(
    views: &mut [TransactionView],
    zebra_client: &crate::zebra_integration::ZebraClient,
) {
    let mut cache = HashMap::new();
    for view in views.iter_mut() {
        let needs_block_time = !view.block_time.is_some_and(is_plausible_block_time);
        let needs_created_at = !is_plausible_block_time(view.created_at);
        if !needs_block_time && !needs_created_at {
            continue;
        }
        let Some(height) = view.block_height else {
            continue;
        };
        if let Some(t) = block_time_for_height(zebra_client, height, &mut cache).await {
            if needs_block_time {
                view.block_time = Some(t);
            }
            if needs_created_at {
                view.created_at = t;
            }
        }
    }
}

/// JSON shape returned by `/api/transaction/history` and desktop clients.
pub fn transaction_view_to_history_json(view: &TransactionView) -> serde_json::Value {
    let amount_zatoshis = view.net_amount_zatoshis.unsigned_abs();
    let fee_zatoshis = view.fee_zatoshis.unwrap_or(0);
    let created_at = if is_plausible_block_time(view.created_at) {
        Some(view.created_at)
    } else {
        view.block_time.filter(|t| is_plausible_block_time(*t))
    };
    let type_label = view.transaction_type.label();
    let status_label = match &view.status {
        TransactionStatus::Pending => "pending",
        TransactionStatus::Confirmed => "confirmed",
        TransactionStatus::Failed => "failed",
        TransactionStatus::Expired => "expired",
    };
    serde_json::json!({
        "txid": view.txid,
        "transaction_type": type_label,
        "type": type_label.to_lowercase(),
        "status": status_label,
        "amount_zatoshis": amount_zatoshis,
        "amount_zec": view.amount_zec(),
        "fee_zatoshis": fee_zatoshis,
        "fee_zec": view.fee_zec().unwrap_or(0.0),
        "recipient": view.recipient_address,
        "recipient_address": view.recipient_address,
        "deposit_address": view.my_addresses.first(),
        "my_addresses": view.my_addresses,
        "block_height": view.block_height,
        "confirmations": view.confirmations,
        "broadcast_at": view.block_time.and_then(optional_history_timestamp),
        "created_at": created_at.and_then(optional_history_timestamp),
        "memo": view.memo,
        "is_change": view.transaction_type == TransactionType::Change,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_transaction_status() {
        let status = TransactionStatus::Pending;
        assert!(status.is_pending());
        assert!(!status.is_confirmed());

        let status = TransactionStatus::Confirmed;
        assert!(!status.is_pending());
        assert!(status.is_confirmed());
    }

    #[test]
    fn test_transaction_type_label() {
        assert_eq!(TransactionType::Sent.label(), "Sent");
        assert_eq!(TransactionType::Received.label(), "Received");
        assert_eq!(TransactionType::Change.label(), "Change");
        assert_eq!(TransactionType::Mixed.label(), "Mixed");
    }

    #[test]
    fn test_sent_transaction_record() {
        let mut record = SentTransactionRecord::new(
            "abc123".to_string(),
            "u1test".to_string(),
            100_000_000,
            10_000,
            None,
            vec!["note1".to_string()],
        );

        assert_eq!(record.status, TransactionStatus::Pending);
        assert_eq!(record.confirmations, 0);

        record.mark_broadcast();
        assert!(record.broadcast_at.is_some());

        let block_time = Utc::now();
        record.mark_confirmed(1000, block_time, 1010);
        assert_eq!(record.status, TransactionStatus::Confirmed);
        assert_eq!(record.confirmations, 11);
    }

    #[test]
    fn test_transaction_view_amounts() {
        let record = SentTransactionRecord::new(
            "abc123".to_string(),
            "u1test".to_string(),
            100_000_000,
            10_000,
            None,
            vec![],
        );

        let view = TransactionView::from_sent_record(&record);
        assert_eq!(view.amount_zec(), 1.0);
        assert_eq!(view.fee_zec(), Some(0.0001));
        assert_eq!(view.net_amount_zatoshis, -100_000_000);
    }

    #[test]
    fn test_history_json_returns_zip302_text_memo() {
        let mut raw = [0u8; 512];
        let text = b"hello zodl";
        raw[..text.len()].copy_from_slice(text);
        let record = SentTransactionRecord::new(
            "memo123".to_string(),
            "u1test".to_string(),
            50_000,
            5_000,
            Some(raw.to_vec()),
            vec![],
        );
        let view = TransactionView::from_sent_record(&record);
        assert_eq!(view.memo.as_deref(), Some("hello zodl"));
        let json = transaction_view_to_history_json(&view);
        assert_eq!(json["memo"], "hello zodl");
    }

    #[test]
    fn test_history_json_nulls_empty_zip302_memo() {
        let mut raw = [0u8; 512];
        raw[0] = 0xF6;
        let record = SentTransactionRecord::new(
            "empty-memo".to_string(),
            "u1test".to_string(),
            50_000,
            5_000,
            Some(raw.to_vec()),
            vec![],
        );
        let view = TransactionView::from_sent_record(&record);
        assert!(view.memo.is_none());
        let json = transaction_view_to_history_json(&view);
        assert!(json["memo"].is_null());
    }

    #[test]
    fn test_received_history_json_includes_type() {
        let record = SentTransactionRecord::new(
            "sent123".to_string(),
            "u1test".to_string(),
            50_000,
            5_000,
            None,
            vec![],
        );
        let sent = TransactionView::from_sent_record(&record);
        let sent_json = transaction_view_to_history_json(&sent);
        assert_eq!(sent_json["transaction_type"], "Sent");
        assert_eq!(sent_json["txid"], "sent123");

        let received = TransactionView {
            txid: "deadbeef".to_string(),
            transaction_type: TransactionType::Received,
            net_amount_zatoshis: 250_000,
            fee_zatoshis: None,
            recipient_address: None,
            my_addresses: vec![],
            block_height: Some(3_383_500),
            block_time: Some(Utc::now()),
            confirmations: 21,
            status: TransactionStatus::Confirmed,
            memo: None,
            notes_involved: vec!["note1".to_string()],
            created_at: Utc::now(),
        };
        let received_json = transaction_view_to_history_json(&received);
        assert_eq!(received_json["transaction_type"], "Received");
        assert_eq!(received_json["amount_zatoshis"], 250_000);
        assert_eq!(received_json["deposit_address"], serde_json::Value::Null);
    }

    #[test]
    fn history_json_exposes_received_deposit_address() {
        let received = TransactionView {
            txid: "dep123".to_string(),
            transaction_type: TransactionType::Received,
            net_amount_zatoshis: 100_000,
            fee_zatoshis: None,
            recipient_address: None,
            my_addresses: vec!["zu1deposit".to_string()],
            block_height: Some(3_520_156),
            block_time: Some(Utc::now()),
            confirmations: 4,
            status: TransactionStatus::Confirmed,
            memo: None,
            notes_involved: vec!["note1".to_string()],
            created_at: Utc::now(),
        };
        let json = transaction_view_to_history_json(&received);
        assert_eq!(json["deposit_address"], "zu1deposit");
        assert_eq!(json["my_addresses"][0], "zu1deposit");
        assert!(
            crate::deposit_addresses::history_view_matches_deposit_address(&received, "zu1deposit")
        );
        assert!(
            !crate::deposit_addresses::history_view_matches_deposit_address(&received, "zu1other")
        );
    }

    #[test]
    fn test_history_json_shows_zip302_f5_memo_and_block_time() {
        let mut raw = [0u8; 512];
        raw[0] = 0xF5;
        let text = b"checkout-1001";
        raw[1..1 + text.len()].copy_from_slice(text);
        let block_time = DateTime::from_timestamp(1_760_000_000, 0).expect("timestamp");
        let received = TransactionView {
            txid: "4ac20a8f6863b15186bf7e904b389803b0f23f5cffd46a3c8b87265a055724b5".to_string(),
            transaction_type: TransactionType::Received,
            net_amount_zatoshis: 100_000,
            fee_zatoshis: None,
            recipient_address: None,
            my_addresses: vec!["u1test".to_string()],
            block_height: Some(3_520_156),
            block_time: Some(block_time),
            confirmations: 12,
            status: TransactionStatus::Confirmed,
            memo: crate::received_memo::memo_note_bytes_to_history_string(&raw),
            notes_involved: vec!["note1".to_string()],
            created_at: DateTime::UNIX_EPOCH,
        };
        let json = transaction_view_to_history_json(&received);
        assert_eq!(json["type"], "received");
        assert_eq!(json["is_change"], false);
        assert_eq!(json["memo"], "checkout-1001");
        assert_eq!(json["created_at"], block_time.to_rfc3339());
        assert_eq!(json["amount_zatoshis"], 100_000);
    }

    #[cfg(feature = "native")]
    #[test]
    fn deposit_history_counts_only_notes_paid_to_that_receiver() {
        let mut first = sample_note("shared", 40_000, 10, None, 1, None);
        first.address_bytes = vec![1; 43];
        let mut second = sample_note("shared", 70_000, 10, None, 2, None);
        second.address_bytes = vec![2; 43];
        let receiver = [1u8; 43];
        let notes = [first, second];
        let matched = notes_paid_to_receiver(&notes, &receiver);
        assert_eq!(matched.len(), 1);
        assert_eq!(matched[0].value, 40_000);
    }

    #[cfg(feature = "native")]
    fn sample_note(
        txid: &str,
        value: u64,
        height: u32,
        spent_in: Option<&str>,
        nullifier: u8,
        rho: Option<u8>,
    ) -> crate::notes::SerializableOrchardNote {
        crate::notes::SerializableOrchardNote {
            note_bytes: vec![nullifier; 32],
            value,
            address_bytes: vec![0; 43],
            nullifier_bytes: vec![nullifier; 32],
            block_height: height,
            txid: txid.to_string(),
            spent: spent_in.is_some(),
            memo: Vec::new(),
            orchard_incremental_witness_hex: None,
            orchard_witness_tip_height: None,
            ironwood_incremental_witness_hex: None,
            ironwood_witness_tip_height: None,
            rho_bytes: rho.map(|b| vec![b; 32]),
            rseed_bytes: None,
            spent_in_txid: spent_in.map(|s| s.to_string()),
            pool: crate::shielded_pool::ShieldedPool::Orchard,
        }
    }

    #[cfg(feature = "native")]
    #[test]
    fn external_deposit_after_a_larger_spend_is_not_change() {
        let payment = "4ac20a8f6863b15186bf7e904b389803b0f23f5cffd46a3c8b87265a055724b5";
        let notes = vec![
            sample_note("funding", 5_000_000, 3_500_000, Some("withdrawal"), 1, None),
            sample_note(payment, 100_000, 3_520_156, None, 2, Some(9)),
        ];
        assert!(!outputs_are_change(payment, &notes, None));
    }

    #[cfg(feature = "native")]
    #[test]
    fn change_output_of_our_spend_stays_change() {
        let notes = vec![
            sample_note("funding", 5_000_000, 3_500_000, Some("spendtx"), 1, None),
            sample_note("spendtx", 4_800_000, 3_510_000, None, 3, Some(1)),
        ];
        assert!(outputs_are_change("spendtx", &notes, None));
    }

    #[cfg(feature = "native")]
    #[test]
    fn rho_match_to_a_note_spent_in_another_tx_is_not_change() {
        let payment = "917c4734c9d42810814b47aae1c5eca274905b4eca829c851e78f44a24b94c2f";
        let notes = vec![
            sample_note("older", 5_000_000, 3_500_000, Some("older-spend"), 9, None),
            sample_note(payment, 100_000, 3_520_380, None, 2, Some(9)),
        ];
        assert!(!outputs_are_change(payment, &notes, None));
    }

    #[cfg(feature = "native")]
    #[test]
    fn rho_match_without_a_spend_in_this_tx_is_not_change() {
        let payment = "917c4734c9d42810814b47aae1c5eca274905b4eca829c851e78f44a24b94c2f";
        let mut prior = sample_note("older", 5_000_000, 3_500_000, None, 9, None);
        prior.spent = true;
        let notes = vec![
            prior,
            sample_note(payment, 100_000, 3_520_380, None, 2, Some(9)),
        ];
        assert!(!outputs_are_change(payment, &notes, None));
    }

    #[cfg(feature = "native")]
    #[test]
    fn received_note_marked_spent_in_its_own_txid_is_not_change() {
        let payment = "paytx";
        let mut incoming = sample_note(payment, 100_000, 3_520_156, Some(payment), 4, Some(8));
        incoming.spent = true;
        assert!(!outputs_are_change(payment, &[incoming], None));
    }

    #[cfg(feature = "native")]
    #[test]
    fn external_receiver_stays_received_when_rho_matches_an_older_nullifier() {
        use crate::hd_wallet::HDWallet;
        use orchard::keys::{FullViewingKey, Scope, SpendingKey};
        use zip32::AccountId;

        let wallet = HDWallet::from_mnemonic(
            "abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon about",
        )
        .expect("test mnemonic");
        let account = AccountId::try_from(0).expect("account");
        let seed = wallet.get_mnemonic_object().to_seed("");
        let sk = SpendingKey::from_zip32_seed(&seed, 133, account).expect("orchard sk");
        let fvk = FullViewingKey::from(&sk);
        let external = fvk
            .to_ivk(Scope::External)
            .address_at(0u64)
            .to_raw_address_bytes()
            .to_vec();
        let internal = fvk
            .to_ivk(Scope::Internal)
            .address_at(0u64)
            .to_raw_address_bytes()
            .to_vec();

        let payment = "917c4734c9d42810814b47aae1c5eca274905b4eca829c851e78f44a24b94c2f";
        let mut deposit = sample_note(payment, 100_000, 3_520_380, None, 2, Some(9));
        deposit.address_bytes = external;
        let mut change = sample_note(payment, 100_000, 3_520_380, None, 3, Some(9));
        change.address_bytes = internal;
        let prior = sample_note("older", 5_000_000, 3_500_000, None, 9, None);
        let mut prior = prior;
        prior.spent = true;

        assert!(!outputs_are_change(
            payment,
            &[prior.clone(), deposit],
            Some(&wallet)
        ));
        assert!(outputs_are_change(payment, &[prior, change], Some(&wallet)));
    }
}

pub struct SentTransactionStorage {
    storage_path: std::path::PathBuf,
    transactions: Arc<Mutex<HashMap<String, SentTransactionRecord>>>,
}

impl SentTransactionStorage {
    pub fn new() -> NozyResult<Self> {
        let data_dir = get_wallet_data_dir();
        let storage = Self {
            storage_path: data_dir.clone(),
            transactions: Arc::new(Mutex::new(HashMap::new())),
        };

        storage.ensure_storage_directory()?;
        storage.load_transactions()?;

        Ok(storage)
    }

    pub fn with_path(storage_path: std::path::PathBuf) -> NozyResult<Self> {
        let storage = Self {
            storage_path: storage_path.clone(),
            transactions: Arc::new(Mutex::new(HashMap::new())),
        };

        storage.ensure_storage_directory()?;
        storage.load_transactions()?;

        Ok(storage)
    }

    fn ensure_storage_directory(&self) -> NozyResult<()> {
        if !self.storage_path.exists() {
            fs::create_dir_all(&self.storage_path).map_err(|e| {
                NozyError::Storage(format!("Failed to create storage directory: {}", e))
            })?;
        }
        Ok(())
    }

    fn get_transactions_path(&self) -> std::path::PathBuf {
        self.storage_path.join("sent_transactions.json")
    }

    fn read_sent_transactions_file(
        path: &std::path::Path,
    ) -> HashMap<String, SentTransactionRecord> {
        if !path.exists() {
            return HashMap::new();
        }
        let content = match fs::read_to_string(path) {
            Ok(content) => content,
            Err(e) => {
                eprintln!(
                    "Warning: failed to read sent transactions at {}: {}",
                    path.display(),
                    e
                );
                return HashMap::new();
            }
        };
        if content.trim().is_empty() {
            return HashMap::new();
        }
        match serde_json::from_str::<HashMap<String, SentTransactionRecord>>(&content) {
            Ok(records) => records,
            Err(e) => {
                let msg = e.to_string();
                if msg.contains("EOF while parsing") {
                    return HashMap::new();
                }
                eprintln!(
                    "Warning: failed to parse sent transactions at {}: {}",
                    path.display(),
                    e
                );
                HashMap::new()
            }
        }
    }

    fn load_transactions(&self) -> NozyResult<()> {
        let _ = crate::wallet_profiles::migrate_orphaned_sent_transactions();

        if let Some(parent) = self.storage_path.parent() {
            if !parent.exists() {
                fs::create_dir_all(parent).map_err(|e| {
                    NozyError::Storage(format!("Failed to create storage directory: {}", e))
                })?;
            }
        }

        // Per active profile only — never merge other wallets' send ledgers.
        let profile_path = self.get_transactions_path();
        let merged = Self::read_sent_transactions_file(&profile_path);

        if !merged.is_empty() {
            *self
                .transactions
                .lock()
                .map_err(|e| NozyError::Storage(format!("Mutex poisoned: {}", e)))? = merged;
        }

        Ok(())
    }

    fn save_transactions(&self) -> NozyResult<()> {
        let transactions_path = self.get_transactions_path();
        let transactions = self
            .transactions
            .lock()
            .map_err(|e| NozyError::Storage(format!("Mutex poisoned: {}", e)))?;
        let content = serde_json::to_string_pretty(&*transactions).map_err(|e| {
            NozyError::Storage(format!("Failed to serialize sent transactions: {}", e))
        })?;

        fs::write(&transactions_path, content)
            .map_err(|e| NozyError::Storage(format!("Failed to write sent transactions: {}", e)))?;

        Ok(())
    }

    pub fn save_transaction(&self, transaction: SentTransactionRecord) -> NozyResult<()> {
        let txid = transaction.txid.clone();
        {
            let mut transactions = self
                .transactions
                .lock()
                .map_err(|e| NozyError::Storage(format!("Mutex poisoned: {}", e)))?;
            transactions.insert(txid, transaction);
        }
        self.save_transactions()?;
        Ok(())
    }

    pub fn get_transaction(&self, txid: &str) -> Option<SentTransactionRecord> {
        self.transactions
            .lock()
            .map_err(|e| {
                eprintln!("Warning: Mutex poisoned in get_transaction: {}", e);
            })
            .ok()
            .and_then(|transactions| transactions.get(txid).cloned())
    }

    pub fn get_all_transactions(&self) -> Vec<SentTransactionRecord> {
        self.transactions
            .lock()
            .map_err(|e| {
                eprintln!("Warning: Mutex poisoned in get_all_transactions: {}", e);
            })
            .ok()
            .map(|transactions| transactions.values().cloned().collect())
            .unwrap_or_default()
    }

    pub fn get_pending_transactions(&self) -> Vec<SentTransactionRecord> {
        self.transactions
            .lock()
            .map_err(|e| {
                eprintln!("Warning: Mutex poisoned in get_pending_transactions: {}", e);
            })
            .ok()
            .map(|transactions| {
                transactions
                    .values()
                    .filter(|tx| tx.status == TransactionStatus::Pending)
                    .cloned()
                    .collect()
            })
            .unwrap_or_default()
    }

    /// Pending and wrongly-expired broadcasts that may still need chain reconciliation.
    fn get_transactions_needing_confirmation(&self) -> Vec<SentTransactionRecord> {
        self.transactions
            .lock()
            .map_err(|e| {
                eprintln!(
                    "Warning: Mutex poisoned in get_transactions_needing_confirmation: {}",
                    e
                );
            })
            .ok()
            .map(|transactions| {
                transactions
                    .values()
                    .filter(|tx| {
                        tx.status == TransactionStatus::Pending
                            || (tx.status == TransactionStatus::Expired
                                && tx.broadcast_at.is_some())
                    })
                    .cloned()
                    .collect()
            })
            .unwrap_or_default()
    }

    pub fn update_transaction_status(
        &self,
        txid: &str,
        block_height: u32,
        block_time: DateTime<Utc>,
        current_height: u32,
    ) -> NozyResult<bool> {
        let mut updated = false;
        let mut was_speed_up = false;
        {
            let mut transactions = self
                .transactions
                .lock()
                .map_err(|e| NozyError::Storage(format!("Mutex poisoned: {}", e)))?;
            if let Some(tx) = transactions.get_mut(txid) {
                was_speed_up = tx.speed_up_of_txid.is_some();
                tx.mark_confirmed(block_height, block_time, current_height);
                updated = true;
            }
        }

        if updated {
            self.save_transactions()?;
            if was_speed_up {
                crate::pilot_metrics::record_speed_up_confirmed();
            }
        }

        Ok(updated)
    }

    pub async fn check_transaction_confirmation(
        &self,
        zebra_client: &crate::zebra_integration::ZebraClient,
        txid: &str,
    ) -> NozyResult<bool> {
        match zebra_client.get_transaction_info(txid).await {
            Ok(tx_info) => {
                if let Some(block_height) = tx_info.block_height {
                    let current_height = zebra_client.get_block_count().await.unwrap_or(0);

                    let block_time =
                        if let Ok(block_data) = zebra_client.get_block(block_height).await {
                            if let Some(time) = block_data.get("time").and_then(|v| v.as_u64()) {
                                chrono::DateTime::from_timestamp(time as i64, 0)
                                    .unwrap_or_else(|| Utc::now())
                            } else {
                                Utc::now()
                            }
                        } else {
                            Utc::now()
                        };

                    let was_updated = self.update_transaction_status(
                        txid,
                        block_height,
                        block_time,
                        current_height,
                    )?;

                    if was_updated {
                        let _ = self.mark_spent_notes_for_confirmed_transactions();
                    }

                    return Ok(was_updated);
                }
                Ok(false)
            }
            Err(_) => Ok(false),
        }
    }

    pub async fn check_all_pending_transactions(
        &self,
        zebra_client: &crate::zebra_integration::ZebraClient,
    ) -> NozyResult<usize> {
        let pending = self.get_transactions_needing_confirmation();
        let mut updated_count = 0;

        for tx in pending {
            if self
                .check_transaction_confirmation(zebra_client, &tx.txid)
                .await?
            {
                updated_count += 1;
            }

            tokio::time::sleep(tokio::time::Duration::from_millis(100)).await;
        }

        if updated_count > 0 {
            let _ = self.mark_spent_notes_for_confirmed_transactions();
        }

        Ok(updated_count)
    }

    /// Mark pending pilot txs as expired when chain tip passes `expiry_height` without confirmation.
    pub async fn check_expired_pending_transactions(
        &self,
        zebra_client: &crate::zebra_integration::ZebraClient,
    ) -> NozyResult<usize> {
        use crate::notes::release_wallet_notes_by_nullifier_hex;

        let current_height = zebra_client.get_block_count().await.unwrap_or(0);
        let expired_candidates: Vec<(String, Vec<String>)> = {
            let transactions = self
                .transactions
                .lock()
                .map_err(|e| NozyError::Storage(format!("Mutex poisoned: {}", e)))?;
            transactions
                .values()
                .filter(|tx| {
                    tx.status == TransactionStatus::Pending
                        && tx.expiry_height.is_some_and(|exp| current_height > exp)
                })
                .map(|tx| (tx.txid.clone(), tx.spent_note_ids.clone()))
                .collect()
        };

        let mut expired_count = 0usize;
        for (txid, spent_note_ids) in expired_candidates {
            match zebra_client.get_transaction_info(&txid).await {
                Ok(info) => {
                    if info.block_height.is_some() {
                        let _ = self
                            .check_transaction_confirmation(zebra_client, &txid)
                            .await?;
                        continue;
                    }
                    // Node still reports the tx (e.g. mempool); do not expire.
                    continue;
                }
                Err(crate::error::NozyError::InvalidOperation(msg))
                    if msg.contains("No transaction") =>
                {
                    // Fall through to mark expired.
                }
                Err(_) => {
                    // RPC error: skip rather than falsely expiring a mined tx.
                    continue;
                }
            }

            let marked = self.mark_transaction_expired(&txid)?;
            if marked {
                let _ = release_wallet_notes_by_nullifier_hex(&spent_note_ids);
                expired_count += 1;
            }
        }

        if expired_count > 0 {
            crate::pilot_metrics::record_expired_unmined(expired_count);
        }

        Ok(expired_count)
    }

    pub fn mark_transaction_expired(&self, txid: &str) -> NozyResult<bool> {
        let mut updated = false;
        {
            let mut transactions = self
                .transactions
                .lock()
                .map_err(|e| NozyError::Storage(format!("Mutex poisoned: {}", e)))?;
            if let Some(tx) = transactions.get_mut(txid) {
                if tx.status == TransactionStatus::Pending {
                    tx.mark_expired();
                    updated = true;
                }
            }
        }

        if updated {
            self.save_transactions()?;
        }

        Ok(updated)
    }

    pub fn get_transaction_record(&self, txid: &str) -> Option<SentTransactionRecord> {
        self.transactions
            .lock()
            .ok()
            .and_then(|transactions| transactions.get(txid).cloned())
    }

    pub async fn update_confirmations(
        &self,
        zebra_client: &crate::zebra_integration::ZebraClient,
    ) -> NozyResult<usize> {
        let current_height = zebra_client.get_block_count().await.unwrap_or(0);
        let mut updated_count = 0;

        {
            let mut transactions = self
                .transactions
                .lock()
                .map_err(|e| NozyError::Storage(format!("Mutex poisoned: {}", e)))?;
            for tx in transactions.values_mut() {
                if let Some(block_height) = tx.block_height {
                    let new_confirmations = current_height.saturating_sub(block_height) + 1;
                    if new_confirmations != tx.confirmations {
                        tx.confirmations = new_confirmations;
                        updated_count += 1;
                    }
                }
            }
        }

        if updated_count > 0 {
            self.save_transactions()?;
        }

        Ok(updated_count)
    }

    pub fn mark_spent_notes_for_confirmed_transactions(&self) -> NozyResult<usize> {
        use crate::notes::{load_wallet_notes, save_wallet_notes};

        let confirmed_txs: Vec<(String, Vec<String>)> = {
            self.transactions.lock()
                .map_err(|e| {
                    eprintln!("Warning: Mutex poisoned in mark_spent_notes_for_confirmed_transactions: {}", e);
                })
                .ok()
                .map(|transactions| transactions
                    .values()
                    .filter(|tx| tx.status == TransactionStatus::Confirmed)
                    .map(|tx| (tx.txid.clone(), tx.spent_note_ids.clone()))
                    .collect())
                .unwrap_or_default()
        };

        if confirmed_txs.is_empty() {
            return Ok(0);
        }

        let mut notes = load_wallet_notes()?;

        let spent_nullifiers: std::collections::HashSet<Vec<u8>> = confirmed_txs
            .iter()
            .flat_map(|(_, note_ids)| note_ids.iter())
            .filter_map(|note_id_hex| hex::decode(note_id_hex).ok())
            .collect();

        let mut marked_count = 0;
        for note in &mut notes {
            if !note.spent && spent_nullifiers.contains(&note.nullifier_bytes) {
                note.spent = true;
                marked_count += 1;
            }
        }

        if marked_count > 0 {
            save_wallet_notes(&notes)?;
        }

        Ok(marked_count)
    }

    pub fn mark_transaction_failed(&self, txid: &str) -> NozyResult<bool> {
        let mut updated = false;
        {
            let mut transactions = self
                .transactions
                .lock()
                .map_err(|e| NozyError::Storage(format!("Mutex poisoned: {}", e)))?;
            if let Some(tx) = transactions.get_mut(txid) {
                tx.mark_failed();
                updated = true;
            }
        }

        if updated {
            self.save_transactions()?;
        }

        Ok(updated)
    }

    pub fn remove_transaction(&self, txid: &str) -> NozyResult<bool> {
        let removed = {
            let mut transactions = self
                .transactions
                .lock()
                .map_err(|e| NozyError::Storage(format!("Mutex poisoned: {}", e)))?;
            transactions.remove(txid).is_some()
        };

        if removed {
            self.save_transactions()?;
        }

        Ok(removed)
    }

    pub fn count(&self) -> usize {
        self.transactions
            .lock()
            .map_err(|e| {
                eprintln!("Warning: Mutex poisoned in count: {}", e);
            })
            .ok()
            .map(|transactions| transactions.len())
            .unwrap_or(0)
    }

    pub fn query_transactions(
        &self,
        status_filter: Option<TransactionStatus>,
        min_amount: Option<u64>,
        max_amount: Option<u64>,
        start_date: Option<DateTime<Utc>>,
        end_date: Option<DateTime<Utc>>,
        recipient_filter: Option<&str>,
    ) -> Vec<SentTransactionRecord> {
        let transactions = self
            .transactions
            .lock()
            .map_err(|e| {
                eprintln!("Warning: Mutex poisoned in query_transactions: {}", e);
            })
            .ok();

        if let Some(transactions) = transactions {
            transactions
                .values()
                .filter(|tx| {
                    if let Some(ref status) = status_filter {
                        if tx.status != *status {
                            return false;
                        }
                    }

                    if let Some(min) = min_amount {
                        if tx.amount_zatoshis < min {
                            return false;
                        }
                    }
                    if let Some(max) = max_amount {
                        if tx.amount_zatoshis > max {
                            return false;
                        }
                    }

                    if let Some(start) = start_date {
                        if tx.created_at < start {
                            return false;
                        }
                    }
                    if let Some(end) = end_date {
                        if tx.created_at > end {
                            return false;
                        }
                    }

                    if let Some(recipient) = recipient_filter {
                        if !tx.recipient_address.contains(recipient) {
                            return false;
                        }
                    }

                    true
                })
                .cloned()
                .collect()
        } else {
            Vec::new()
        }
    }

    pub fn get_transactions_sorted(&self, limit: Option<usize>) -> Vec<SentTransactionRecord> {
        let mut transactions = self.get_all_transactions();
        transactions.sort_by(|a, b| b.created_at.cmp(&a.created_at));

        if let Some(limit) = limit {
            transactions.truncate(limit);
        }

        transactions
    }

    pub fn get_transactions_by_recipient(&self, recipient: &str) -> Vec<SentTransactionRecord> {
        self.query_transactions(None, None, None, None, None, Some(recipient))
    }

    pub fn get_transactions_in_range(
        &self,
        start: DateTime<Utc>,
        end: DateTime<Utc>,
    ) -> Vec<SentTransactionRecord> {
        self.query_transactions(None, None, None, Some(start), Some(end), None)
    }

    pub fn get_total_sent_in_range(&self, start: DateTime<Utc>, end: DateTime<Utc>) -> u64 {
        self.get_transactions_in_range(start, end)
            .iter()
            .map(|tx| tx.amount_zatoshis)
            .sum()
    }

    pub fn get_statistics(&self) -> TransactionStatistics {
        let transactions = self
            .transactions
            .lock()
            .map_err(|e| {
                eprintln!("Warning: Mutex poisoned in get_statistics: {}", e);
            })
            .ok();

        if let Some(transactions) = transactions {
            let total_count = transactions.len();
            let pending_count = transactions
                .values()
                .filter(|tx| tx.status == TransactionStatus::Pending)
                .count();
            let confirmed_count = transactions
                .values()
                .filter(|tx| tx.status == TransactionStatus::Confirmed)
                .count();
            let failed_count = transactions
                .values()
                .filter(|tx| tx.status == TransactionStatus::Failed)
                .count();

            let total_sent: u64 = transactions.values().map(|tx| tx.amount_zatoshis).sum();
            let total_fees: u64 = transactions.values().map(|tx| tx.fee_zatoshis).sum();

            TransactionStatistics {
                total_count,
                pending_count,
                confirmed_count,
                failed_count,
                total_sent_zatoshis: total_sent,
                total_fees_zatoshis: total_fees,
            }
        } else {
            TransactionStatistics {
                total_count: 0,
                pending_count: 0,
                confirmed_count: 0,
                failed_count: 0,
                total_sent_zatoshis: 0,
                total_fees_zatoshis: 0,
            }
        }
    }
}

#[derive(Debug, Clone)]
pub struct TransactionStatistics {
    pub total_count: usize,
    pub pending_count: usize,
    pub confirmed_count: usize,
    pub failed_count: usize,
    pub total_sent_zatoshis: u64,
    pub total_fees_zatoshis: u64,
}
