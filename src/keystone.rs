//! Keystone hardware wallet integration (air-gapped PCZT signing via BC-UR QR).
//!
//! NozyWallet supports Keystone as its sole hardware wallet. The hot wallet builds
//! a proved PCZT, redacts local metadata, and encodes it as `zcash-pczt` UR frames
//! for the device. Keystone signs and returns a signed PCZT; Nozy extracts and broadcasts.

use crate::error::{NozyError, NozyResult};
use crate::fee_policy::PilotSendOptions;
use crate::hd_wallet::HDWallet;
use crate::ironwood::IronwoodAwareMainNetwork;
use crate::notes::SpendableNote;
use crate::nu8::Nu8AwareTestNetwork;
use crate::orchard_tx::{select_single_spend_note, OrchardWitnessProvider};
use crate::paths::get_wallet_data_dir;
use crate::zebra_integration::ZebraClient;
use orchard::keys::{FullViewingKey, Scope};
use pczt::roles::{
    creator::Creator, io_finalizer::IoFinalizer, prover::Prover, tx_extractor::TransactionExtractor,
};
use pczt::Pczt;
use rand::rngs::OsRng;
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::PathBuf;
use std::sync::OnceLock;
use zcash_address::unified::{Container, Encoding};
use zcash_keys::keys::UnifiedFullViewingKey;
use zcash_primitives::transaction::builder::{BuildConfig, Builder};
use zcash_primitives::transaction::fees::{transparent::InputSize, FeeRule};
use zcash_protocol::consensus::{BlockHeight, MainNetwork, NetworkType, Parameters, TestNetwork};
use zcash_protocol::memo::MemoBytes;
use zcash_protocol::value::Zatoshis;

pub use crate::pczt_airgap::{
    decode_pczt_ur_frames, encode_pczt_ur_frames, export_ufvk_for_account, export_ufvk_from_wallet,
    orchard_spending_key_from_wallet, redact_pczt_for_signer, sign_pczt_orchard_spends,
    unwrap_pczt_cbor, validate_ufvk, wrap_pczt_cbor, DEFAULT_UR_FRAGMENT_SIZE, UR_TYPE_ZCASH_PCZT,
};

static ORCHARD_PROVING_KEY: OnceLock<orchard::circuit::ProvingKey> = OnceLock::new();

fn orchard_proving_key() -> &'static orchard::circuit::ProvingKey {
    ORCHARD_PROVING_KEY.get_or_init(|| {
        orchard::circuit::ProvingKey::build(orchard::circuit::OrchardCircuitVersion::FixedPostNu6_2)
    })
}

/// Keystone pairing / custody settings persisted in `config.json`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct KeystoneWalletConfig {
    /// When true, sends use Keystone PCZT signing (no local spend authorization).
    #[serde(default)]
    pub enabled: bool,
    #[serde(default)]
    pub device_label: Option<String>,
    /// Orchard UFVK (ZIP-316) for watch-only pairing with Keystone.
    #[serde(default)]
    pub ufvk: Option<String>,
}

impl Default for KeystoneWalletConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            device_label: None,
            ufvk: None,
        }
    }
}

impl KeystoneWalletConfig {
    pub fn is_active(&self) -> bool {
        self.enabled
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct KeystonePreparedSend {
    pub recipient: String,
    pub amount_zatoshis: u64,
    pub fee_zatoshis: u64,
    pub summary: String,
    pub action_count: u32,
    pub pczt_hex: String,
    pub created_at: String,
}

#[derive(Debug, Clone)]
pub struct KeystonePcztBuild {
    pub pczt_bytes: Vec<u8>,
    pub summary: String,
    pub action_count: u32,
}

#[derive(Debug, Clone)]
pub struct KeystoneExtractedTx {
    pub raw_transaction: Vec<u8>,
    pub txid: String,
}

struct FixedFeeRule {
    fee: Zatoshis,
}

impl FeeRule for FixedFeeRule {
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

fn orchard_fvk_for_send(
    _wallet: &HDWallet,
    keystone: &KeystoneWalletConfig,
    spendable: &SpendableNote,
) -> NozyResult<FullViewingKey> {
    if let Some(ufvk_str) = keystone.ufvk.as_deref().filter(|s| !s.is_empty()) {
        let is_mainnet = ufvk_str.starts_with('u') && !ufvk_str.starts_with("utest");
        let fvk = if is_mainnet {
            UnifiedFullViewingKey::decode(&MainNetwork, ufvk_str)
        } else {
            UnifiedFullViewingKey::decode(&TestNetwork, ufvk_str)
        }
        .map_err(|e| NozyError::InvalidOperation(format!("Invalid Keystone UFVK: {e}")))?;
        return fvk.orchard().cloned().ok_or_else(|| {
            NozyError::InvalidOperation("Keystone UFVK has no Orchard component".to_string())
        });
    }
    Ok(FullViewingKey::from(&spendable.spending_key))
}

/// Build a proved, IO-finalized PCZT ready for Keystone signing.
pub async fn build_keystone_send_pczt(
    zebra: &ZebraClient,
    witness_provider: &dyn OrchardWitnessProvider,
    wallet: &HDWallet,
    keystone: &KeystoneWalletConfig,
    spendable_notes: &[SpendableNote],
    recipient_address: &str,
    amount_zatoshis: u64,
    fee_zatoshis: u64,
    memo: Option<&[u8]>,
    pilot: PilotSendOptions,
    network: NetworkType,
) -> NozyResult<KeystonePcztBuild> {
    crate::nu8::prepare_spend_branch(network, zebra).await;
    let tip_height = zebra.get_best_block_height().await?;
    let orchard_zat: u64 = spendable_notes
        .iter()
        .filter(|n| !n.orchard_note.spent && n.pool == crate::shielded_pool::ShieldedPool::Orchard)
        .map(|n| n.orchard_note.value)
        .sum();
    let ironwood_zat: u64 = spendable_notes
        .iter()
        .filter(|n| !n.orchard_note.spent && n.pool == crate::shielded_pool::ShieldedPool::Ironwood)
        .map(|n| n.orchard_note.value)
        .sum();
    if let Some(reason) =
        crate::ironwood::legacy_hardware_send_blocker(zebra, tip_height, orchard_zat, ironwood_zat)
            .await?
    {
        return Err(NozyError::InvalidOperation(reason));
    }

    let spendable = select_single_spend_note(spendable_notes, amount_zatoshis, fee_zatoshis)?;
    let fvk = orchard_fvk_for_send(wallet, keystone, spendable)?;

    let (_, _, decoded) = zcash_address::unified::Address::decode(recipient_address)
        .map_err(|e| NozyError::InvalidOperation(format!("Invalid recipient address: {e}")))?;

    let mut orchard_receiver = None;
    for item in decoded.items() {
        if let zcash_address::unified::Receiver::Orchard(data) = item {
            orchard_receiver = Some(data);
            break;
        }
    }
    let orchard_raw = orchard_receiver.ok_or_else(|| {
        NozyError::AddressParsing(
            "Recipient must include an Orchard receiver (Orchard-only wallet).".to_string(),
        )
    })?;
    let recipient = orchard::Address::from_raw_address_bytes(&orchard_raw)
        .into_option()
        .ok_or_else(|| NozyError::AddressParsing("Invalid Orchard receiver bytes".to_string()))?;

    let target_height = BlockHeight::from_u32(tip_height.saturating_add(1));
    let (anchor, merkle_path) = witness_provider
        .prepare_spend_anchor_and_path(zebra, spendable, tip_height)
        .await?;

    let total_input = spendable.orchard_note.value;
    let change = total_input
        .saturating_sub(amount_zatoshis)
        .saturating_sub(fee_zatoshis);

    let memo_bytes = memo.unwrap_or(&[]);
    let mut memo_arr = [0u8; 512];
    let len = memo_bytes.len().min(512);
    memo_arr[..len].copy_from_slice(&memo_bytes[..len]);
    let recipient_memo = MemoBytes::from_bytes(&memo_arr)
        .map_err(|e| NozyError::InvalidOperation(format!("Memo encoding failed: {e:?}")))?;

    let amount_zat = Zatoshis::from_u64(amount_zatoshis)
        .map_err(|_| NozyError::InvalidOperation("Invalid send amount".to_string()))?;
    let fee_zat = Zatoshis::from_u64(fee_zatoshis)
        .map_err(|_| NozyError::InvalidOperation("Invalid fee amount".to_string()))?;
    let fee_rule = FixedFeeRule { fee: fee_zat };

    let change_addr = fvk.to_ivk(Scope::Internal).address_at(0u64);
    let build_config = BuildConfig::Standard {
        sapling_anchor: None,
        orchard_anchor: Some(anchor),
        ironwood_anchor: None,
    };

    let pczt = match network {
        NetworkType::Main => {
            let mut builder = Builder::new(IronwoodAwareMainNetwork, target_height, build_config);
            builder
                .add_orchard_spend::<NozyError>(
                    fvk.clone(),
                    spendable.orchard_note.note.clone(),
                    merkle_path,
                )
                .map_err(|e| NozyError::InvalidOperation(format!("add_orchard_spend: {e:?}")))?;
            builder
                .add_orchard_output::<NozyError>(
                    None,
                    recipient,
                    amount_zat,
                    recipient_memo.clone(),
                )
                .map_err(|e| NozyError::InvalidOperation(format!("add_orchard_output: {e:?}")))?;
            if change > 0 {
                let change_zat = Zatoshis::from_u64(change).map_err(|_| {
                    NozyError::InvalidOperation("Invalid change amount".to_string())
                })?;
                builder
                    .add_orchard_output::<NozyError>(
                        None,
                        change_addr,
                        change_zat,
                        MemoBytes::empty(),
                    )
                    .map_err(|e| {
                        NozyError::InvalidOperation(format!("add_orchard_output (change): {e:?}"))
                    })?;
            }
            let parts = builder
                .build_for_pczt(OsRng, &fee_rule)
                .map_err(|e| NozyError::InvalidOperation(format!("build_for_pczt: {e:?}")))?
                .pczt_parts;
            Creator::build_from_parts(parts).ok_or_else(|| {
                NozyError::InvalidOperation("PCZT creator: incompatible tx version".to_string())
            })?
        }
        NetworkType::Test | NetworkType::Regtest => {
            let mut builder = Builder::new(Nu8AwareTestNetwork, target_height, build_config);
            builder
                .add_orchard_spend::<NozyError>(
                    fvk.clone(),
                    spendable.orchard_note.note.clone(),
                    merkle_path,
                )
                .map_err(|e| NozyError::InvalidOperation(format!("add_orchard_spend: {e:?}")))?;
            builder
                .add_orchard_output::<NozyError>(None, recipient, amount_zat, recipient_memo)
                .map_err(|e| NozyError::InvalidOperation(format!("add_orchard_output: {e:?}")))?;
            if change > 0 {
                let change_zat = Zatoshis::from_u64(change).map_err(|_| {
                    NozyError::InvalidOperation("Invalid change amount".to_string())
                })?;
                builder
                    .add_orchard_output::<NozyError>(
                        None,
                        change_addr,
                        change_zat,
                        MemoBytes::empty(),
                    )
                    .map_err(|e| {
                        NozyError::InvalidOperation(format!("add_orchard_output (change): {e:?}"))
                    })?;
            }
            let parts = builder
                .build_for_pczt(OsRng, &fee_rule)
                .map_err(|e| NozyError::InvalidOperation(format!("build_for_pczt: {e:?}")))?
                .pczt_parts;
            Creator::build_from_parts(parts).ok_or_else(|| {
                NozyError::InvalidOperation("PCZT creator: incompatible tx version".to_string())
            })?
        }
    };

    let pczt = Prover::new(pczt)
        .create_orchard_proof(orchard_proving_key())
        .map_err(|e| NozyError::InvalidOperation(format!("create_orchard_proof: {e:?}")))?
        .finish();

    let pczt = IoFinalizer::new(pczt)
        .finalize_io()
        .map_err(|e| NozyError::InvalidOperation(format!("io_finalize: {e:?}")))?;

    let pczt = redact_pczt_for_signer(pczt);
    let action_count = pczt.orchard().actions().len() as u32;
    let pczt_bytes = pczt
        .serialize()
        .map_err(|e| NozyError::InvalidOperation(format!("PCZT serialize failed: {e:?}")))?;

    let recipient_short = if recipient_address.len() > 24 {
        format!("{}…", &recipient_address[..24])
    } else {
        recipient_address.to_string()
    };
    let summary = format!(
        "Send {:.8} ZEC to {}\nFee: {:.8} ZEC\nSpending 1 Orchard note",
        amount_zatoshis as f64 / 100_000_000.0,
        recipient_short,
        fee_zatoshis as f64 / 100_000_000.0,
    );

    let _ = pilot; // expiry encoded in target_height via chain tip

    Ok(KeystonePcztBuild {
        pczt_bytes,
        summary,
        action_count,
    })
}

/// Extract a broadcast-ready v5 transaction from a Keystone-signed PCZT.
pub fn extract_signed_tx_from_pczt_bytes(pczt_bytes: &[u8]) -> NozyResult<KeystoneExtractedTx> {
    let pczt = Pczt::parse(pczt_bytes)
        .map_err(|e| NozyError::InvalidOperation(format!("PCZT parse failed: {e:?}")))?;

    static ORCHARD_VK: OnceLock<orchard::circuit::VerifyingKey> = OnceLock::new();
    let vk = ORCHARD_VK.get_or_init(|| {
        orchard::circuit::VerifyingKey::build(
            orchard::circuit::OrchardCircuitVersion::FixedPostNu6_2,
        )
    });

    let tx = TransactionExtractor::new(pczt)
        .with_orchard(vk)
        .extract()
        .map_err(|e| NozyError::InvalidOperation(format!("TX extract failed: {e:?}")))?;

    let txid = tx.txid().to_string();
    let mut raw_transaction = Vec::new();
    tx.write(&mut raw_transaction)
        .map_err(|e| NozyError::InvalidOperation(format!("TX serialize failed: {e}")))?;

    Ok(KeystoneExtractedTx {
        raw_transaction,
        txid,
    })
}

/// Build a portable co-sign request file payload from a PCZT build result.
pub fn prepared_send_from_build(
    recipient: &str,
    amount_zatoshis: u64,
    fee_zatoshis: u64,
    build: &KeystonePcztBuild,
) -> KeystonePreparedSend {
    KeystonePreparedSend {
        recipient: recipient.to_string(),
        amount_zatoshis,
        fee_zatoshis,
        summary: build.summary.clone(),
        action_count: build.action_count,
        pczt_hex: hex::encode(&build.pczt_bytes),
        created_at: chrono::Utc::now().to_rfc3339(),
    }
}

pub fn pending_send_path() -> PathBuf {
    get_wallet_data_dir().join("keystone_pending_send.json")
}

pub fn save_pending_send(prepared: &KeystonePreparedSend) -> NozyResult<()> {
    let path = pending_send_path();
    let json = serde_json::to_string_pretty(prepared)
        .map_err(|e| NozyError::Storage(format!("Serialize pending send: {e}")))?;
    fs::write(&path, json).map_err(|e| NozyError::Storage(format!("Write pending send: {e}")))?;
    Ok(())
}

pub fn load_pending_send() -> NozyResult<Option<KeystonePreparedSend>> {
    let path = pending_send_path();
    if !path.exists() {
        return Ok(None);
    }
    let content = fs::read_to_string(&path)
        .map_err(|e| NozyError::Storage(format!("Read pending send: {e}")))?;
    let prepared = serde_json::from_str(&content)
        .map_err(|e| NozyError::Storage(format!("Parse pending send: {e}")))?;
    Ok(Some(prepared))
}

pub fn clear_pending_send() -> NozyResult<()> {
    let path = pending_send_path();
    if path.exists() {
        fs::remove_file(&path)
            .map_err(|e| NozyError::Storage(format!("Remove pending send: {e}")))?;
    }
    Ok(())
}
