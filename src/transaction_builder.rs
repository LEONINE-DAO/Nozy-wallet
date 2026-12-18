use crate::error::{NozyError, NozyResult};
use crate::fee_policy::{
    is_expiry_consensus_error, PilotSendOptions, PILOT_EXPIRY_MAX_REBUILD_ATTEMPTS,
};
use crate::ironwood_tx::{build_batch_ironwood_spend, ZebraJsonRpcIronwoodWitnessProvider};
use crate::notes::SpendableNote;
use crate::orchard_tx::{
    resolve_covering_batch_send, spend_nullifier_hex, OrchardTransactionBuilder, PaymentOutput,
    ZebraJsonRpcOrchardWitnessProvider,
};
use crate::shielded_pool::ShieldedPool;
use crate::zebra_integration::ZebraClient;
use zcash_address::unified::{Container, Encoding};

#[derive(Debug, Clone)]
pub struct SignedTransaction {
    pub raw_transaction: Vec<u8>,
    pub txid: String,
    /// On-chain expiry height encoded in the transaction (for history / speed-up).
    pub expiry_height: u32,
    /// Canonical nullifier hex of the first note that was spent.
    pub spent_nullifier_hex: Option<String>,
    /// Every note this transaction spent, in selection order.
    pub spent_nullifiers_hex: Vec<String>,
    /// Fee encoded by this build. A send that spends three or more notes pays more than the two-action floor.
    pub fee_zatoshis: u64,
}

impl SignedTransaction {
    pub fn spent_note_ids(&self) -> Vec<String> {
        if !self.spent_nullifiers_hex.is_empty() {
            return self.spent_nullifiers_hex.clone();
        }
        self.spent_nullifier_hex.iter().cloned().collect()
    }
}

pub struct ZcashTransactionBuilder {
    pub allow_mainnet_broadcast: bool,
    pub zebra_url: String,
}

impl ZcashTransactionBuilder {
    pub fn new() -> Self {
        Self {
            allow_mainnet_broadcast: false,
            zebra_url: "http://127.0.0.1:8232".to_string(),
        }
    }

    pub fn set_zebra_url(&mut self, url: &str) -> &mut Self {
        self.zebra_url = url.to_string();
        self
    }

    pub fn enable_mainnet_broadcast(&mut self) -> &mut Self {
        self.allow_mainnet_broadcast = true;
        self
    }

    /// Build an Orchard shielded send (Orchard-only wallet).
    pub async fn build_send_transaction(
        &self,
        zebra_client: &ZebraClient,
        spendable_notes: &[SpendableNote],
        recipient_address: &str,
        amount_zatoshis: u64,
        fee_zatoshis: u64,
        memo: Option<&[u8]>,
        pilot: PilotSendOptions,
    ) -> NozyResult<SignedTransaction> {
        let output = PaymentOutput::new(recipient_address, amount_zatoshis, memo.map(Vec::from));
        self.build_batch_send_transaction(
            zebra_client,
            spendable_notes,
            std::slice::from_ref(&output),
            fee_zatoshis,
            pilot,
        )
        .await
    }

    /// Build a multi-recipient Orchard/Ironwood shielded send in a single transaction.
    pub async fn build_batch_send_transaction(
        &self,
        zebra_client: &ZebraClient,
        spendable_notes: &[SpendableNote],
        outputs: &[PaymentOutput],
        fee_zatoshis: u64,
        pilot: PilotSendOptions,
    ) -> NozyResult<SignedTransaction> {
        use crate::privacy::validate_shielded_address;
        if outputs.is_empty() {
            return Err(NozyError::InvalidInput(
                "Batch send requires at least one recipient.".into(),
            ));
        }

        let mut total_amount_zatoshis: u64 = 0;
        let mut max_memo_len: usize = 0;
        for (idx, output) in outputs.iter().enumerate() {
            validate_shielded_address(&output.address)?;
            let normalized =
                crate::input_validation::normalize_unified_address(output.address.trim());
            let (_, _, decoded) =
                zcash_address::unified::Address::decode(&normalized).map_err(|e| {
                    NozyError::InvalidOperation(format!("Invalid recipient address: {}", e))
                })?;

            let has_orchard = decoded
                .items()
                .iter()
                .any(|i| matches!(i, zcash_address::unified::Receiver::Orchard(_)));

            if !has_orchard {
                return Err(NozyError::InvalidOperation(
                    "This address has no Orchard receiver. NU8 makes Sapling withdrawal-only, so Send will not pay a Sapling recipient."
                        .to_string(),
                ));
            }
            if output.amount_zatoshis == 0 {
                return Err(NozyError::InvalidInput(format!(
                    "Recipient #{} amount must be greater than zero.",
                    idx + 1
                )));
            }
            if let Some(memo) = output.memo.as_deref() {
                if memo.len() > 512 {
                    return Err(NozyError::InvalidInput(format!(
                        "Recipient #{} memo is {} bytes (maximum 512 bytes).",
                        idx + 1,
                        memo.len()
                    )));
                }
                max_memo_len = max_memo_len.max(memo.len());
            }
            total_amount_zatoshis = total_amount_zatoshis
                .checked_add(output.amount_zatoshis)
                .ok_or_else(|| {
                    NozyError::InvalidInput("Total batch amount overflows maximum value.".into())
                })?;
        }

        let (batch_network, _, _) = crate::orchard_tx::decode_orchard_outputs(outputs)?;

        let total_available: u64 = spendable_notes
            .iter()
            .filter(|note| !note.orchard_note.spent)
            .map(|note| note.orchard_note.value)
            .sum();

        let total_needed = total_amount_zatoshis.saturating_add(fee_zatoshis);

        if total_available < total_needed {
            let amount_zec = total_amount_zatoshis as f64 / 100_000_000.0;
            let available_zec = total_available as f64 / 100_000_000.0;
            return Err(NozyError::InvalidOperation(format!(
                "Insufficient shielded funds: need {:.8} ZEC, have {:.8} ZEC",
                amount_zec, available_zec
            )));
        }

        let chain_tip = zebra_client.get_best_block_height().await?;
        let info = zebra_client.get_blockchain_info().await?;
        let testnet = info
            .get("chain")
            .and_then(|v| v.as_str())
            .is_some_and(|chain| matches!(chain, "test" | "testnet" | "regtest"));
        let is_main_addr = batch_network == zcash_protocol::consensus::NetworkType::Main;
        if testnet == is_main_addr {
            return Err(NozyError::InvalidInput(format!(
                "Recipient addresses do not match the connected node network ({}).",
                if testnet { "testnet" } else { "mainnet" }
            )));
        }

        if crate::ironwood::is_ironwood_active(chain_tip, testnet) {
            let ironwood_notes: Vec<&SpendableNote> = spendable_notes
                .iter()
                .filter(|n| !n.orchard_note.spent && n.pool == ShieldedPool::Ironwood)
                .collect();
            if ironwood_notes.is_empty() {
                return Err(NozyError::InvalidOperation(
                    "Ironwood (NU6.3) is active but no spendable Ironwood notes were found. \
                     Run `nozy sync --to-tip` to index Ironwood pool outputs."
                        .to_string(),
                ));
            }
            let ironwood_refs: Vec<SpendableNote> =
                ironwood_notes.iter().map(|n| (*n).clone()).collect();
            let fee_block = crate::fee_policy::FeeBlock::next_block(!testnet, chain_tip);
            let (selected, fee_zatoshis) = resolve_covering_batch_send(
                &ironwood_refs,
                total_amount_zatoshis,
                outputs.len(),
                fee_zatoshis,
                max_memo_len,
                fee_block,
            )?;
            for note in &selected {
                crate::send_readiness::ensure_witness_fresh_for_send(note, chain_tip)?;
            }

            let built = build_batch_ironwood_spend(
                zebra_client,
                &ZebraJsonRpcIronwoodWitnessProvider,
                &ironwood_refs,
                outputs,
                fee_zatoshis,
                pilot.expiry_delta_blocks,
            )
            .await?;

            let spent_nullifiers_hex: Vec<String> = selected
                .iter()
                .map(|note| spend_nullifier_hex(note))
                .collect();

            return Ok(SignedTransaction {
                raw_transaction: built.raw_transaction,
                txid: built.txid,
                expiry_height: built.expiry_height,
                spent_nullifier_hex: spent_nullifiers_hex.first().cloned(),
                spent_nullifiers_hex,
                fee_zatoshis,
            });
        }

        let total_available_orchard: u64 = spendable_notes
            .iter()
            .filter(|note| !note.orchard_note.spent && note.pool == ShieldedPool::Orchard)
            .map(|note| note.orchard_note.value)
            .sum();

        if total_available_orchard < total_needed {
            let amount_zec = total_amount_zatoshis as f64 / 100_000_000.0;
            let available_zec = total_available_orchard as f64 / 100_000_000.0;
            return Err(NozyError::InvalidOperation(format!(
                "Insufficient Orchard funds: need {:.8} ZEC, have {:.8} ZEC",
                amount_zec, available_zec
            )));
        }

        let orchard_notes: Vec<SpendableNote> = spendable_notes
            .iter()
            .filter(|n| !n.orchard_note.spent && n.pool == ShieldedPool::Orchard)
            .cloned()
            .collect();
        let fee_block = crate::fee_policy::FeeBlock::next_block(!testnet, chain_tip);
        let (selected, fee_zatoshis) = resolve_covering_batch_send(
            &orchard_notes,
            total_amount_zatoshis,
            outputs.len(),
            fee_zatoshis,
            max_memo_len,
            fee_block,
        )?;
        for note in &selected {
            crate::send_readiness::ensure_witness_fresh_for_send(note, chain_tip)?;
        }

        let orchard_builder = OrchardTransactionBuilder::new(true);
        let built = orchard_builder
            .build_covering_batch_spend(
                zebra_client,
                &ZebraJsonRpcOrchardWitnessProvider,
                &orchard_notes,
                outputs,
                fee_zatoshis,
                pilot.expiry_delta_blocks,
            )
            .await?;

        let spent_nullifiers_hex: Vec<String> = selected
            .iter()
            .map(|note| spend_nullifier_hex(note))
            .collect();

        Ok(SignedTransaction {
            raw_transaction: built.raw_transaction,
            txid: built.txid,
            expiry_height: built.expiry_height,
            spent_nullifier_hex: spent_nullifiers_hex.first().cloned(),
            spent_nullifiers_hex,
            fee_zatoshis,
        })
    }

    /// Build, then broadcast with automatic rebuild when the pilot expiry window is exceeded.
    pub async fn build_and_broadcast_send_transaction(
        &self,
        zebra_client: &ZebraClient,
        spendable_notes: &[SpendableNote],
        recipient_address: &str,
        amount_zatoshis: u64,
        fee_zatoshis: u64,
        memo: Option<&[u8]>,
        pilot: PilotSendOptions,
    ) -> NozyResult<SignedTransaction> {
        let output = PaymentOutput::new(recipient_address, amount_zatoshis, memo.map(Vec::from));
        self.build_and_broadcast_batch_send_transaction(
            zebra_client,
            spendable_notes,
            std::slice::from_ref(&output),
            fee_zatoshis,
            pilot,
        )
        .await
    }

    /// Build, then broadcast a batch send with automatic rebuild on pilot expiry.
    pub async fn build_and_broadcast_batch_send_transaction(
        &self,
        zebra_client: &ZebraClient,
        spendable_notes: &[SpendableNote],
        outputs: &[PaymentOutput],
        fee_zatoshis: u64,
        pilot: PilotSendOptions,
    ) -> NozyResult<SignedTransaction> {
        if !self.allow_mainnet_broadcast {
            return Err(NozyError::InvalidOperation(
                "Broadcasting disabled".to_string(),
            ));
        }

        let mut last_err: Option<NozyError> = None;

        for attempt in 1..=PILOT_EXPIRY_MAX_REBUILD_ATTEMPTS {
            if attempt > 1 {
                eprintln!(
                    "⚠️  Broadcast hit pilot expiry; rebuilding send ({attempt}/{})",
                    PILOT_EXPIRY_MAX_REBUILD_ATTEMPTS
                );
            }

            let transaction = self
                .build_batch_send_transaction(
                    zebra_client,
                    spendable_notes,
                    outputs,
                    fee_zatoshis,
                    pilot,
                )
                .await?;

            match self.broadcast_transaction(zebra_client, &transaction).await {
                Ok(_network_txid) => return Ok(transaction),
                Err(e) => {
                    let msg = e.to_string();
                    if is_expiry_consensus_error(&msg)
                        && attempt < PILOT_EXPIRY_MAX_REBUILD_ATTEMPTS
                    {
                        last_err = Some(e);
                        continue;
                    }
                    return Err(e);
                }
            }
        }

        Err(last_err.unwrap_or_else(|| {
            NozyError::InvalidOperation(
                "Failed to broadcast within pilot expiry window after rebuild attempts".to_string(),
            )
        }))
    }

    pub async fn broadcast_transaction(
        &self,
        zebra_client: &ZebraClient,
        transaction: &SignedTransaction,
    ) -> NozyResult<String> {
        if !self.allow_mainnet_broadcast {
            return Err(NozyError::InvalidOperation(
                "Broadcasting disabled".to_string(),
            ));
        }

        let raw_tx_hex = hex::encode(&transaction.raw_transaction);
        zebra_client.broadcast_transaction(&raw_tx_hex).await
    }
}
