//! Diversified deposit addresses for one wallet seed.
//!
//! Wallet creation still shows diversifier 0. Each later issue call returns the
//! next Orchard diversified unified address on the same account. Scan already
//! trial-decrypts every diversifier with the account incoming viewing key, so a
//! payment with an empty memo still credits the main balance and can be matched
//! to the address that received it.

use crate::error::{NozyError, NozyResult};
use crate::hd_wallet::{unified_addresses_share_orchard_receiver, HDWallet};
use crate::paths::get_wallet_data_dir;
use chrono::Utc;
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::PathBuf;
use std::sync::Mutex;
use zcash_protocol::consensus::NetworkType;

/// Personal deposit diversifiers start at 1 so index 0 stays the default receive address.
const PERSONAL_DIVERSIFIER_START: u32 = 1;
/// Business invoices use account 1 from diversifier 1; gift cards start at 1_000_000.
const BUSINESS_DIVERSIFIER_START: u32 = 2_000_000;

static STORE_LOCK: Mutex<()> = Mutex::new(());

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct IssuedDepositAddress {
    pub address: String,
    pub account: u32,
    pub diversifier_index: u32,
    pub created_at: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
struct AccountCursor {
    account: u32,
    next_diversifier: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
struct DepositAddressStore {
    cursors: Vec<AccountCursor>,
    addresses: Vec<IssuedDepositAddress>,
}

impl DepositAddressStore {
    fn path() -> PathBuf {
        get_wallet_data_dir().join("deposit_addresses.json")
    }

    fn load() -> NozyResult<Self> {
        let path = Self::path();
        if !path.exists() {
            return Ok(Self::default());
        }
        let raw = fs::read_to_string(&path)
            .map_err(|e| NozyError::Storage(format!("Failed to read deposit addresses: {e}")))?;
        serde_json::from_str(&raw)
            .map_err(|e| NozyError::Storage(format!("Corrupt deposit address store: {e}")))
    }

    fn save(&self) -> NozyResult<()> {
        let path = Self::path();
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(|e| {
                NozyError::Storage(format!("Failed to create deposit address dir: {e}"))
            })?;
        }
        let json = serde_json::to_string_pretty(self).map_err(|e| {
            NozyError::Storage(format!("Failed to serialize deposit addresses: {e}"))
        })?;
        fs::write(&path, json)
            .map_err(|e| NozyError::Storage(format!("Failed to write deposit addresses: {e}")))?;
        Ok(())
    }

    fn next_diversifier(&self, account: u32) -> u32 {
        self.cursors
            .iter()
            .find(|cursor| cursor.account == account)
            .map(|cursor| cursor.next_diversifier)
            .unwrap_or_else(|| diversifier_start(account))
    }

    fn set_next_diversifier(&mut self, account: u32, next: u32) {
        if let Some(cursor) = self
            .cursors
            .iter_mut()
            .find(|cursor| cursor.account == account)
        {
            cursor.next_diversifier = next;
        } else {
            self.cursors.push(AccountCursor {
                account,
                next_diversifier: next,
            });
        }
    }
}

fn diversifier_start(account: u32) -> u32 {
    if account == 1 {
        BUSINESS_DIVERSIFIER_START
    } else {
        PERSONAL_DIVERSIFIER_START
    }
}

fn network_from_config() -> NetworkType {
    if crate::load_config().network == "testnet" {
        NetworkType::Test
    } else {
        NetworkType::Main
    }
}

fn normalize_label(label: Option<String>) -> Option<String> {
    label.and_then(|value| {
        let trimmed = value.trim();
        if trimmed.is_empty() {
            None
        } else {
            Some(trimmed.to_string())
        }
    })
}

fn record_address(
    store: &mut DepositAddressStore,
    issued: IssuedDepositAddress,
) -> IssuedDepositAddress {
    if let Some(existing) = store.addresses.iter_mut().find(|entry| {
        entry.account == issued.account && entry.diversifier_index == issued.diversifier_index
    }) {
        if existing.label.is_none() {
            existing.label = issued.label.clone();
        }
        return existing.clone();
    }
    store.addresses.push(issued.clone());
    issued
}

/// Record the default receive address (diversifier 0) if it is not already stored.
pub fn ensure_default_deposit_address(
    wallet: &HDWallet,
    account: u32,
    network: NetworkType,
) -> NozyResult<IssuedDepositAddress> {
    let _guard = STORE_LOCK
        .lock()
        .map_err(|_| NozyError::Storage("Deposit address store lock poisoned".into()))?;
    let mut store = DepositAddressStore::load()?;
    if let Some(existing) = store
        .addresses
        .iter()
        .find(|entry| entry.account == account && entry.diversifier_index == 0)
        .cloned()
    {
        return Ok(existing);
    }
    let address = wallet.generate_orchard_address(account, 0, network)?;
    let issued = record_address(
        &mut store,
        IssuedDepositAddress {
            address,
            account,
            diversifier_index: 0,
            created_at: Utc::now().to_rfc3339(),
            label: None,
        },
    );
    store.save()?;
    Ok(issued)
}

/// Issue the next diversified address on `account` and persist it.
pub fn issue_next_deposit_address(
    wallet: &HDWallet,
    account: u32,
    network: NetworkType,
    label: Option<String>,
) -> NozyResult<IssuedDepositAddress> {
    ensure_default_deposit_address(wallet, account, network)?;
    let _guard = STORE_LOCK
        .lock()
        .map_err(|_| NozyError::Storage("Deposit address store lock poisoned".into()))?;
    let mut store = DepositAddressStore::load()?;
    let diversifier_index = store.next_diversifier(account);
    let address = wallet.generate_orchard_address(account, diversifier_index, network)?;
    let issued = record_address(
        &mut store,
        IssuedDepositAddress {
            address,
            account,
            diversifier_index,
            created_at: Utc::now().to_rfc3339(),
            label: normalize_label(label),
        },
    );
    store.set_next_diversifier(account, diversifier_index.saturating_add(1));
    store.save()?;
    Ok(issued)
}

/// Issued addresses for this wallet, default receive address first.
pub fn list_deposit_addresses(account: Option<u32>) -> NozyResult<Vec<IssuedDepositAddress>> {
    let _guard = STORE_LOCK
        .lock()
        .map_err(|_| NozyError::Storage("Deposit address store lock poisoned".into()))?;
    let mut addresses = DepositAddressStore::load()?.addresses;
    if let Some(account) = account {
        addresses.retain(|entry| entry.account == account);
    }
    addresses.sort_by(|a, b| {
        a.account
            .cmp(&b.account)
            .then(a.diversifier_index.cmp(&b.diversifier_index))
    });
    Ok(addresses)
}

/// True when `query` is the same Orchard receiver as one of `candidates`.
pub fn deposit_address_matches(query: &str, candidates: &[String]) -> bool {
    let query = query.trim();
    if query.is_empty() {
        return false;
    }
    candidates
        .iter()
        .any(|candidate| unified_addresses_share_orchard_receiver(query, candidate))
}

/// History filter: keep received deposits paid to `query`.
pub fn history_view_matches_deposit_address(
    view: &crate::transaction_history::TransactionView,
    query: &str,
) -> bool {
    use crate::transaction_history::TransactionType;
    match view.transaction_type {
        TransactionType::Received | TransactionType::Mixed => {
            deposit_address_matches(query, &view.my_addresses)
        }
        TransactionType::Sent | TransactionType::Change => false,
    }
}

/// Convenience wrappers that read the active network from config.
pub fn ensure_default_deposit_address_from_config(
    wallet: &HDWallet,
    account: u32,
) -> NozyResult<IssuedDepositAddress> {
    ensure_default_deposit_address(wallet, account, network_from_config())
}

pub fn issue_next_deposit_address_from_config(
    wallet: &HDWallet,
    account: u32,
    label: Option<String>,
) -> NozyResult<IssuedDepositAddress> {
    issue_next_deposit_address(wallet, account, network_from_config(), label)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::paths::with_wallet_data_dir;
    use std::time::{SystemTime, UNIX_EPOCH};
    use zcash_protocol::consensus::NetworkType;

    const TEST_MNEMONIC: &str = "abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon about";

    fn temp_dir(label: &str) -> std::path::PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        std::env::temp_dir().join(format!("nozy_deposit_{label}_{nanos}"))
    }

    #[test]
    fn first_issue_keeps_default_then_rotates() {
        let dir = temp_dir("rotate");
        let _ = std::fs::create_dir_all(&dir);
        with_wallet_data_dir(&dir, || {
            let wallet = HDWallet::from_mnemonic(TEST_MNEMONIC).expect("wallet");
            let default =
                ensure_default_deposit_address(&wallet, 0, NetworkType::Main).expect("default");
            assert_eq!(default.diversifier_index, 0);
            let first =
                issue_next_deposit_address(&wallet, 0, NetworkType::Main, Some("gleyo-1".into()))
                    .expect("first");
            let second =
                issue_next_deposit_address(&wallet, 0, NetworkType::Main, None).expect("second");
            assert_eq!(first.diversifier_index, 1);
            assert_eq!(second.diversifier_index, 2);
            assert_ne!(default.address, first.address);
            assert_ne!(first.address, second.address);
            assert_eq!(first.label.as_deref(), Some("gleyo-1"));
            let listed = list_deposit_addresses(Some(0)).expect("list");
            assert_eq!(listed.len(), 3);
            assert!(deposit_address_matches(
                &first.address,
                &[first.address.clone()]
            ));
            assert!(!deposit_address_matches(
                &first.address,
                &[second.address.clone()]
            ));
        });
    }

    #[test]
    fn business_deposit_diversifiers_skip_invoice_and_gift_card_range() {
        let dir = temp_dir("business");
        let _ = std::fs::create_dir_all(&dir);
        with_wallet_data_dir(&dir, || {
            let wallet = HDWallet::from_mnemonic(TEST_MNEMONIC).expect("wallet");
            let issued =
                issue_next_deposit_address(&wallet, 1, NetworkType::Main, None).expect("business");
            assert_eq!(issued.diversifier_index, BUSINESS_DIVERSIFIER_START);
        });
    }
}
