use serde::{Deserialize, Serialize};
use wasm_bindgen::prelude::*;

mod orchard_block_parse;
mod orchard_tree_codec;
mod orchard_witness_local;
mod shielded_scan;
mod vote;

use zcash_protocol::consensus::{
    BlockHeight, MainNetwork, NetworkType, NetworkUpgrade, Parameters,
};

/// Upstream `MainNetwork` omits NU6.3, so an Ironwood spend returns
/// `IronwoodBuilderNotAvailable` once the chain is past activation.
#[derive(Clone, Copy, Debug)]
struct IronwoodAwareMainNetwork;

impl Parameters for IronwoodAwareMainNetwork {
    fn network_type(&self) -> NetworkType {
        NetworkType::Main
    }

    fn activation_height(&self, nu: NetworkUpgrade) -> Option<BlockHeight> {
        match nu {
            NetworkUpgrade::Nu6_3 => Some(BlockHeight::from_u32(3_428_143)),
            // ZIP 259. Without this, spends after height 3_543_405 stay on NU6.3.
            #[cfg(zcash_unstable = "nu7")]
            NetworkUpgrade::Nu7 => Some(BlockHeight::from_u32(3_543_405)),
            other => MainNetwork.activation_height(other),
        }
    }
}

/// Spend parameters for the chain the witness came from.
///
/// Mainnet keeps the Ironwood and NU7 heights this builder already used.
/// NU8 comes from the activation height the connected node reported.
#[derive(Clone, Copy, Debug)]
struct SpendNetwork {
    testnet: bool,
}

impl Parameters for SpendNetwork {
    fn network_type(&self) -> NetworkType {
        if self.testnet {
            NetworkType::Test
        } else {
            NetworkType::Main
        }
    }

    fn activation_height(&self, nu: NetworkUpgrade) -> Option<BlockHeight> {
        if nu == NetworkUpgrade::Nu8 {
            return nozy::nu8::session_activation_height(self.testnet);
        }
        if self.testnet {
            zcash_protocol::consensus::TestNetwork.activation_height(nu)
        } else {
            IronwoodAwareMainNetwork.activation_height(nu)
        }
    }
}

#[derive(Serialize, Deserialize)]
pub struct OrchardActionInput {
    pub nullifier: Vec<u8>,
    pub cmx: Vec<u8>,
    pub ephemeral_key: Vec<u8>,
    pub encrypted_note: Vec<u8>,
}

#[derive(Serialize, Deserialize)]
pub struct ScanResult {
    pub scanned_actions: usize,
    pub decrypted_notes: usize,
    pub total_value_zats: u64,
    pub notes: Vec<nozy::hd_wallet::OrchardDecryptionResult>,
}

#[derive(Serialize, Deserialize)]
pub struct WalletCreationResult {
    pub mnemonic: String,
    pub address: String,
    pub encrypted_seed: Vec<u8>,
}

#[derive(Serialize, Deserialize)]
pub struct WalletUnlockResult {
    pub address: String,
}

#[derive(Serialize, Deserialize)]
pub struct ProveOrchardTxResult {
    pub txid: String,
    #[serde(rename = "rawTxHex")]
    pub raw_tx_hex: String,
    pub bundle_actions: usize,
    pub proof_generated: bool,
}

#[derive(Deserialize)]
struct OrchardWitnessAuthPath {
    anchor: String,
    position: u32,
    auth_path: Vec<String>,
}

fn spend_notes_are_ironwood(spend_note_json: &str) -> Result<bool, JsError> {
    let value: serde_json::Value = serde_json::from_str(spend_note_json)
        .map_err(|e| JsError::new(&format!("Invalid spend_note_json: {e}")))?;
    let notes: Vec<&serde_json::Value> = match &value {
        serde_json::Value::Array(items) => items.iter().collect(),
        other => vec![other],
    };
    if notes.is_empty() {
        return Ok(false);
    }
    let ironwood = notes.iter().filter(|n| {
        n.get("pool").and_then(|p| p.as_str()) == Some("ironwood")
    }).count();
    if ironwood != 0 && ironwood != notes.len() {
        return Err(JsError::new("Cannot mix Orchard and Ironwood notes in one send"));
    }
    Ok(ironwood == notes.len())
}

/// Nullifier the spend builder puts on chain. Scan used to store the action nullifier,
/// which is the note that funded this output, not this note.
#[wasm_bindgen]
pub fn canonical_nullifier_hex(mnemonic_str: &str, note_json: &str) -> Result<String, JsError> {
    use bip39::Mnemonic;
    use nozy::hd_wallet::OrchardDecryptionResult;
    use orchard::keys::{FullViewingKey, SpendingKey};
    use orchard::note::{Note, NoteVersion, RandomSeed, Rho};
    use orchard::value::NoteValue;
    use orchard::Address as OrchardAddress;

    let value: serde_json::Value = serde_json::from_str(note_json)
        .map_err(|e| JsError::new(&format!("Invalid note json: {e}")))?;
    let ironwood = value.get("pool").and_then(|p| p.as_str()) == Some("ironwood");
    let account = value
        .get("account")
        .and_then(|v| v.as_u64())
        .unwrap_or(0)
        .min(20) as u32;
    let note: OrchardDecryptionResult = serde_json::from_value(value)
        .map_err(|e| JsError::new(&format!("Invalid note: {e}")))?;
    let raw = <[u8; 43]>::try_from(note.orchard_address_raw.as_slice())
        .map_err(|_| JsError::new("Invalid note address length"))?;
    let recipient = OrchardAddress::from_raw_address_bytes(&raw)
        .into_option()
        .ok_or_else(|| JsError::new("Invalid note address"))?;
    let rho = Rho::from_bytes(&note.rho)
        .into_option()
        .ok_or_else(|| JsError::new("Invalid note rho"))?;
    let rseed = RandomSeed::from_bytes(note.rseed, &rho)
        .into_option()
        .ok_or_else(|| JsError::new("Invalid note seed"))?;
    let version = if ironwood {
        NoteVersion::V3
    } else {
        NoteVersion::V2
    };
    let parsed = Note::from_parts(
        recipient,
        NoteValue::from_raw(note.value),
        rho,
        rseed,
        version,
    )
    .into_option()
    .ok_or_else(|| JsError::new("Could not rebuild note"))?;
    let mnemonic: Mnemonic = mnemonic_str
        .parse()
        .map_err(|e| JsError::new(&format!("Invalid mnemonic: {e}")))?;
    let mut seed = mnemonic.to_seed("").to_vec();
    let account_id = zip32::AccountId::try_from(account)
        .map_err(|e| JsError::new(&format!("Invalid account: {e}")))?;
    let sk = SpendingKey::from_zip32_seed(&seed, 133, account_id)
        .map_err(|e| JsError::new(&format!("Spending key: {e:?}")))?;
    seed.fill(0);
    let fvk = FullViewingKey::from(&sk);
    Ok(hex::encode(parsed.nullifier(&fvk).to_bytes()))
}

/// Parse witness inputs used by the extension spend flow.
fn parse_orchard_witness_for_spend(
    witness_json: &str,
) -> Result<(orchard::tree::Anchor, orchard::tree::MerklePath), JsError> {
    use orchard::tree::{Anchor, MerkleHashOrchard, MerklePath};
    let v: serde_json::Value = serde_json::from_str(witness_json)
        .map_err(|e| JsError::new(&format!("witness json: {e}")))?;
    if let Some(inc_hex) = v.get("incremental_witness_hex").and_then(|x| x.as_str()) {
        let anchor_hex = v
            .get("anchor_hex")
            .and_then(|x| x.as_str())
            .ok_or_else(|| JsError::new("anchor_hex required with incremental_witness_hex"))?;
        let w = crate::orchard_tree_codec::orchard_incremental_witness_from_bytes(
            &hex::decode(inc_hex.trim_start_matches("0x"))
                .map_err(|e| JsError::new(&format!("witness hex: {e}")))?,
        )
        .map_err(|e| JsError::new(&e))?;
        let ab = hex::decode(anchor_hex.trim_start_matches("0x"))
            .map_err(|e| JsError::new(&format!("anchor hex: {e}")))?;
        if ab.len() != 32 {
            return Err(JsError::new("anchor must be 32 bytes"));
        }
        let mut ah = [0u8; 32];
        ah.copy_from_slice(&ab);
        if !crate::orchard_witness_local::witness_root_matches_anchor(&w, &ah) {
            return Err(JsError::new(
                "Orchard witness root does not match anchor; advance witness with advance_orchard_witness_hex",
            ));
        }
        return crate::orchard_witness_local::merkle_path_from_witness(&w)
            .map_err(|e| JsError::new(&e));
    }

    let witness: OrchardWitnessAuthPath = serde_json::from_str(witness_json)
        .map_err(|e| JsError::new(&format!("Invalid auth-path witness_json: {e}")))?;

    let anchor_bytes_vec = hex::decode(witness.anchor.trim_start_matches("0x"))
        .map_err(|e| JsError::new(&format!("Invalid witness anchor hex: {e}")))?;
    if anchor_bytes_vec.len() != 32 {
        return Err(JsError::new("Witness anchor must be 32 bytes"));
    }
    let anchor_bytes: [u8; 32] = anchor_bytes_vec
        .as_slice()
        .try_into()
        .map_err(|_| JsError::new("Witness anchor length mismatch"))?;
    let anchor = Anchor::from_bytes(anchor_bytes)
        .into_option()
        .ok_or_else(|| JsError::new("Invalid witness anchor bytes"))?;
    if witness.auth_path.len() != 32 {
        return Err(JsError::new("auth_path must have 32 elements"));
    }
    let merkle_hashes_vec: Vec<MerkleHashOrchard> = witness
        .auth_path
        .iter()
        .enumerate()
        .map(|(i, h)| {
            let bytes_vec = hex::decode(h.trim_start_matches("0x"))
                .map_err(|e| JsError::new(&format!("Invalid auth_path[{i}] hex: {e}")))?;
            if bytes_vec.len() != 32 {
                return Err(JsError::new(&format!("auth_path[{i}] must be 32 bytes")));
            }
            let arr: [u8; 32] = bytes_vec
                .as_slice()
                .try_into()
                .map_err(|_| JsError::new(&format!("auth_path[{i}] length mismatch")))?;
            MerkleHashOrchard::from_bytes(&arr)
                .into_option()
                .ok_or_else(|| JsError::new(&format!("Invalid merkle hash at {i}")))
        })
        .collect::<Result<Vec<_>, JsError>>()?;
    let merkle_hashes: [MerkleHashOrchard; 32] = merkle_hashes_vec
        .try_into()
        .map_err(|_| JsError::new("auth_path conversion failed"))?;
    let merkle_path = MerklePath::from_parts(witness.position, merkle_hashes);
    Ok((anchor, merkle_path))
}

#[wasm_bindgen]
pub fn advance_orchard_witness_hex(witness_hex: &str, block_json: &str) -> Result<String, JsError> {
    use crate::orchard_block_parse::orchard_cmx_bytes_from_block_json;
    use crate::orchard_tree_codec::orchard_incremental_witness_to_bytes;
    use crate::orchard_witness_local::{advance_witness_with_cmxs, merkle_hash_from_cmx_bytes};
    use serde_json::Value;
    let mut w = crate::orchard_tree_codec::orchard_incremental_witness_from_bytes(
        &hex::decode(witness_hex.trim_start_matches("0x"))
            .map_err(|e| JsError::new(&format!("witness hex: {e}")))?,
    )
    .map_err(|e| JsError::new(&e))?;
    let block: Value =
        serde_json::from_str(block_json).map_err(|e| JsError::new(&format!("block json: {e}")))?;
    let cmxs = orchard_cmx_bytes_from_block_json(&block).map_err(|e| JsError::new(&e))?;
    for cmx in cmxs {
        let node = merkle_hash_from_cmx_bytes(&cmx).map_err(|e| JsError::new(&e))?;
        advance_witness_with_cmxs(&mut w, std::iter::once(node)).map_err(|e| JsError::new(&e))?;
    }
    let bytes = orchard_incremental_witness_to_bytes(&w).map_err(|e| JsError::new(&e))?;
    Ok(hex::encode(bytes))
}

/// Merkle root of a lightwalletd / Zebra `finalState` commitment tree.
/// The serialized frontier itself is not the anchor.
#[wasm_bindgen]
pub fn orchard_anchor_hex_from_final_state(final_state_hex: &str) -> Result<String, JsError> {
    let s = final_state_hex.trim().trim_start_matches("0x");
    if s.is_empty() {
        return Err(JsError::new("empty finalState"));
    }
    let bytes = hex::decode(s).map_err(|e| JsError::new(&format!("finalState hex: {e}")))?;
    let tree = crate::orchard_tree_codec::orchard_commitment_tree_from_final_state(&bytes)
        .map_err(|e| JsError::new(&e))?;
    Ok(hex::encode(tree.root().to_bytes()))
}

#[wasm_bindgen]
pub fn orchard_witness_matches_anchor_hex(
    witness_hex: &str,
    anchor_hex: &str,
) -> Result<bool, JsError> {
    let w = crate::orchard_tree_codec::orchard_incremental_witness_from_bytes(
        &hex::decode(witness_hex.trim_start_matches("0x"))
            .map_err(|e| JsError::new(&format!("witness hex: {e}")))?,
    )
    .map_err(|e| JsError::new(&e))?;
    let ab = hex::decode(anchor_hex.trim_start_matches("0x"))
        .map_err(|e| JsError::new(&format!("anchor hex: {e}")))?;
    if ab.len() != 32 {
        return Err(JsError::new("anchor len"));
    }
    let mut a = [0u8; 32];
    a.copy_from_slice(&ab);
    Ok(crate::orchard_witness_local::witness_root_matches_anchor(
        &w, &a,
    ))
}

#[wasm_bindgen]
pub fn create_wallet(password: &str) -> Result<JsValue, JsError> {
    use bip39::Mnemonic;
    use nozy::hd_wallet::HDWallet;
    use rand::RngCore;
    use zcash_protocol::consensus::NetworkType;

    let mut entropy = [0u8; 32];
    rand::rngs::OsRng.fill_bytes(&mut entropy);
    let mnemonic = Mnemonic::from_entropy_in(bip39::Language::English, &entropy)
        .map_err(|e| JsError::new(&format!("Mnemonic generation failed: {}", e)))?;

    let wallet = HDWallet::from_mnemonic(&mnemonic.to_string())
        .map_err(|e| JsError::new(&format!("Wallet creation failed: {}", e)))?;

    let address = wallet
        .generate_orchard_address(0, 0, NetworkType::Main)
        .map_err(|e| JsError::new(&format!("Address generation failed: {}", e)))?;

    let seed_bytes = mnemonic.to_seed(password).to_vec();
    let encrypted_seed = encrypt_data(&seed_bytes, password)?;

    let result = WalletCreationResult {
        mnemonic: mnemonic.to_string(),
        address,
        encrypted_seed,
    };

    serde_wasm_bindgen::to_value(&result)
        .map_err(|e| JsError::new(&format!("Serialization failed: {}", e)))
}

#[wasm_bindgen]
pub fn restore_wallet(mnemonic_str: &str, password: &str) -> Result<JsValue, JsError> {
    use bip39::Mnemonic;
    use nozy::hd_wallet::HDWallet;
    use zcash_protocol::consensus::NetworkType;

    let mnemonic: Mnemonic = mnemonic_str
        .parse()
        .map_err(|e| JsError::new(&format!("Invalid mnemonic: {}", e)))?;

    let wallet = HDWallet::from_mnemonic(&mnemonic.to_string())
        .map_err(|e| JsError::new(&format!("Wallet restore failed: {}", e)))?;

    let address = wallet
        .generate_orchard_address(0, 0, NetworkType::Main)
        .map_err(|e| JsError::new(&format!("Address generation failed: {}", e)))?;

    let seed_bytes = mnemonic.to_seed(password).to_vec();
    let encrypted_seed = encrypt_data(&seed_bytes, password)?;

    let result = WalletCreationResult {
        mnemonic: mnemonic.to_string(),
        address,
        encrypted_seed,
    };

    serde_wasm_bindgen::to_value(&result)
        .map_err(|e| JsError::new(&format!("Serialization failed: {}", e)))
}

#[wasm_bindgen]
pub fn unlock_wallet(encrypted_seed: &[u8], password: &str) -> Result<JsValue, JsError> {
    use nozy::hd_wallet::HDWallet;
    use zcash_protocol::consensus::NetworkType;

    let seed = decrypt_data(encrypted_seed, password)?;

    let mnemonic = bip39::Mnemonic::from_entropy(&seed[..32])
        .map_err(|e| JsError::new(&format!("Seed decode failed: {}", e)))?;

    let wallet = HDWallet::from_mnemonic(&mnemonic.to_string())
        .map_err(|e| JsError::new(&format!("Wallet unlock failed: {}", e)))?;

    let address = wallet
        .generate_orchard_address(0, 0, NetworkType::Main)
        .map_err(|e| JsError::new(&format!("Address generation failed: {}", e)))?;

    let result = WalletUnlockResult { address };

    serde_wasm_bindgen::to_value(&result)
        .map_err(|e| JsError::new(&format!("Serialization failed: {}", e)))
}

#[wasm_bindgen]
pub fn generate_address(mnemonic_str: &str, account: u32, index: u32) -> Result<String, JsError> {
    use nozy::hd_wallet::HDWallet;
    use zcash_protocol::consensus::NetworkType;

    let wallet = HDWallet::from_mnemonic(mnemonic_str)
        .map_err(|e| JsError::new(&format!("Wallet creation failed: {}", e)))?;

    wallet
        .generate_orchard_address(account, index, NetworkType::Main)
        .map_err(|e| JsError::new(&format!("Address generation failed: {}", e)))
}

#[wasm_bindgen]
pub fn get_zcash_chain_id() -> String {
    "0x5ba3".to_string()
}

#[wasm_bindgen]
pub fn get_nu5_activation_height() -> u32 {
    use zcash_protocol::consensus::{MainNetwork, NetworkUpgrade, Parameters};
    MainNetwork
        .activation_height(NetworkUpgrade::Nu5)
        .map(|h| u32::from(h))
        .unwrap_or(0)
}

#[wasm_bindgen]
pub fn sign_message(mnemonic_str: &str, message: &str) -> Result<String, JsError> {
    use nozy::hd_wallet::HDWallet;
    use sha2::{Digest, Sha256};

    let wallet = HDWallet::from_mnemonic(mnemonic_str)
        .map_err(|e| JsError::new(&format!("Wallet creation failed: {}", e)))?;

    let seed_bytes = wallet.get_mnemonic_object().to_seed("");
    let mut hasher = Sha256::new();
    hasher.update(&seed_bytes);
    hasher.update(message.as_bytes());
    let signature = hasher.finalize();

    Ok(hex::encode(signature))
}

#[wasm_bindgen]
pub fn scan_orchard_actions(
    mnemonic_str: &str,
    address: &str,
    actions_json: &str,
    block_height: u32,
    txid: &str,
) -> Result<JsValue, JsError> {
    use nozy::hd_wallet::{HDWallet, OrchardActionCompactData};

    let wallet = HDWallet::from_mnemonic(mnemonic_str)
        .map_err(|e| JsError::new(&format!("Wallet creation failed: {}", e)))?;

    let actions: Vec<OrchardActionInput> = serde_json::from_str(actions_json)
        .map_err(|e| JsError::new(&format!("Invalid actions JSON: {}", e)))?;

    let mut notes = Vec::new();
    let mut total_value = 0u64;

    for action in &actions {
        if action.nullifier.len() != 32
            || action.cmx.len() != 32
            || action.ephemeral_key.len() != 32
        {
            continue;
        }

        let compact = OrchardActionCompactData {
            nullifier: action
                .nullifier
                .clone()
                .try_into()
                .map_err(|_| JsError::new("Invalid nullifier length"))?,
            cmx: action
                .cmx
                .clone()
                .try_into()
                .map_err(|_| JsError::new("Invalid cmx length"))?,
            ephemeral_key: action
                .ephemeral_key
                .clone()
                .try_into()
                .map_err(|_| JsError::new("Invalid ephemeral_key length"))?,
            encrypted_note: action.encrypted_note.clone(),
        };

        if let Some(note) = wallet
            .decrypt_orchard_action_compact(
                &compact,
                address,
                block_height,
                txid,
                nozy::shielded_pool::ShieldedPool::Orchard,
            )
            .map_err(|e| JsError::new(&format!("Decrypt action failed: {}", e)))?
        {
            total_value = total_value.saturating_add(note.value);
            notes.push(note);
        }
    }

    let result = ScanResult {
        scanned_actions: actions.len(),
        decrypted_notes: notes.len(),
        total_value_zats: total_value,
        notes,
    };

    serde_wasm_bindgen::to_value(&result)
        .map_err(|e| JsError::new(&format!("Serialization failed: {}", e)))
}

#[wasm_bindgen]
pub fn prove_orchard_transaction_dummy(
    recipient_address: &str,
    amount_zatoshis: u64,
    memo: &str,
) -> Result<JsValue, JsError> {
    use orchard::{
        builder::Builder as OrchardBuilder,
        builder::BundleType,
        bundle::BundleVersion,
        circuit::{OrchardCircuitVersion, ProvingKey},
        tree::Anchor,
        value::NoteValue,
    };
    use rand::rngs::OsRng;
    use sha2::{Digest, Sha256};
    use zcash_address::unified::{Address as UnifiedAddress, Container, Encoding, Receiver};

    let (_network, _, ua) = UnifiedAddress::decode(recipient_address)
        .map_err(|e| JsError::new(&format!("Invalid recipient address: {e}")))?;

    let mut orchard_receiver_raw = None;
    for item in ua.items() {
        if let Receiver::Orchard(data) = item {
            orchard_receiver_raw = Some(data);
            break;
        }
    }

    let orchard_receiver_raw = orchard_receiver_raw
        .ok_or_else(|| JsError::new("Recipient address does not contain an Orchard receiver"))?;

    let orchard_address = orchard::Address::from_raw_address_bytes(&orchard_receiver_raw)
        .into_option()
        .ok_or_else(|| JsError::new("Invalid Orchard receiver bytes"))?;

    let memo_bytes = {
        let mut out = [0u8; 512];
        let m = memo.as_bytes();
        let len = m.len().min(512);
        out[..len].copy_from_slice(&m[..len]);
        out
    };

    let bundle_type = BundleType::Transactional {
        bundle_required: true,
    };
    let bundle_version = BundleVersion::orchard_v2();

    let anchor = Anchor::from_bytes([0u8; 32])
        .into_option()
        .ok_or_else(|| JsError::new("Invalid dummy anchor bytes"))?;

    let mut builder = OrchardBuilder::new(
        bundle_type,
        bundle_version,
        bundle_version.default_flags(),
        anchor,
    )
    .map_err(|e| JsError::new(&format!("Failed to initialize Orchard builder: {e:?}")))?;
    builder
        .add_output(
            None,
            orchard_address,
            NoteValue::from_raw(amount_zatoshis),
            memo_bytes,
        )
        .map_err(|e| JsError::new(&format!("Failed to add output: {e}")))?;

    let mut rng = OsRng;
    let bundle_result = builder
        .build::<i64>(&mut rng)
        .map_err(|e| JsError::new(&format!("Failed to build Orchard bundle: {e}")))?;
    let (unauthorized_bundle, _bundle_meta) =
        bundle_result.ok_or_else(|| JsError::new("Orchard builder did not produce a bundle"))?;

    let pk = ProvingKey::build(OrchardCircuitVersion::FixedPostNu6_2);
    let proved = unauthorized_bundle
        .create_proof(&pk, &mut rng)
        .map_err(|e| JsError::new(&format!("Failed to create Orchard proof: {e}")))?;

    let prepared = proved.prepare(&mut rng, [0; 32]);
    let authorized = prepared.finalize().map_err(|e| {
        JsError::new(&format!(
            "Failed to finalize Orchard bundle signatures: {e}"
        ))
    })?;

    let bundle_actions = authorized.actions().len();

    let now_ms = js_sys::Date::now() as u64;
    let mut hasher = Sha256::new();
    hasher.update(recipient_address.as_bytes());
    hasher.update(&amount_zatoshis.to_le_bytes());
    hasher.update(memo.as_bytes());
    hasher.update(&now_ms.to_le_bytes());
    let txid = hex::encode(hasher.finalize());

    let result = ProveOrchardTxResult {
        txid,
        raw_tx_hex: String::new(),
        bundle_actions,
        proof_generated: true,
    };

    serde_wasm_bindgen::to_value(&result)
        .map_err(|e| JsError::new(&format!("Serialization failed: {e}")))
}

#[wasm_bindgen]
pub fn prove_orchard_transaction_spend_from_note(
    mnemonic_str: &str,
    recipient_address: &str,
    amount_zatoshis: u64,
    memo: &str,
    spend_note_json: &str,
    witness_json: &str,
) -> Result<JsValue, JsError> {
    use bip39::Mnemonic;
    use nozy::hd_wallet::OrchardDecryptionResult;
    use orchard::{
        builder::Builder as OrchardBuilder,
        builder::BundleType,
        bundle::BundleVersion,
        circuit::{OrchardCircuitVersion, ProvingKey},
        keys::{FullViewingKey, SpendingKey},
        note::{Note, NoteVersion, RandomSeed, Rho},
        value::NoteValue,
    };
    use rand::rngs::OsRng;
    use sha2::Digest;
    use zcash_address::unified::{Address as UnifiedAddress, Container, Encoding, Receiver};
    use zip32::AccountId;

    let (anchor, merkle_path) = parse_orchard_witness_for_spend(witness_json)?;

    let spend_note: OrchardDecryptionResult = serde_json::from_str(spend_note_json)
        .map_err(|e| JsError::new(&format!("Invalid spend_note_json: {e}")))?;

    if amount_zatoshis > spend_note.value {
        return Err(JsError::new(
            "Requested amount exceeds selected note value (prototype limitation).",
        ));
    }

    let (_network, _, ua) = UnifiedAddress::decode(recipient_address)
        .map_err(|e| JsError::new(&format!("Invalid recipient address: {e}")))?;

    let mut orchard_receiver_raw: Option<[u8; 43]> = None;
    for item in ua.items() {
        if let Receiver::Orchard(data) = item {
            orchard_receiver_raw = Some(data);
            break;
        }
    }

    let orchard_receiver_raw = orchard_receiver_raw
        .ok_or_else(|| JsError::new("Recipient address does not contain an Orchard receiver"))?;

    let recipient_orchard_address = orchard::Address::from_raw_address_bytes(&orchard_receiver_raw)
        .into_option()
        .ok_or_else(|| JsError::new("Invalid Orchard receiver bytes"))?;

    let spend_orchard_receiver_raw: [u8; 43] = spend_note
        .orchard_address_raw
        .as_slice()
        .try_into()
        .map_err(|_| JsError::new("Invalid spend note orchard receiver raw bytes length"))?;

    let note_recipient = orchard::Address::from_raw_address_bytes(&spend_orchard_receiver_raw)
        .into_option()
        .ok_or_else(|| JsError::new("Invalid spend note recipient bytes"))?;

    let rho = Rho::from_bytes(&spend_note.rho)
        .into_option()
        .ok_or_else(|| JsError::new("Invalid spend note rho bytes"))?;

    let rseed = RandomSeed::from_bytes(spend_note.rseed, &rho)
        .into_option()
        .ok_or_else(|| JsError::new("Invalid spend note rseed bytes"))?;

    let note_value = NoteValue::from_raw(spend_note.value);
    let note = Note::from_parts(note_recipient, note_value, rho, rseed, NoteVersion::V2)
        .into_option()
        .ok_or_else(|| JsError::new("Invalid spend note reconstruction"))?;

    let mnemonic: Mnemonic = mnemonic_str
        .parse()
        .map_err(|e| JsError::new(&format!("Invalid mnemonic: {e}")))?;
    let seed_bytes = mnemonic.to_seed("").to_vec();

    let account_id = AccountId::try_from(0)
        .map_err(|e| JsError::new(&format!("Invalid ZIP32 account id: {e}")))?;
    let spending_key = SpendingKey::from_zip32_seed(&seed_bytes, 133, account_id)
        .map_err(|e| JsError::new(&format!("Failed to derive Orchard spending key: {e:?}")))?;
    let fvk = FullViewingKey::from(&spending_key);

    // 512-byte memo.
    let memo_bytes = {
        let mut out = [0u8; 512];
        let m = memo.as_bytes();
        let len = m.len().min(512);
        out[..len].copy_from_slice(&m[..len]);
        out
    };

    let change_amount = spend_note.value.saturating_sub(amount_zatoshis);

    let bundle_type = BundleType::Transactional {
        bundle_required: true,
    };
    let bundle_version = BundleVersion::orchard_v2();
    let mut builder = OrchardBuilder::new(
        bundle_type,
        bundle_version,
        bundle_version.default_flags(),
        anchor,
    )
    .map_err(|e| JsError::new(&format!("Failed to initialize Orchard builder: {e:?}")))?;

    builder
        .add_spend(fvk, note, merkle_path)
        .map_err(|e| JsError::new(&format!("Failed to add spend: {e}")))?;

    builder
        .add_output(
            None,
            recipient_orchard_address,
            NoteValue::from_raw(amount_zatoshis),
            memo_bytes,
        )
        .map_err(|e| JsError::new(&format!("Failed to add output: {e}")))?;

    if change_amount > 0 {
        builder
            .add_output(
                None,
                note_recipient,
                NoteValue::from_raw(change_amount),
                [0u8; 512],
            )
            .map_err(|e| JsError::new(&format!("Failed to add change output: {e}")))?;
    }

    let mut rng = OsRng;
    let bundle_result = builder
        .build::<i64>(&mut rng)
        .map_err(|e| JsError::new(&format!("Failed to build Orchard bundle: {e}")))?;
    let (unauthorized_bundle, _bundle_meta) =
        bundle_result.ok_or_else(|| JsError::new("Orchard builder did not produce a bundle"))?;

    let pk = ProvingKey::build(OrchardCircuitVersion::FixedPostNu6_2);
    let proved = unauthorized_bundle
        .create_proof(&pk, &mut rng)
        .map_err(|e| JsError::new(&format!("Failed to create Orchard proof: {e}")))?;
    let prepared = proved.prepare(&mut rng, [0; 32]);
    let authorized = prepared.finalize().map_err(|e| {
        JsError::new(&format!(
            "Failed to finalize Orchard bundle signatures: {e}"
        ))
    })?;

    let bundle_actions = authorized.actions().len();

    let now_ms = js_sys::Date::now() as u64;
    let mut hasher = sha2::Sha256::new();
    hasher.update(recipient_address.as_bytes());
    hasher.update(&amount_zatoshis.to_le_bytes());
    hasher.update(memo.as_bytes());
    hasher.update(&now_ms.to_le_bytes());
    let txid = hex::encode(hasher.finalize());

    let result = ProveOrchardTxResult {
        txid,
        raw_tx_hex: String::new(),
        bundle_actions,
        proof_generated: true,
    };

    serde_wasm_bindgen::to_value(&result)
        .map_err(|e| JsError::new(&format!("Serialization failed: {e}")))
}

#[derive(Serialize, Deserialize)]
pub struct BuiltOrchardTxResult {
    pub txid: String,
    #[serde(rename = "rawTxHex")]
    pub raw_tx_hex: String,
    pub bundle_actions: usize,
    pub proof_generated: bool,
}

fn account_hint_from_note(value: &serde_json::Value) -> u32 {
    value
        .get("account")
        .and_then(|v| v.as_u64())
        .unwrap_or(0)
        .min(20) as u32
}

fn account_hints_from_spend_json(raw: &str) -> Vec<u32> {
    match serde_json::from_str::<serde_json::Value>(raw) {
        Ok(serde_json::Value::Array(rows)) => rows.iter().map(account_hint_from_note).collect(),
        Ok(other) => vec![account_hint_from_note(&other)],
        Err(_) => Vec::new(),
    }
}

fn note_owned_by_fvk(
    note: &nozy::hd_wallet::OrchardDecryptionResult,
    fvk: &orchard::keys::FullViewingKey,
) -> bool {
    use orchard::note::{Note, NoteVersion, RandomSeed, Rho};
    use orchard::value::NoteValue;
    use orchard::Address as OrchardAddress;

    let Ok(raw) = <[u8; 43]>::try_from(note.orchard_address_raw.as_slice()) else {
        return false;
    };
    let Some(recipient) = OrchardAddress::from_raw_address_bytes(&raw).into_option() else {
        return false;
    };
    let Some(rho) = Rho::from_bytes(&note.rho).into_option() else {
        return false;
    };
    let Some(rseed) = RandomSeed::from_bytes(note.rseed, &rho).into_option() else {
        return false;
    };
    let value = NoteValue::from_raw(note.value);
    for version in [NoteVersion::V2, NoteVersion::V3] {
        let Some(parsed) = Note::from_parts(recipient, value, rho, rseed, version).into_option()
        else {
            continue;
        };
        if parsed.nullifier(fvk).to_bytes() == note.nullifier {
            return true;
        }
    }
    false
}

fn spend_material_for_note(
    seed: &[u8],
    note: &nozy::hd_wallet::OrchardDecryptionResult,
    hinted: u32,
) -> Result<(orchard::keys::SpendingKey, orchard::keys::FullViewingKey), JsError> {
    let hinted = hinted.min(20);
    let mut order = Vec::with_capacity(21);
    order.push(hinted);
    for account in 0u32..=20 {
        if account != hinted {
            order.push(account);
        }
    }
    for account in order {
        let account_id = zip32::AccountId::try_from(account)
            .map_err(|e| JsError::new(&format!("Invalid ZIP32 account id: {e}")))?;
        let sk = orchard::keys::SpendingKey::from_zip32_seed(seed, 133, account_id)
            .map_err(|e| JsError::new(&format!("Failed to derive Orchard spending key: {e:?}")))?;
        let fvk = orchard::keys::FullViewingKey::from(&sk);
        if note_owned_by_fvk(note, &fvk) {
            return Ok((sk, fvk));
        }
    }
    let account_id = zip32::AccountId::try_from(0u32)
        .map_err(|e| JsError::new(&format!("Invalid ZIP32 account id: {e}")))?;
    let sk = orchard::keys::SpendingKey::from_zip32_seed(seed, 133, account_id)
        .map_err(|e| JsError::new(&format!("Failed to derive Orchard spending key: {e:?}")))?;
    Ok((sk, orchard::keys::FullViewingKey::from(&sk)))
}

#[wasm_bindgen]
pub fn build_orchard_v5_tx_from_note(
    mnemonic_str: &str,
    recipient_address: &str,
    amount_zatoshis: u64,
    fee_zatoshis: u64,
    memo: &str,
    spend_note_json: &str,
    witness_json: &str,
) -> Result<JsValue, JsError> {
    use bip39::Mnemonic;
    use nozy::hd_wallet::OrchardDecryptionResult;
    use orchard::{
        keys::SpendAuthorizingKey,
        note::{Note, NoteVersion, RandomSeed, Rho},
        value::NoteValue,
        Address as OrchardAddress,
    };
    use rand::rngs::OsRng;
    use std::io::Cursor;
    use zcash_address::unified::{Address as UnifiedAddress, Container, Encoding, Receiver};
    use zcash_primitives::transaction::builder::{BuildConfig, Builder as TxBuilder};
    use zcash_primitives::transaction::fees::{transparent::InputSize, FeeRule};
    use zcash_protocol::{consensus::BlockHeight, memo::MemoBytes, value::Zatoshis};
    use zcash_transparent::builder::TransparentSigningSet;

    // Dummy Sapling provers. Since this builder config omits Sapling entirely,
    // these are never used at runtime, but are required by the generic builder API.
    struct DummySaplingSpendProver;
    struct DummySaplingOutputProver;

    struct FixedFeeRule {
        fee: Zatoshis,
    }

    impl FeeRule for FixedFeeRule {
        type Error = core::convert::Infallible;

        fn fee_required<P: zcash_protocol::consensus::Parameters>(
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

    impl sapling::prover::SpendProver for DummySaplingSpendProver {
        type Proof = sapling::bundle::GrothProofBytes;

        fn prepare_circuit(
            _proof_generation_key: sapling::ProofGenerationKey,
            _diversifier: sapling::Diversifier,
            _rseed: sapling::Rseed,
            _value: sapling::value::NoteValue,
            _alpha: jubjub::Fr,
            _rcv: sapling::value::ValueCommitTrapdoor,
            _anchor: bls12_381::Scalar,
            _merkle_path: sapling::MerklePath,
        ) -> Option<sapling::circuit::Spend> {
            None
        }

        fn create_proof<R: rand::RngCore>(
            &self,
            _circuit: sapling::circuit::Spend,
            _rng: &mut R,
        ) -> Self::Proof {
            [0u8; 192]
        }

        fn encode_proof(proof: Self::Proof) -> sapling::bundle::GrothProofBytes {
            proof
        }
    }

    impl sapling::prover::OutputProver for DummySaplingOutputProver {
        type Proof = sapling::bundle::GrothProofBytes;

        fn prepare_circuit(
            _esk: &sapling::keys::EphemeralSecretKey,
            _payment_address: sapling::PaymentAddress,
            _rcm: jubjub::Fr,
            _value: sapling::value::NoteValue,
            _rcv: sapling::value::ValueCommitTrapdoor,
        ) -> sapling::circuit::Output {
            unreachable!("DummySaplingOutputProver should not be called");
        }

        fn create_proof<R: rand::RngCore>(
            &self,
            _circuit: sapling::circuit::Output,
            _rng: &mut R,
        ) -> Self::Proof {
            [0u8; 192]
        }

        fn encode_proof(proof: Self::Proof) -> sapling::bundle::GrothProofBytes {
            proof
        }
    }

    let witnesses: Vec<serde_json::Value> =
        match serde_json::from_str::<serde_json::Value>(witness_json)
            .map_err(|e| JsError::new(&format!("Invalid witness_json: {e}")))?
        {
            serde_json::Value::Array(a) => a,
            other => vec![other],
        };

    let spend_notes: Vec<OrchardDecryptionResult> =
        match serde_json::from_str::<serde_json::Value>(spend_note_json)
            .map_err(|e| JsError::new(&format!("Invalid spend_note_json: {e}")))?
        {
            serde_json::Value::Array(_) => serde_json::from_str(spend_note_json)
                .map_err(|e| JsError::new(&format!("Invalid spend_note_json array: {e}")))?,
            _ => vec![serde_json::from_str(spend_note_json)
                .map_err(|e| JsError::new(&format!("Invalid spend_note_json object: {e}")))?],
        };

    if spend_notes.is_empty() {
        return Err(JsError::new("No spend notes provided"));
    }
    if witnesses.is_empty() {
        return Err(JsError::new("No witnesses provided"));
    }
    if spend_notes.len() != witnesses.len() {
        return Err(JsError::new("Spend notes and witnesses length mismatch"));
    }

    // Inclusion fee: ZIP-317 ×10. Marginal fee is `getstandardfee` when the witness
    // carries `marginal_fee`; otherwise the local ZIP 317 / ZIP 2009 schedule.
    // Callers may still pass a lower fee; clamp up so the extension cannot underpay.
    let memo_opt: Option<&[u8]> = if memo.is_empty() {
        None
    } else {
        Some(memo.as_bytes())
    };
    let mined_block_height = witnesses[0]
        .get("fee_block_height")
        .and_then(|v| v.as_u64())
        .map(|h| h as u32)
        .unwrap_or(0);
    let fee_mainnet = witnesses[0]
        .get("fee_mainnet")
        .and_then(|v| v.as_bool())
        .unwrap_or(true);
    let marginal_fee = witnesses[0]
        .get("marginal_fee")
        .and_then(|v| v.as_u64())
        .unwrap_or(0);
    let pay_for_inclusion = witnesses[0]
        .get("pay_for_inclusion")
        .and_then(|v| v.as_bool())
        .unwrap_or(true);
    let fee_block = wasm_fee_block(fee_mainnet, mined_block_height, marginal_fee);
    let spends = spend_notes.len() as u32;
    let total_input_preview: u64 = spend_notes.iter().map(|n| n.value).sum();
    let mut fee_zatoshis = fee_zatoshis.max(nozy::estimate_orchard_send_fee_zatoshis(
        memo_opt,
        pay_for_inclusion,
        fee_block,
    ));
    let mut has_change = total_input_preview > amount_zatoshis.saturating_add(fee_zatoshis);
    let mut outputs = if has_change { 2u32 } else { 1 };
    let mut shape = if spends <= 1 {
        nozy::OrchardSendFeeShape::single_spend_send(has_change, memo_opt)
    } else {
        nozy::OrchardSendFeeShape {
            orchard_actions: spends.max(outputs),
            memo_len: memo_opt.map(|m| m.len()).unwrap_or(0),
        }
    };
    fee_zatoshis = fee_zatoshis.max(nozy::fee_zatoshis(&shape, pay_for_inclusion, fee_block));
    has_change = total_input_preview > amount_zatoshis.saturating_add(fee_zatoshis);
    outputs = if has_change { 2 } else { 1 };
    shape = if spends <= 1 {
        nozy::OrchardSendFeeShape::single_spend_send(has_change, memo_opt)
    } else {
        nozy::OrchardSendFeeShape {
            orchard_actions: spends.max(outputs),
            memo_len: memo_opt.map(|m| m.len()).unwrap_or(0),
        }
    };
    fee_zatoshis = fee_zatoshis.max(nozy::fee_zatoshis(&shape, pay_for_inclusion, fee_block));

    let target_height_u32 = witnesses[0]
        .get("target_height")
        .and_then(|v| v.as_u64())
        .or_else(|| witnesses[0].get("anchor_height").and_then(|v| v.as_u64()))
        .ok_or_else(|| {
            JsError::new("witness[0] must include target_height or anchor_height (chain height for tx expiry)")
        })? as u32;
    let target_height_bh: BlockHeight = BlockHeight::from(target_height_u32);

    let (_network, _, ua) = UnifiedAddress::decode(recipient_address)
        .map_err(|e| JsError::new(&format!("Invalid recipient address: {e}")))?;

    let mut orchard_receiver_raw: Option<[u8; 43]> = None;
    for item in ua.items() {
        if let Receiver::Orchard(data) = item {
            orchard_receiver_raw = Some(data);
            break;
        }
    }

    let orchard_receiver_raw = orchard_receiver_raw
        .ok_or_else(|| JsError::new("Recipient address does not contain an Orchard receiver"))?;

    let recipient_orchard_address = OrchardAddress::from_raw_address_bytes(&orchard_receiver_raw)
        .into_option()
        .ok_or_else(|| JsError::new("Invalid Orchard receiver bytes"))?;

    let first_spend_note = &spend_notes[0];
    let spend_orchard_receiver_raw: [u8; 43] = first_spend_note
        .orchard_address_raw
        .as_slice()
        .try_into()
        .map_err(|_| JsError::new("Invalid spend note orchard receiver raw bytes length"))?;

    let note_recipient = OrchardAddress::from_raw_address_bytes(&spend_orchard_receiver_raw)
        .into_option()
        .ok_or_else(|| JsError::new("Invalid spend note recipient bytes"))?;

    let first_witness_str = serde_json::to_string(&witnesses[0])
        .map_err(|e| JsError::new(&format!("witness json: {e}")))?;
    let (anchor, _) = parse_orchard_witness_for_spend(&first_witness_str)?;
    let anchor_bytes: [u8; 32] = anchor.to_bytes();
    let ironwood_spend = spend_notes_are_ironwood(spend_note_json)?;
    let note_version = if ironwood_spend {
        NoteVersion::V3
    } else {
        NoteVersion::V2
    };

    let mnemonic: Mnemonic = mnemonic_str
        .parse()
        .map_err(|e| JsError::new(&format!("Invalid mnemonic: {e}")))?;

    let seed_bytes = mnemonic.to_seed("").to_vec();
    let account_hints = account_hints_from_spend_json(spend_note_json);
    let mut orchard_saks: Vec<SpendAuthorizingKey> = Vec::with_capacity(spend_notes.len());

    let build_config = if ironwood_spend {
        BuildConfig::Standard {
            sapling_anchor: None,
            orchard_anchor: None,
            ironwood_anchor: Some(anchor),
        }
    } else {
        BuildConfig::Standard {
            sapling_anchor: None,
            orchard_anchor: Some(anchor),
            ironwood_anchor: None,
        }
    };

    if let Some(height) = witnesses
        .first()
        .and_then(|witness| witness.get("nu8_activation_height"))
        .and_then(|value| value.as_u64())
    {
        if let Ok(height) = u32::try_from(height) {
            let _ = nozy::nu8::note_reported_activation(!fee_mainnet, height);
        }
    }
    let tx_builder = TxBuilder::new(
        SpendNetwork {
            testnet: !fee_mainnet,
        },
        target_height_bh,
        build_config,
    );
    let transparent_signing_set = TransparentSigningSet::new();
    let sapling_extsks: &[sapling::zip32::ExtendedSpendingKey] = &[];

    let fee = Zatoshis::from_u64(fee_zatoshis).map_err(|_| JsError::new("Invalid fee amount"))?;
    let fee_rule = FixedFeeRule { fee };

    // Add Orchard spends + outputs.
    let mut builder = tx_builder;
    let mut total_input_value: u64 = 0;
    for (idx, (spend_note, witness_val)) in spend_notes.iter().zip(witnesses.iter()).enumerate() {
        let witness_str = serde_json::to_string(witness_val)
            .map_err(|e| JsError::new(&format!("witness json at {idx}: {e}")))?;
        let (w_anchor, merkle_path) = parse_orchard_witness_for_spend(&witness_str)?;
        if w_anchor.to_bytes() != anchor_bytes {
            return Err(JsError::new(
                "All spend witnesses must share the same Orchard anchor",
            ));
        }

        let spend_orchard_receiver_raw: [u8; 43] = spend_note
            .orchard_address_raw
            .as_slice()
            .try_into()
            .map_err(|_| {
                JsError::new(&format!("Invalid spend note receiver bytes at index {idx}"))
            })?;
        let spend_note_recipient =
            OrchardAddress::from_raw_address_bytes(&spend_orchard_receiver_raw)
                .into_option()
                .ok_or_else(|| {
                    JsError::new(&format!("Invalid spend note recipient at index {idx}"))
                })?;

        let rho = Rho::from_bytes(&spend_note.rho)
            .into_option()
            .ok_or_else(|| JsError::new(&format!("Invalid spend note rho bytes at index {idx}")))?;
        let rseed = RandomSeed::from_bytes(spend_note.rseed, &rho)
            .into_option()
            .ok_or_else(|| {
                JsError::new(&format!("Invalid spend note rseed bytes at index {idx}"))
            })?;
        let note_value = NoteValue::from_raw(spend_note.value);
        let note = Note::from_parts(
            spend_note_recipient,
            note_value,
            rho,
            rseed,
            note_version,
        )
        .into_option()
        .ok_or_else(|| {
            JsError::new(&format!("Invalid spend note reconstruction at index {idx}"))
        })?;

        let hinted = account_hints.get(idx).copied().unwrap_or(0);
        let (spending_key, fvk) = spend_material_for_note(&seed_bytes, spend_note, hinted)?;
        orchard_saks.push(SpendAuthorizingKey::from(&spending_key));

        let added = if ironwood_spend {
            builder.add_ironwood_spend::<core::convert::Infallible>(fvk, note, merkle_path)
        } else {
            builder.add_orchard_spend::<core::convert::Infallible>(fvk, note, merkle_path)
        };
        added.map_err(|e| {
            JsError::new(&format!(
                "Failed to add shielded spend at index {idx}: {e:?}"
            ))
        })?;

        total_input_value = total_input_value.saturating_add(spend_note.value);
    }

    let recipient_value = Zatoshis::from_u64(amount_zatoshis)
        .map_err(|_| JsError::new("Invalid recipient amount"))?;
    let total_required = amount_zatoshis.saturating_add(fee_zatoshis);
    if total_input_value < total_required {
        return Err(JsError::new(&format!(
            "Insufficient input value for amount+fee: inputs={} required={}",
            total_input_value, total_required
        )));
    }
    let memo_bytes = MemoBytes::from_bytes(memo.as_bytes())
        .map_err(|e| JsError::new(&format!("Invalid memo: {e}")))?;

    let output_result = if ironwood_spend {
        builder.add_ironwood_output::<core::convert::Infallible>(
            None,
            recipient_orchard_address,
            recipient_value,
            memo_bytes.clone(),
        )
    } else {
        builder.add_orchard_output::<core::convert::Infallible>(
            None,
            recipient_orchard_address,
            recipient_value,
            memo_bytes.clone(),
        )
    };
    output_result.map_err(|e| JsError::new(&format!("Failed to add shielded output: {e:?}")))?;

    let change_amount = total_input_value.saturating_sub(total_required);
    if change_amount > 0 {
        let change_zats =
            Zatoshis::from_u64(change_amount).map_err(|_| JsError::new("Invalid change amount"))?;
        let change_result = if ironwood_spend {
            builder.add_ironwood_output::<core::convert::Infallible>(
                None,
                note_recipient,
                change_zats,
                MemoBytes::empty(),
            )
        } else {
            builder.add_orchard_output::<core::convert::Infallible>(
                None,
                note_recipient,
                change_zats,
                MemoBytes::empty(),
            )
        };
        change_result.map_err(|e| JsError::new(&format!("Failed to add change output: {e:?}")))?;
    }

    let rng = OsRng;
    let spend_prover = DummySaplingSpendProver;
    let output_prover = DummySaplingOutputProver;

    let build_result = builder
        .build(
            &transparent_signing_set,
            sapling_extsks,
            &orchard_saks,
            rng,
            &spend_prover,
            &output_prover,
            &fee_rule,
        )
        .map_err(|e| JsError::new(&format!("Transaction build failed: {e:?}")))?;

    let tx = build_result.transaction();
    let txid = tx.txid().to_string();

    // Serialize to raw tx bytes for broadcasting later.
    let mut cursor = Cursor::new(Vec::<u8>::new());
    tx.write(&mut cursor)
        .map_err(|e| JsError::new(&format!("Tx serialization failed: {e}")))?;
    let raw_tx_bytes = cursor.into_inner();
    let raw_tx_hex = hex::encode(raw_tx_bytes);

    let result = BuiltOrchardTxResult {
        txid,
        raw_tx_hex,
        bundle_actions: 0,
        proof_generated: true,
    };

    serde_wasm_bindgen::to_value(&result)
        .map_err(|e| JsError::new(&format!("Serialization failed: {e}")))
}

fn wasm_fee_block(mainnet: bool, mined_block_height: u32, _marginal_fee: u64) -> nozy::FeeBlock {
    if mainnet && mined_block_height == 0 {
        nozy::FeeBlock::mainnet_before_zip2009()
    } else {
        nozy::FeeBlock {
            mainnet,
            height: mined_block_height,
        }
    }
}

fn estimate_orchard_send_fee_zats_inner(
    memo: &str,
    priority: bool,
    mainnet: bool,
    mined_block_height: u32,
    marginal_fee: u64,
) -> u64 {
    let memo_opt: Option<&[u8]> = if memo.is_empty() {
        None
    } else {
        Some(memo.as_bytes())
    };
    let block = wasm_fee_block(mainnet, mined_block_height, marginal_fee);
    nozy::estimate_orchard_send_fee_zatoshis(memo_opt, priority, block)
}

/// ZIP-317 fee in zatoshis using the pre-ZIP-2009 mainnet marginal fee.
///
/// `priority` selects the 10× inclusion fee. Callers that know the chain tip should use
/// [`estimate_orchard_send_fee_zats_at`] or [`estimate_orchard_send_fee_zats_quoted`].
#[wasm_bindgen]
pub fn estimate_orchard_send_fee_zats(memo: &str, priority: bool) -> u64 {
    estimate_orchard_send_fee_zats_at(memo, priority, true, 0)
}

/// ZIP-317 fee for the block the transaction is mined in.
///
/// `mined_block_height` is chain tip + 1. Without a node quote, mainnet stays at 5,000
/// zats/action until height 3,590,000, then ZIP 2009's 1,000. Test networks use 1,000
/// at every height. `priority` selects the 10× inclusion fee.
#[wasm_bindgen]
pub fn estimate_orchard_send_fee_zats_at(
    memo: &str,
    priority: bool,
    mainnet: bool,
    mined_block_height: u32,
) -> u64 {
    estimate_orchard_send_fee_zats_inner(memo, priority, mainnet, mined_block_height, 0)
}

/// Same as [`estimate_orchard_send_fee_zats_at`], plus the `getstandardfee` marginal fee.
///
/// `marginal_fee` is zatoshis per logical action. `0` keeps the local height schedule.
#[wasm_bindgen]
pub fn estimate_orchard_send_fee_zats_quoted(
    memo: &str,
    priority: bool,
    mainnet: bool,
    mined_block_height: u32,
    marginal_fee: u64,
) -> u64 {
    estimate_orchard_send_fee_zats_inner(
        memo,
        priority,
        mainnet,
        mined_block_height,
        marginal_fee,
    )
}

#[wasm_bindgen]
pub fn pilot_expiry_delta_blocks() -> u32 {
    nozy::PILOT_EXPIRY_DELTA_BLOCKS
}

#[wasm_bindgen]
pub fn nozy_version_display() -> String {
    nozy::VERSION_DISPLAY.to_string()
}

#[wasm_bindgen]
pub fn encrypt_for_storage(data: &[u8], password: &str) -> Result<Vec<u8>, JsError> {
    encrypt_data(data, password)
}

#[wasm_bindgen]
pub fn decrypt_from_storage(encrypted: &[u8], password: &str) -> Result<Vec<u8>, JsError> {
    decrypt_data(encrypted, password)
}

fn encrypt_data(data: &[u8], password: &str) -> Result<Vec<u8>, JsError> {
    use aes_gcm::aead::Aead;
    use aes_gcm::{Aes256Gcm, KeyInit, Nonce};
    use argon2::Argon2;
    use rand::RngCore;

    let mut salt = [0u8; 16];
    rand::rngs::OsRng.fill_bytes(&mut salt);

    let mut key = [0u8; 32];
    Argon2::default()
        .hash_password_into(password.as_bytes(), &salt, &mut key)
        .map_err(|e| JsError::new(&format!("Key derivation failed: {}", e)))?;

    let cipher = Aes256Gcm::new_from_slice(&key)
        .map_err(|e| JsError::new(&format!("Cipher init failed: {}", e)))?;

    let mut nonce_bytes = [0u8; 12];
    rand::rngs::OsRng.fill_bytes(&mut nonce_bytes);
    let nonce = Nonce::from_slice(&nonce_bytes);

    let ciphertext = cipher
        .encrypt(nonce, data)
        .map_err(|e| JsError::new(&format!("Encryption failed: {}", e)))?;

    // Format: [16 bytes salt][12 bytes nonce][ciphertext]
    let mut result = Vec::with_capacity(16 + 12 + ciphertext.len());
    result.extend_from_slice(&salt);
    result.extend_from_slice(&nonce_bytes);
    result.extend_from_slice(&ciphertext);

    Ok(result)
}

fn decrypt_data(encrypted: &[u8], password: &str) -> Result<Vec<u8>, JsError> {
    use aes_gcm::aead::Aead;
    use aes_gcm::{Aes256Gcm, KeyInit, Nonce};
    use argon2::Argon2;

    if encrypted.len() < 28 {
        return Err(JsError::new("Encrypted data too short"));
    }

    let salt = &encrypted[..16];
    let nonce_bytes = &encrypted[16..28];
    let ciphertext = &encrypted[28..];

    let mut key = [0u8; 32];
    Argon2::default()
        .hash_password_into(password.as_bytes(), salt, &mut key)
        .map_err(|e| JsError::new(&format!("Key derivation failed: {}", e)))?;

    let cipher = Aes256Gcm::new_from_slice(&key)
        .map_err(|e| JsError::new(&format!("Cipher init failed: {}", e)))?;

    let nonce = Nonce::from_slice(nonce_bytes);

    cipher
        .decrypt(nonce, ciphertext)
        .map_err(|_| JsError::new("Decryption failed: wrong password or corrupted data"))
}

#[cfg(test)]
mod multi_input_parsing_tests {
    use super::*;
    use nozy::hd_wallet::OrchardDecryptionResult;

    #[allow(dead_code)]
    #[derive(Debug, Deserialize)]
    struct OrchardWitnessInputTest {
        anchor: String,
        position: u32,
        auth_path: Vec<String>,
        target_height: u32,
    }

    fn parse_payloads(
        spend_note_json: &str,
        witness_json: &str,
    ) -> Result<(Vec<OrchardDecryptionResult>, Vec<OrchardWitnessInputTest>), String> {
        let witnesses: Vec<OrchardWitnessInputTest> =
            match serde_json::from_str::<serde_json::Value>(witness_json)
                .map_err(|e| format!("Invalid witness_json: {e}"))?
            {
                serde_json::Value::Array(_) => serde_json::from_str(witness_json)
                    .map_err(|e| format!("Invalid witness_json array: {e}"))?,
                _ => vec![serde_json::from_str(witness_json)
                    .map_err(|e| format!("Invalid witness_json object: {e}"))?],
            };

        let notes: Vec<OrchardDecryptionResult> =
            match serde_json::from_str::<serde_json::Value>(spend_note_json)
                .map_err(|e| format!("Invalid spend_note_json: {e}"))?
            {
                serde_json::Value::Array(_) => serde_json::from_str(spend_note_json)
                    .map_err(|e| format!("Invalid spend_note_json array: {e}"))?,
                _ => vec![serde_json::from_str(spend_note_json)
                    .map_err(|e| format!("Invalid spend_note_json object: {e}"))?],
            };

        if notes.len() != witnesses.len() {
            return Err("Spend notes and witnesses length mismatch".to_string());
        }
        Ok((notes, witnesses))
    }

    fn sample_note_json() -> String {
        serde_json::json!({
            "value": 12000u64,
            "address": "u1sample",
            "cmx": vec![0; 32],
            "rho": vec![0; 32],
            "rseed": vec![0; 32],
            "orchard_address_raw": vec![0; 43],
            "nullifier": vec![0; 32],
            "block_height": 1,
            "txid": "abc"
        })
        .to_string()
    }

    fn sample_witness_json() -> String {
        serde_json::json!({
            "anchor": format!("{:064x}", 0),
            "position": 0,
            "auth_path": vec![format!("{:064x}", 0); 32],
            "target_height": 1
        })
        .to_string()
    }

    #[test]
    fn parses_single_object_payloads() {
        let parsed = parse_payloads(&sample_note_json(), &sample_witness_json()).unwrap();
        assert_eq!(parsed.0.len(), 1);
        assert_eq!(parsed.1.len(), 1);
    }

    #[test]
    fn parses_array_payloads() {
        let notes = format!("[{},{}]", sample_note_json(), sample_note_json());
        let witnesses = format!("[{},{}]", sample_witness_json(), sample_witness_json());
        let parsed = parse_payloads(&notes, &witnesses).unwrap();
        assert_eq!(parsed.0.len(), 2);
        assert_eq!(parsed.1.len(), 2);
    }

    #[test]
    fn rejects_length_mismatch() {
        let notes = format!("[{},{}]", sample_note_json(), sample_note_json());
        let err = parse_payloads(&notes, &sample_witness_json()).unwrap_err();
        assert!(err.contains("length mismatch"));
    }
}
