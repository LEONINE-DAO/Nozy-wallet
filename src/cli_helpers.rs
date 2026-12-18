use crate::error::{NozyError, NozyResult};
use crate::fee_policy::{
    estimate_orchard_batch_fee_zatoshis, estimate_orchard_send_fee_zatoshis, PilotSendOptions,
};
use crate::{load_config, HDWallet, NoteScanner, PaymentOutput, WalletStorage, ZebraClient};
use dialoguer::Password;
pub fn cached_unspent_balance_zatoshis() -> NozyResult<u64> {
    use crate::notes::{load_wallet_notes, wallet_unspent_balance_zatoshis};

    Ok(wallet_unspent_balance_zatoshis(&load_wallet_notes()?))
}

/// Orchard shielded balance from cache, with pending outbound sends subtracted for spendable amount.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WalletBalanceSnapshot {
    pub confirmed_zatoshis: u64,
    pub pending_zatoshis: u64,
    pub available_zatoshis: u64,
    pub unspent_note_count: usize,
    /// Quiet legacy Sapling unspent (Phase 2). Not included in confirmed/available.
    pub sapling_unspent_zatoshis: u64,
    pub orchard_unspent_zatoshis: u64,
    pub ironwood_unspent_zatoshis: u64,
    /// Largest unspent Ironwood note. Sends can spend only one Ironwood note today.
    pub ironwood_max_note_zatoshis: u64,
}

/// Load confirmed, pending, and available shielded balance from local wallet state.
pub fn wallet_balance_snapshot() -> NozyResult<WalletBalanceSnapshot> {
    use crate::notes::{
        load_wallet_notes, reconcile_wallet_spends_from_local_state,
        wallet_unspent_balance_zatoshis,
    };
    use crate::paths::get_wallet_data_dir;
    use crate::shielded_pool::ShieldedPool;
    use crate::transaction_history::SentTransactionStorage;
    use std::collections::HashSet;

    let _ = reconcile_wallet_spends_from_local_state();

    let notes_path = get_wallet_data_dir().join("notes.json");
    let notes = if notes_path.exists() {
        load_wallet_notes()?
    } else {
        Vec::new()
    };

    let confirmed_zatoshis = wallet_unspent_balance_zatoshis(&notes);
    let unspent_note_count = notes.iter().filter(|note| !note.spent).count();
    let orchard_unspent_zatoshis = notes
        .iter()
        .filter(|note| !note.spent && note.pool == ShieldedPool::Orchard)
        .map(|note| note.value)
        .sum();
    let ironwood_unspent_zatoshis = notes
        .iter()
        .filter(|note| !note.spent && note.pool == ShieldedPool::Ironwood)
        .map(|note| note.value)
        .sum();
    let ironwood_max_note_zatoshis = notes
        .iter()
        .filter(|note| !note.spent && note.pool == ShieldedPool::Ironwood)
        .map(|note| note.value)
        .max()
        .unwrap_or(0);
    let sapling_unspent_zatoshis = crate::sapling_scan::load_sapling_notes()
        .map(|n| crate::sapling_scan::sapling_unspent_balance_zatoshis(&n))
        .unwrap_or(0);
    let (pending_zatoshis, pending_tx_ids) = SentTransactionStorage::new()
        .map(|storage| {
            let pending = storage.get_pending_transactions();
            let total = pending
                .iter()
                .map(|tx| tx.amount_zatoshis.saturating_add(tx.fee_zatoshis))
                .sum::<u64>();
            let ids = pending.iter().map(|tx| tx.txid.clone()).collect::<Vec<_>>();
            (total, ids)
        })
        .unwrap_or((0, Vec::new()));
    let pending_txid_set: HashSet<&str> = pending_tx_ids.iter().map(String::as_str).collect();
    let pending_spent_input_zatoshis = notes
        .iter()
        .filter(|note| {
            note.spent
                && note
                    .spent_in_txid
                    .as_deref()
                    .is_some_and(|txid| pending_txid_set.contains(txid))
        })
        .map(|note| note.value)
        .sum::<u64>();
    let effective_confirmed_zatoshis =
        confirmed_zatoshis.saturating_add(pending_spent_input_zatoshis);
    let available_zatoshis = effective_confirmed_zatoshis.saturating_sub(pending_zatoshis);

    Ok(WalletBalanceSnapshot {
        confirmed_zatoshis: effective_confirmed_zatoshis,
        pending_zatoshis,
        available_zatoshis,
        unspent_note_count,
        sapling_unspent_zatoshis,
        orchard_unspent_zatoshis,
        ironwood_unspent_zatoshis,
        ironwood_max_note_zatoshis,
    })
}

pub fn format_insufficient_funds_message(
    available_zat: u64,
    amount_zat: u64,
    fee_zat: u64,
) -> String {
    let need = amount_zat.saturating_add(fee_zat);
    format!(
        "Insufficient funds: need {:.8} ZEC (amount + fee), have {:.8} ZEC",
        need as f64 / 100_000_000.0,
        available_zat as f64 / 100_000_000.0,
    )
}

pub fn is_insufficient_funds_error(err: &str) -> bool {
    err.contains("Insufficient Orchard funds") || err.contains("Insufficient funds")
}

pub fn is_zebra_unavailable_error(err: &str) -> bool {
    err.contains("Failed to connect to Zebra")
        || err.contains("Connection failed to")
        || err.contains("Is Zebra running")
        || err.contains("Remote Zebra RPC blocked")
        || err.contains("privacy proxy configuration is invalid")
}

/// Structured connect-phase code for API clients (sync, test-zebra, send).
pub fn zebra_connect_api_code(err: &str) -> &'static str {
    let m = err.to_ascii_lowercase();
    if m.contains("remote zebra rpc blocked") || m.contains("privacy policy active") {
        "PRIVACY_POLICY_BLOCKED"
    } else if m.contains("privacy proxy") || m.contains("invalid privacy proxy") {
        "TOR_PROXY_UNREACHABLE"
    } else if m.contains("failed to connect to zebra")
        || m.contains("connection failed to")
        || m.contains("is zebra running")
    {
        "ZEBRA_RPC_UNREACHABLE"
    } else {
        "ZEBRA_RPC_ERROR"
    }
}

/// ZIP-317 client-side fee for an Orchard send (Zebrad does not implement `estimatefee`).
///
/// The marginal fee follows ZIP 2009: 5,000 zats/action until mainnet block 3,590,000,
/// then 1,000. Nozy multiplies that conventional fee by 4.
pub async fn estimate_transaction_fee_for_send(
    zebra_client: &ZebraClient,
    memo: Option<&[u8]>,
    _priority: bool,
) -> u64 {
    let block = zebra_client.fee_block_for_next_block().await;
    let fee_zatoshis = estimate_orchard_send_fee_zatoshis(memo, true, block);
    let schedule = if block.zip2009_active() {
        "ZIP-2009"
    } else {
        "ZIP-317"
    };
    println!(
        "💰 Estimated fee ({schedule} ×4, marginal {} zats, block {}): {:.8} ZEC ({fee_zatoshis} zats)",
        block.marginal_fee(),
        block.height,
        fee_zatoshis as f64 / 100_000_000.0
    );
    fee_zatoshis
}

/// Back-compat alias; NozyWallet always uses the priority fee.
pub async fn estimate_transaction_fee(zebra_client: &ZebraClient) -> u64 {
    estimate_transaction_fee_for_send(zebra_client, None, true).await
}

pub async fn load_wallet() -> NozyResult<(HDWallet, WalletStorage)> {
    use crate::paths::get_wallet_data_dir;
    let storage = WalletStorage::with_xdg_dir();

    let wallet_path = get_wallet_data_dir().join("wallet.dat");
    if !wallet_path.exists() {
        return Err(NozyError::Storage(
            "No wallet found. Use 'nozy new' or 'nozy restore' to create a wallet first."
                .to_string(),
        ));
    }

    if let Ok(wallet) = storage.load_wallet("").await {
        crate::notes_vault::unlock_notes_vault("")?;
        return Ok((wallet, storage));
    }

    let password = Password::new()
        .with_prompt("Enter wallet password")
        .interact()
        .map_err(|e| NozyError::InvalidOperation(format!("Password input error: {}", e)))?;

    let wallet = storage.load_wallet(&password).await?;
    crate::notes_vault::unlock_notes_vault(&password)?;
    Ok((wallet, storage))
}

pub async fn scan_notes_for_sending(
    wallet: &HDWallet,
    zebra_url: &str,
) -> NozyResult<Vec<crate::SpendableNote>> {
    use crate::notes::load_spendable_notes_from_wallet;
    use crate::paths::get_wallet_data_dir;
    use crate::send_readiness::ensure_cached_witness_fresh_for_send;
    use crate::wallet_sync::MAINNET_DEFAULT_SCAN_START;

    let mut config = load_config();
    config.zebra_url = zebra_url.to_string();
    let zebra_client = ZebraClient::from_config(&config);
    let chain_tip = zebra_client.get_best_block_height().await?;
    let cached_notes = crate::notes::load_wallet_notes().unwrap_or_default();
    let ironwood_witness_incomplete = cached_notes.iter().any(|n| {
        !n.spent
            && n.pool == crate::shielded_pool::ShieldedPool::Ironwood
            && !n.witness_hex_for_pool().is_some_and(|w| !w.is_empty())
    });
    if ironwood_witness_incomplete {
        // Multi-block scan_notes does not track Ironwood witnesses. Rebuild from each
        // note's discovery height, then reuse the normal spendable-note loader.
        let mut notes = cached_notes;
        crate::ironwood_tx::rebuild_ironwood_witnesses_from_discovery(
            wallet,
            &zebra_client,
            &mut notes,
            chain_tip,
        )
        .await?;
        crate::notes::save_wallet_notes(&notes)?;
        return load_spendable_notes_from_wallet(wallet);
    }

    ensure_cached_witness_fresh_for_send(&cached_notes, chain_tip)?;

    // Fast path: reuse persisted notes + witnesses from sync (witness catch-up at spend time).
    if let Ok(cached) = load_spendable_notes_from_wallet(&wallet) {
        if !cached.is_empty() {
            return Ok(cached);
        }
    }

    let mut config = load_config();
    config.zebra_url = zebra_url.to_string();
    let zebra_client = ZebraClient::from_config(&config);
    let tip_height = zebra_client.get_block_count().await?;

    // Fallback scan only when cache is empty.
    const SEND_SCAN_REWIND_BLOCKS: u32 = 100;
    const SEND_SCAN_WIDE_FALLBACK_BLOCKS: u32 = 500_000;
    const SEND_SCAN_MAINNET_FLOOR: u32 = 3_276_000;

    let cached_notes = crate::notes::load_wallet_notes().unwrap_or_default();
    let start_height = if let Some(earliest) = cached_notes
        .iter()
        .filter(|n| !n.spent)
        .map(|n| n.block_height)
        .min()
    {
        earliest.saturating_sub(SEND_SCAN_REWIND_BLOCKS)
    } else if let Some(last) = config.last_scan_height {
        last.saturating_add(1)
            .saturating_sub(SEND_SCAN_REWIND_BLOCKS)
    } else {
        tip_height
            .saturating_sub(SEND_SCAN_WIDE_FALLBACK_BLOCKS)
            .max(if config.network == "testnet" {
                1
            } else {
                MAINNET_DEFAULT_SCAN_START
            })
            .min(SEND_SCAN_MAINNET_FLOOR)
    }
    .min(tip_height);

    let notes_path = get_wallet_data_dir().join("notes.json");
    let mut note_scanner = if notes_path.exists() {
        NoteScanner::with_index_file(wallet, zebra_client.clone(), &notes_path)?
    } else {
        NoteScanner::new(wallet, zebra_client.clone())
    };
    let (_result, spendable) = note_scanner
        .scan_notes(Some(start_height), Some(tip_height))
        .await?;
    Ok(spendable)
}

pub async fn build_and_broadcast_transaction(
    zebra_client: &ZebraClient,
    spendable_notes: &[crate::SpendableNote],
    recipient: &str,
    amount_zatoshis: u64,
    fee_zatoshis: Option<u64>,
    memo: Option<&[u8]>,
    enable_broadcast: bool,
    zebra_url: &str,
    pilot: PilotSendOptions,
) -> NozyResult<String> {
    let fee_zatoshis = if let Some(fee) = fee_zatoshis {
        // Never allow underpayment vs mandatory ZIP-317 ×4 (legacy callers used 10_000).
        let block = zebra_client.fee_block_for_next_block().await;
        let min = estimate_orchard_send_fee_zatoshis(memo, true, block);
        fee.max(min)
    } else {
        estimate_transaction_fee_for_send(zebra_client, memo, pilot.priority).await
    };
    use crate::transaction_history::{SentTransactionRecord, SentTransactionStorage};
    use crate::ZcashTransactionBuilder;

    let mut tx_builder = ZcashTransactionBuilder::new();
    tx_builder.set_zebra_url(zebra_url);

    if enable_broadcast {
        tx_builder.enable_mainnet_broadcast();
    }

    crate::orchard_tx::warm_orchard_proving_key();

    let transaction = tx_builder
        .build_and_broadcast_send_transaction(
            zebra_client,
            spendable_notes,
            recipient,
            amount_zatoshis,
            fee_zatoshis,
            memo,
            pilot,
        )
        .await?;

    use crate::privacy_ui::show_transaction_privacy_summary;
    show_transaction_privacy_summary();

    if enable_broadcast {
        use crate::privacy_ui::show_privacy_badge;
        show_privacy_badge();
        println!("✅ Transaction broadcast successfully!");
        println!("🆔 Network TXID: {}", transaction.txid);

        let tx_storage = SentTransactionStorage::new()?;
        let spent_note_ids = transaction.spent_note_ids();
        if !spent_note_ids.is_empty() {
            if let Err(e) = crate::notes::mark_wallet_notes_spent_by_nullifier_hex(
                &spent_note_ids,
                Some(&transaction.txid),
            ) {
                eprintln!("Warning: could not mark spent notes locally: {e}");
            }
        }

        let mut tx_record = SentTransactionRecord::new_pilot(
            transaction.txid.clone(),
            recipient.to_string(),
            amount_zatoshis,
            transaction.fee_zatoshis,
            memo.map(|m| m.to_vec()),
            spent_note_ids,
            pilot.priority,
            transaction.expiry_height,
        );
        tx_record.mark_broadcast();
        tx_storage.save_transaction(tx_record)?;
        if pilot.priority {
            crate::pilot_metrics::record_priority_send();
        }

        println!("📝 Transaction saved to history - will track confirmations");

        Ok(transaction.txid)
    } else {
        Err(NozyError::InvalidOperation(
            "Broadcasting disabled".to_string(),
        ))
    }
}

/// Raw recipient entry parsed from `--to` or a CSV/JSON batch payment file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BatchPaymentInput {
    pub recipient: String,
    pub amount_zatoshis: u64,
    pub memo: Option<String>,
}

/// Parse a decimal ZEC string (up to 8 fractional digits) into zatoshis without float drift.
pub fn parse_zec_str_to_zatoshis(raw: &str) -> NozyResult<u64> {
    const MAX_ZEC_ZATOSHIS: u64 = 21_000_000 * 100_000_000;
    let s = raw.trim();
    if s.is_empty() || s.starts_with('-') || s.starts_with('+') {
        return Err(NozyError::InvalidInput(format!(
            "Invalid ZEC amount '{raw}': expected a positive decimal number"
        )));
    }
    let (whole_str, frac_str) = match s.split_once('.') {
        Some((w, f)) => {
            if f.contains('.') || f.is_empty() {
                return Err(NozyError::InvalidInput(format!(
                    "Invalid ZEC amount '{raw}'"
                )));
            }
            (w, f)
        }
        None => (s, ""),
    };
    if whole_str.is_empty()
        || !whole_str.bytes().all(|b| b.is_ascii_digit())
        || !frac_str.bytes().all(|b| b.is_ascii_digit())
    {
        return Err(NozyError::InvalidInput(format!(
            "Invalid ZEC amount '{raw}'"
        )));
    }
    if frac_str.len() > 8 {
        return Err(NozyError::InvalidInput(format!(
            "Invalid ZEC amount '{raw}': maximum 8 decimal places"
        )));
    }
    let whole: u64 = whole_str
        .parse()
        .map_err(|_| NozyError::InvalidInput(format!("ZEC amount '{raw}' is out of range")))?;
    let mut frac_padded = String::with_capacity(8);
    frac_padded.push_str(frac_str);
    while frac_padded.len() < 8 {
        frac_padded.push('0');
    }
    let frac: u64 = frac_padded
        .parse()
        .map_err(|_| NozyError::InvalidInput(format!("Invalid ZEC amount '{raw}'")))?;
    let total = whole
        .checked_mul(100_000_000)
        .and_then(|v| v.checked_add(frac))
        .ok_or_else(|| NozyError::InvalidInput(format!("ZEC amount '{raw}' is out of range")))?;
    if total == 0 || total > MAX_ZEC_ZATOSHIS {
        return Err(NozyError::InvalidInput(format!(
            "ZEC amount '{raw}' must be greater than 0 and at most 21000000 ZEC"
        )));
    }
    Ok(total)
}

/// Parse one `--to RECIPIENT=AMOUNT[:MEMO]` CLI argument.
pub fn parse_batch_payment_spec(spec: &str) -> NozyResult<BatchPaymentInput> {
    let (recipient_raw, rest) = spec.split_once('=').ok_or_else(|| {
        NozyError::InvalidInput(format!(
            "Invalid --to entry '{spec}': expected RECIPIENT=AMOUNT or RECIPIENT=AMOUNT:MEMO"
        ))
    })?;
    let recipient = recipient_raw.trim();
    if recipient.is_empty() {
        return Err(NozyError::InvalidInput(format!(
            "Invalid --to entry '{spec}': recipient is empty"
        )));
    }
    let (amount_raw, memo) = match rest.split_once(':') {
        Some((amt, m)) => {
            let trimmed = m.trim();
            (
                amt,
                if trimmed.is_empty() {
                    None
                } else {
                    Some(trimmed.to_string())
                },
            )
        }
        None => (rest, None),
    };
    let amount_zatoshis = parse_zec_str_to_zatoshis(amount_raw)?;
    Ok(BatchPaymentInput {
        recipient: recipient.to_string(),
        amount_zatoshis,
        memo,
    })
}

/// Parse a batch payment file in either JSON array or CSV (`address,amount[,memo]`) format.
pub fn parse_batch_payment_content(
    content: &str,
    is_json_hint: bool,
) -> NozyResult<Vec<BatchPaymentInput>> {
    let trimmed = content.trim();
    if trimmed.is_empty() {
        return Err(NozyError::InvalidInput(
            "Batch payment file is empty.".into(),
        ));
    }
    if is_json_hint || trimmed.starts_with('[') {
        let items: Vec<serde_json::Value> = serde_json::from_str(trimmed).map_err(|e| {
            NozyError::InvalidInput(format!("Invalid JSON batch payment file: {e}"))
        })?;
        let mut out = Vec::with_capacity(items.len());
        for (idx, item) in items.iter().enumerate() {
            let pos = idx + 1;
            let obj = item.as_object().ok_or_else(|| {
                NozyError::InvalidInput(format!("JSON entry #{pos} must be an object"))
            })?;
            let recipient = obj
                .get("recipient")
                .or_else(|| obj.get("address"))
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| {
                    NozyError::InvalidInput(format!(
                        "JSON entry #{pos} is missing 'recipient' (or 'address')"
                    ))
                })?
                .to_string();
            let amount_zatoshis = if let Some(zats_val) = obj.get("amount_zatoshis") {
                let zats = zats_val.as_u64().ok_or_else(|| {
                    NozyError::InvalidInput(format!(
                        "JSON entry #{pos} 'amount_zatoshis' must be a positive integer"
                    ))
                })?;
                if zats == 0 || zats > 21_000_000 * 100_000_000 {
                    return Err(NozyError::InvalidInput(format!(
                        "JSON entry #{pos} 'amount_zatoshis' is out of range"
                    )));
                }
                zats
            } else if let Some(amt_val) = obj.get("amount").or_else(|| obj.get("amount_zec")) {
                if let Some(s) = amt_val.as_str() {
                    parse_zec_str_to_zatoshis(s)?
                } else if let Some(f) = amt_val.as_f64() {
                    crate::input_validation::zec_to_zatoshis_exact(f)?
                } else {
                    return Err(NozyError::InvalidInput(format!(
                        "JSON entry #{pos} 'amount' must be a number or decimal string"
                    )));
                }
            } else {
                return Err(NozyError::InvalidInput(format!(
                    "JSON entry #{pos} is missing 'amount' or 'amount_zatoshis'"
                )));
            };
            let memo = obj
                .get("memo")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(String::from);
            out.push(BatchPaymentInput {
                recipient,
                amount_zatoshis,
                memo,
            });
        }
        return Ok(out);
    }

    let mut out = Vec::new();
    for (line_idx, raw_line) in content.lines().enumerate() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let mut parts = line.splitn(3, ',');
        let col1 = parts.next().unwrap_or("").trim().trim_matches('"');
        if out.is_empty() && matches!(col1.to_ascii_lowercase().as_str(), "address" | "recipient") {
            continue;
        }
        let col2 = parts
            .next()
            .ok_or_else(|| {
                NozyError::InvalidInput(format!(
                    "CSV line {}: expected address,amount[,memo]",
                    line_idx + 1
                ))
            })?
            .trim()
            .trim_matches('"');
        if col1.is_empty() {
            return Err(NozyError::InvalidInput(format!(
                "CSV line {}: recipient is empty",
                line_idx + 1
            )));
        }
        let amount_zatoshis = parse_zec_str_to_zatoshis(col2)?;
        let memo = parts
            .next()
            .map(|m| {
                let t = m.trim();
                let unquoted = if t.len() >= 2 && t.starts_with('"') && t.ends_with('"') {
                    &t[1..t.len() - 1]
                } else {
                    t
                };
                unquoted.replace("\"\"", "\"")
            })
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());
        out.push(BatchPaymentInput {
            recipient: col1.to_string(),
            amount_zatoshis,
            memo,
        });
    }
    Ok(out)
}

/// Read and parse a CSV or JSON batch payment file from disk.
pub fn parse_batch_payment_file(path: &std::path::Path) -> NozyResult<Vec<BatchPaymentInput>> {
    let content = std::fs::read_to_string(path).map_err(|e| {
        NozyError::InvalidInput(format!(
            "Could not read batch file '{}': {e}",
            path.display()
        ))
    })?;
    let is_json = path
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("json"));
    parse_batch_payment_content(&content, is_json)
}

/// Build, broadcast, mark spent notes, and record a multi-recipient shielded transaction.
/// Returns `(txid, fee_zatoshis)`.
pub async fn build_and_broadcast_batch_transaction(
    zebra_client: &ZebraClient,
    spendable_notes: &[crate::SpendableNote],
    outputs: &[PaymentOutput],
    fee_zatoshis: Option<u64>,
    enable_broadcast: bool,
    zebra_url: &str,
    pilot: PilotSendOptions,
) -> NozyResult<(String, u64)> {
    if outputs.is_empty() {
        return Err(NozyError::InvalidInput(
            "Batch send requires at least one recipient.".into(),
        ));
    }
    let max_memo_len = outputs
        .iter()
        .filter_map(|o| o.memo.as_deref().map(<[u8]>::len))
        .max()
        .unwrap_or(0);
    let block = zebra_client.fee_block_for_next_block().await;
    let offered_fee = fee_zatoshis.unwrap_or_else(|| {
        estimate_orchard_batch_fee_zatoshis(outputs.len(), max_memo_len, true, block)
    });

    use crate::transaction_history::{SentTransactionRecord, SentTransactionStorage};
    use crate::ZcashTransactionBuilder;

    let mut tx_builder = ZcashTransactionBuilder::new();
    tx_builder.set_zebra_url(zebra_url);
    if enable_broadcast {
        tx_builder.enable_mainnet_broadcast();
    }

    crate::orchard_tx::warm_orchard_proving_key();

    let transaction = tx_builder
        .build_and_broadcast_batch_send_transaction(
            zebra_client,
            spendable_notes,
            outputs,
            offered_fee,
            pilot,
        )
        .await?;

    use crate::privacy_ui::show_transaction_privacy_summary;
    show_transaction_privacy_summary();

    if enable_broadcast {
        use crate::privacy_ui::show_privacy_badge;
        show_privacy_badge();
        println!("✅ Batch transaction broadcast successfully!");
        println!("🆔 Network TXID: {}", transaction.txid);

        let tx_storage = SentTransactionStorage::new()?;
        let spent_note_ids = transaction.spent_note_ids();
        if !spent_note_ids.is_empty() {
            if let Err(e) = crate::notes::mark_wallet_notes_spent_by_nullifier_hex(
                &spent_note_ids,
                Some(&transaction.txid),
            ) {
                eprintln!("Warning: could not mark spent notes locally: {e}");
            }
        }

        let total_amount: u64 = outputs.iter().map(|o| o.amount_zatoshis).sum();
        let summary_recipient = if outputs.len() == 1 {
            outputs[0].address.clone()
        } else {
            format!(
                "batch: {} recipients ({})",
                outputs.len(),
                outputs[0].address
            )
        };
        let summary_memo =
            Some(format!("batch payout ({} recipients)", outputs.len()).into_bytes());
        let mut tx_record = SentTransactionRecord::new_pilot(
            transaction.txid.clone(),
            summary_recipient,
            total_amount,
            transaction.fee_zatoshis,
            summary_memo,
            spent_note_ids,
            pilot.priority,
            transaction.expiry_height,
        );
        tx_record.mark_broadcast();
        tx_storage.save_transaction(tx_record)?;
        if pilot.priority {
            crate::pilot_metrics::record_priority_send();
        }

        println!("📝 Batch transaction saved to history - will track confirmations");
        Ok((transaction.txid, transaction.fee_zatoshis))
    } else {
        Err(NozyError::InvalidOperation(
            "Broadcasting disabled".to_string(),
        ))
    }
}

pub fn handle_insufficient_funds_error(error: &NozyError) {
    if is_insufficient_funds_error(&error.to_string()) {
        println!("💡 You don't have enough ZEC to send this amount.");
        println!("   Run 'sync' to update your balance.");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn format_insufficient_funds_message_includes_amounts() {
        let msg = format_insufficient_funds_message(0, 1_000_000, 10_000);
        assert!(msg.contains("Insufficient funds"));
        assert!(msg.contains("0.00000000"));
        assert!(msg.contains("0.01010000"));
    }

    #[test]
    fn classifies_zebra_and_insufficient_errors() {
        assert!(is_zebra_unavailable_error(
            "Failed to connect to Zebra node(s) [http://127.0.0.1:8232]"
        ));
        assert!(is_insufficient_funds_error(
            "Insufficient Orchard funds: need 0.01000000 ZEC, have 0.00000000 ZEC"
        ));
    }

    #[test]
    fn parses_batch_payment_specs_and_amounts() {
        let a = parse_batch_payment_spec("u1alice=0.125").unwrap();
        assert_eq!(a.recipient, "u1alice");
        assert_eq!(a.amount_zatoshis, 12_500_000);
        assert_eq!(a.memo, None);

        let b = parse_batch_payment_spec("bob.zcash=1.00000001:invoice: #42").unwrap();
        assert_eq!(b.recipient, "bob.zcash");
        assert_eq!(b.amount_zatoshis, 100_000_001);
        assert_eq!(b.memo.as_deref(), Some("invoice: #42"));

        assert!(parse_batch_payment_spec("u1alice").is_err());
        assert!(parse_batch_payment_spec("=0.1").is_err());
        assert!(parse_batch_payment_spec("u1alice=0").is_err());
        assert!(parse_batch_payment_spec("u1alice=0.000000001").is_err());
        assert!(parse_batch_payment_spec("u1alice=-1").is_err());
    }

    #[test]
    fn parses_batch_payment_csv_and_json() {
        let csv = "# payroll\naddress,amount,memo\n\nu1a,0.5,\"thanks, team\"\nu1b,1.25\n";
        let rows = parse_batch_payment_content(csv, false).unwrap();
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].recipient, "u1a");
        assert_eq!(rows[0].amount_zatoshis, 50_000_000);
        assert_eq!(rows[0].memo.as_deref(), Some("thanks, team"));
        assert_eq!(rows[1].recipient, "u1b");
        assert_eq!(rows[1].amount_zatoshis, 125_000_000);
        assert_eq!(rows[1].memo, None);

        let json = r#"[
            {"recipient": "u1a", "amount": "0.1", "memo": "hi"},
            {"address": "u1b", "amount_zatoshis": 250000}
        ]"#;
        let jrows = parse_batch_payment_content(json, true).unwrap();
        assert_eq!(jrows.len(), 2);
        assert_eq!(jrows[0].amount_zatoshis, 10_000_000);
        assert_eq!(jrows[1].recipient, "u1b");
        assert_eq!(jrows[1].amount_zatoshis, 250_000);
    }
}
