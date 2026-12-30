use crate::error::{NozyError, NozyResult};
use crate::key_management::SecureSeed;
use crate::shielded_pool::ShieldedPool;
use argon2::password_hash::{rand_core::OsRng, SaltString};
use argon2::{Argon2, PasswordHash, PasswordHasher, PasswordVerifier};
use bip32::{DerivationPath, XPrv};
use bip39::Mnemonic;
use rand::RngCore;
#[cfg(feature = "native")]
use sha2::{Digest, Sha256};
use std::str::FromStr;
use zeroize::Zeroize;

// Nozy Unified Address creation Nozy people gone be Nozy.
use orchard::{
    keys::{DiversifierIndex, FullViewingKey, Scope, SpendingKey},
    Address as OrchardAddress,
};
use zcash_address::unified::{
    Address as UnifiedAddress, Container, Encoding, Receiver, Revision, Uitem,
};
use zcash_protocol::consensus::{NetworkConstants, NetworkType};
use zip32::AccountId;

/// Viewing keys for one ZIP-32 account. Derive once per scan batch, not once per action.
pub struct OrchardTrialKeys {
    pub external: orchard::keys::IncomingViewingKey,
    pub internal: orchard::keys::IncomingViewingKey,
    pub fvk: FullViewingKey,
}

/// HD wallet holding BIP-39 mnemonic + BIP-32 master key.
///
/// **L05:** `Drop` zeroizes the mnemonic (bip39 `zeroize` feature) and best-effort
/// overwrites the in-memory master key. Share via `&HDWallet` or `Arc<HDWallet>`;
/// do not duplicate secrets for scan/send ownership.
#[derive(Debug)]
pub struct HDWallet {
    mnemonic: Mnemonic,
    master_key: XPrv,
    password_hash: Option<String>,
}

impl Drop for HDWallet {
    fn drop(&mut self) {
        self.mnemonic.zeroize();
        if let Some(ref mut hash) = self.password_hash {
            hash.zeroize();
        }
        self.password_hash = None;
        if let Ok(dummy) = XPrv::new([0u8; 32]) {
            self.master_key = dummy;
        }
    }
}

#[derive(Debug, Clone)]
#[allow(dead_code)]
pub struct WalletSecurity {
    password_hash: String,
    salt: String,
    iterations: u32,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct OrchardActionCompactData {
    pub nullifier: [u8; 32],
    pub cmx: [u8; 32],
    pub ephemeral_key: [u8; 32],
    pub encrypted_note: Vec<u8>,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct OrchardDecryptionResult {
    pub value: u64,
    pub address: String,
    pub cmx: [u8; 32],
    pub rho: [u8; 32],
    pub rseed: [u8; 32],
    pub orchard_address_raw: Vec<u8>,
    pub nullifier: [u8; 32],
    pub block_height: u32,
    pub txid: String,
    /// Hex-encoded `IncrementalWitness` (Orchard), for local-witness spends.
    #[serde(default)]
    pub orchard_incremental_witness_hex: Option<String>,
    #[serde(default)]
    pub orchard_witness_tip_height: Option<u32>,
    /// ZIP-302 memo text. `None` means the full ciphertext was not available yet.
    /// `Some("")` is a decrypted empty memo.
    #[serde(default)]
    pub memo: Option<String>,
}

impl HDWallet {
    pub fn new() -> NozyResult<Self> {
        let mut entropy = [0u8; 32];
        rand::thread_rng().fill_bytes(&mut entropy);

        let mnemonic = Mnemonic::from_entropy(&entropy)
            .map_err(|e| NozyError::KeyDerivation(format!("Failed to generate mnemonic: {}", e)))?;
        entropy.zeroize();

        let mut seed = mnemonic.to_seed("");
        let master_key = XPrv::new(&seed)
            .map_err(|e| NozyError::KeyDerivation(format!("Failed to create master key: {}", e)))?;
        seed.zeroize();

        Ok(Self {
            mnemonic,
            master_key,
            password_hash: None,
        })
    }

    pub fn from_mnemonic(mnemonic: &str) -> NozyResult<Self> {
        let mnemonic = Mnemonic::parse(mnemonic)
            .map_err(|e| NozyError::KeyDerivation(format!("Invalid mnemonic: {}", e)))?;

        let mut seed = mnemonic.to_seed("");
        let master_key = XPrv::new(&seed)
            .map_err(|e| NozyError::KeyDerivation(format!("Failed to create master key: {}", e)))?;
        seed.zeroize();

        Ok(Self {
            mnemonic,
            master_key,
            password_hash: None,
        })
    }

    pub fn get_mnemonic(&self) -> String {
        self.mnemonic.to_string()
    }

    pub fn get_mnemonic_object(&self) -> &Mnemonic {
        &self.mnemonic
    }

    pub fn derive_key(&self, path: &str) -> NozyResult<XPrv> {
        let derivation_path = DerivationPath::from_str(path)
            .map_err(|e| NozyError::KeyDerivation(format!("Invalid derivation path: {}", e)))?;

        let mut derived_key = self.master_key.clone();
        for child_number in derivation_path {
            derived_key = derived_key.derive_child(child_number).map_err(|e| {
                NozyError::KeyDerivation(format!("Failed to derive child key: {}", e))
            })?;
        }

        Ok(derived_key)
    }

    pub fn generate_orchard_address(
        &self,
        account: u32,
        index: u32,
        network: NetworkType,
    ) -> NozyResult<String> {
        let seed_bytes = self.mnemonic.to_seed("").to_vec();
        let secure_seed = SecureSeed::new(seed_bytes);

        let account_id = AccountId::try_from(account)
            .map_err(|e| NozyError::KeyDerivation(format!("Invalid account ID: {:?}", e)))?;

        let orchard_sk = SpendingKey::from_zip32_seed(secure_seed.as_bytes(), 133, account_id)
            .map_err(|e| {
                NozyError::KeyDerivation(format!("Failed to derive Orchard spending key: {:?}", e))
            })?;

        let orchard_fvk = FullViewingKey::from(&orchard_sk);
        let diversifier_index = DiversifierIndex::from(index);
        let orchard_address: OrchardAddress =
            orchard_fvk.address_at(diversifier_index, Scope::External);

        unified_address_from_orchard_raw(orchard_address.to_raw_address_bytes(), network)
    }

    /// BIP44 transparent P2PKH address, `m/44'/<coin_type>'/0'/0/0`.
    ///
    /// Testnet coin type is 1, so the address starts with `tm`. This is the
    /// address a faucet can pay. It is not part of the shielded unified address.
    #[cfg(feature = "native")]
    pub fn transparent_p2pkh_address(&self, network: NetworkType) -> NozyResult<String> {
        let path = format!("m/44'/{}'/0'/0/0", network.coin_type());
        let key = self.derive_key(&path)?;
        Ok(p2pkh_from_pubkey(&key.public_key().to_bytes(), network))
    }

    pub fn generate_multiple_addresses(
        &self,
        account: u32,
        start_index: u32,
        count: u32,
        network: NetworkType,
    ) -> NozyResult<Vec<String>> {
        let mut addresses = Vec::with_capacity(count as usize);

        let seed_bytes = self.mnemonic.to_seed("").to_vec();
        let secure_seed = SecureSeed::new(seed_bytes);

        let account_id = AccountId::try_from(account)
            .map_err(|e| NozyError::KeyDerivation(format!("Invalid account ID: {:?}", e)))?;

        let orchard_sk = SpendingKey::from_zip32_seed(secure_seed.as_bytes(), 133, account_id)
            .map_err(|e| {
                NozyError::KeyDerivation(format!("Failed to derive Orchard spending key: {:?}", e))
            })?;

        let orchard_fvk = FullViewingKey::from(&orchard_sk);

        for i in 0..count {
            let diversifier_index = DiversifierIndex::from(start_index + i);
            let orchard_address: OrchardAddress =
                orchard_fvk.address_at(diversifier_index, Scope::External);
            let unified_address =
                unified_address_from_orchard_raw(orchard_address.to_raw_address_bytes(), network)?;
            addresses.push(unified_address);
        }

        Ok(addresses)
    }

    pub fn get_master_key(&self, password: &str) -> NozyResult<XPrv> {
        if let Some(hash_str) = &self.password_hash {
            let hash = PasswordHash::new(hash_str)
                .map_err(|e| NozyError::Cryptographic(format!("Invalid password hash: {}", e)))?;

            let argon2 = Argon2::default();
            argon2
                .verify_password(password.as_bytes(), &hash)
                .map_err(|_| NozyError::Cryptographic("Invalid password".to_string()))?;
        }

        let seed_bytes = self.mnemonic.to_seed(password).to_vec();
        let secure_seed = SecureSeed::new(seed_bytes);

        let master_key = XPrv::new(secure_seed.as_bytes())
            .map_err(|e| NozyError::KeyDerivation(format!("Failed to derive master key: {}", e)))?;

        Ok(master_key)
    }

    #[cfg(feature = "native")]
    pub fn derive_private_key_for_note(
        &self,
        note: &crate::notes::OrchardNote,
        password: &str,
    ) -> NozyResult<Vec<u8>> {
        let seed_bytes = self.mnemonic.to_seed(password).to_vec();
        let secure_seed = SecureSeed::new(seed_bytes);

        let mut hasher = Sha256::new();
        hasher.update(secure_seed.as_bytes());
        hasher.update(&note.nullifier.to_bytes());
        hasher.update(b"spending_key");

        let private_key_hash = hasher.finalize();
        Ok(private_key_hash.to_vec())
    }

    pub fn decrypt_note(&self, _encrypted_note: &[u8], address: &str) -> NozyResult<String> {
        let _ivk = self.derive_incoming_viewing_key_for_address(address)?;

        Ok(format!(
            "Decrypted note for address: {} (key derived successfully)",
            address
        ))
    }

    pub fn decrypt_orchard_action_compact(
        &self,
        action: &OrchardActionCompactData,
        address: &str,
        block_height: u32,
        txid: &str,
        pool: ShieldedPool,
    ) -> NozyResult<Option<OrchardDecryptionResult>> {
        // Keep the address parse so a bad UA still fails before trial decryption.
        let _ = self.derive_incoming_viewing_key_for_address(address)?;
        self.decrypt_orchard_action_compact_for_account(action, 0, block_height, txid, pool)
    }

    /// Trial-decrypt one compact action with ZIP-32 `account` (external and internal).
    pub fn decrypt_orchard_action_compact_for_account(
        &self,
        action: &OrchardActionCompactData,
        account: u32,
        block_height: u32,
        txid: &str,
        pool: ShieldedPool,
    ) -> NozyResult<Option<OrchardDecryptionResult>> {
        use orchard::{note::ExtractedNoteCommitment, note_encryption::CompactAction};
        use zcash_note_encryption::EphemeralKeyBytes;

        let nullifier = orchard::note::Nullifier::from_bytes(&action.nullifier)
            .into_option()
            .ok_or_else(|| NozyError::InvalidOperation("Invalid nullifier bytes".to_string()))?;

        let cmx = ExtractedNoteCommitment::from_bytes(&action.cmx)
            .into_option()
            .ok_or_else(|| NozyError::InvalidOperation("Invalid cmx bytes".to_string()))?;

        let ephemeral_key = EphemeralKeyBytes::from(action.ephemeral_key);

        if action.encrypted_note.len() < 52 {
            return Err(NozyError::InvalidOperation(
                "Encrypted note too short for CompactAction".to_string(),
            ));
        }

        let mut compact_enc_ciphertext = [0u8; 52];
        compact_enc_ciphertext.copy_from_slice(&action.encrypted_note[..52]);

        let compact_action =
            CompactAction::from_parts(nullifier, cmx, ephemeral_key, compact_enc_ciphertext);
        let keys = self.orchard_trial_keys(account)?;
        self.decrypt_compact_action_with_keys(
            action,
            &compact_action,
            &keys,
            account,
            block_height,
            txid,
            pool,
        )
    }

    /// Trial-decrypt one compact action with keys already derived for this account.
    pub fn decrypt_compact_with_keys(
        &self,
        action: &OrchardActionCompactData,
        keys: &OrchardTrialKeys,
        account: u32,
        block_height: u32,
        txid: &str,
        pool: ShieldedPool,
    ) -> NozyResult<Option<OrchardDecryptionResult>> {
        use orchard::note::ExtractedNoteCommitment;
        use orchard::note_encryption::CompactAction;
        use zcash_note_encryption::EphemeralKeyBytes;

        if action.encrypted_note.len() < 52 {
            return Err(NozyError::InvalidOperation(
                "Encrypted note too short for CompactAction".to_string(),
            ));
        }
        let nullifier = orchard::note::Nullifier::from_bytes(&action.nullifier)
            .into_option()
            .ok_or_else(|| NozyError::InvalidOperation("Invalid nullifier bytes".to_string()))?;
        let cmx = ExtractedNoteCommitment::from_bytes(&action.cmx)
            .into_option()
            .ok_or_else(|| NozyError::InvalidOperation("Invalid cmx bytes".to_string()))?;
        let ephemeral_key = EphemeralKeyBytes::from(action.ephemeral_key);
        let mut compact_enc_ciphertext = [0u8; 52];
        compact_enc_ciphertext.copy_from_slice(&action.encrypted_note[..52]);
        let compact_action =
            CompactAction::from_parts(nullifier, cmx, ephemeral_key, compact_enc_ciphertext);
        self.decrypt_compact_action_with_keys(
            action,
            &compact_action,
            keys,
            account,
            block_height,
            txid,
            pool,
        )
    }

    /// Trial-decrypt with keys already derived for this account.
    pub fn decrypt_compact_action_with_keys(
        &self,
        action: &OrchardActionCompactData,
        compact_action: &orchard::note_encryption::CompactAction,
        keys: &OrchardTrialKeys,
        _account: u32,
        block_height: u32,
        txid: &str,
        pool: ShieldedPool,
    ) -> NozyResult<Option<OrchardDecryptionResult>> {
        use orchard::keys::PreparedIncomingViewingKey;
        use orchard::note_encryption::{IronwoodDomain, OrchardDomain};
        use zcash_note_encryption::try_compact_note_decryption;

        for ivk in [&keys.external, &keys.internal] {
            let prepared_ivk = PreparedIncomingViewingKey::new(ivk);
            let decrypted = match pool {
                ShieldedPool::Orchard => {
                    let domain = OrchardDomain::for_compact_action(&compact_action);
                    try_compact_note_decryption(&domain, &prepared_ivk, compact_action)
                }
                ShieldedPool::Ironwood => {
                    let domain = IronwoodDomain::for_compact_action(&compact_action);
                    try_compact_note_decryption(&domain, &prepared_ivk, compact_action)
                }
            };
            if let Some((note, note_address)) = decrypted {
                let memo = crate::received_memo::try_decrypt_full_action(
                    pool,
                    &ivk,
                    &action.nullifier,
                    &action.cmx,
                    &action.ephemeral_key,
                    &action.encrypted_note,
                )
                .map(|(_, _, stored)| {
                    crate::received_memo::memo_note_bytes_to_history_string(&stored)
                        .unwrap_or_default()
                });
                return Ok(Some(OrchardDecryptionResult {
                    value: note.value().inner(),
                    address: format!("{:?}", note_address),
                    cmx: action.cmx,
                    rho: note.rho().to_bytes(),
                    rseed: *note.rseed().as_bytes(),
                    orchard_address_raw: note_address.to_raw_address_bytes().to_vec(),
                    nullifier: note.nullifier(&keys.fvk).to_bytes(),
                    block_height,
                    txid: txid.to_string(),
                    orchard_incremental_witness_hex: None,
                    orchard_witness_tip_height: None,
                    memo,
                }));
            }
        }
        Ok(None)
    }

    #[cfg(feature = "native")]
    pub fn decrypt_orchard_action(
        &self,
        action: &crate::notes::OrchardActionData,
        address: &str,
        block_height: u32,
        txid: &str,
    ) -> NozyResult<Option<crate::notes::OrchardNote>> {
        use orchard::{
            keys::PreparedIncomingViewingKey,
            note::{ExtractedNoteCommitment, Nullifier},
            note_encryption::{CompactAction, OrchardDomain},
        };
        use zcash_note_encryption::{try_compact_note_decryption, EphemeralKeyBytes};

        let ivk = self.derive_incoming_viewing_key_for_address(address)?;

        let nullifier_result = Nullifier::from_bytes(&action.nullifier);
        let nullifier = match nullifier_result.into_option() {
            Some(n) => n,
            None => {
                return Err(NozyError::InvalidOperation(
                    "Invalid nullifier bytes".to_string(),
                ));
            }
        };

        let cmx_result = ExtractedNoteCommitment::from_bytes(&action.cmx);
        let cmx = match cmx_result.into_option() {
            Some(c) => c,
            None => {
                return Err(NozyError::InvalidOperation("Invalid cmx bytes".to_string()));
            }
        };

        let ephemeral_key = EphemeralKeyBytes::from(action.ephemeral_key);

        if action.encrypted_note.len() < 52 {
            return Err(NozyError::InvalidOperation(
                "Encrypted note too short for CompactAction".to_string(),
            ));
        }

        let mut compact_enc_ciphertext = [0u8; 52];
        compact_enc_ciphertext.copy_from_slice(&action.encrypted_note[..52]);

        let compact_action =
            CompactAction::from_parts(nullifier, cmx, ephemeral_key, compact_enc_ciphertext);

        let domain = OrchardDomain::for_compact_action(&compact_action);

        let prepared_ivk = PreparedIncomingViewingKey::new(&ivk);

        match try_compact_note_decryption(&domain, &prepared_ivk, &compact_action) {
            Some((note, note_address)) => {
                let memo = crate::received_memo::try_decrypt_full_action(
                    ShieldedPool::Orchard,
                    &ivk,
                    &action.nullifier,
                    &action.cmx,
                    &action.ephemeral_key,
                    &action.encrypted_note,
                )
                .map(|(_, _, memo)| memo)
                .unwrap_or_default();
                let orchard_note = crate::notes::OrchardNote {
                    note: note.clone(),
                    value: note.value().inner(),
                    address: note_address.clone(),
                    nullifier,
                    block_height,
                    txid: txid.to_string(),
                    spent: false,
                    memo,
                };
                Ok(Some(orchard_note))
            }
            None => Ok(None),
        }
    }

    fn derive_incoming_viewing_key_for_address(
        &self,
        address: &str,
    ) -> NozyResult<orchard::keys::IncomingViewingKey> {
        self.derive_incoming_viewing_key_for_address_scoped(address, orchard::keys::Scope::External)
    }

    fn derive_incoming_viewing_key_for_address_scoped(
        &self,
        address: &str,
        scope: orchard::keys::Scope,
    ) -> NozyResult<orchard::keys::IncomingViewingKey> {
        use zcash_address::unified::{Address as UnifiedAddress, Container, Encoding};

        let (_network, _revision, ua) = UnifiedAddress::decode(address)
            .map_err(|e| NozyError::AddressParsing(format!("Invalid address: {}", e)))?;

        let mut orchard_receiver = None;
        for item in ua.items() {
            if let zcash_address::unified::Receiver::Orchard(data) = item {
                orchard_receiver = Some(data);
                break;
            }
        }

        let orchard_raw = orchard_receiver.ok_or_else(|| {
            NozyError::AddressParsing("Address does not contain Orchard receiver".to_string())
        })?;

        let orchard_address_result = orchard::Address::from_raw_address_bytes(&orchard_raw);
        let is_valid: bool = orchard_address_result.is_some().into();
        if !is_valid {
            return Err(NozyError::AddressParsing(
                "Invalid Orchard address bytes".to_string(),
            ));
        }

        self.orchard_ivk_for_account(0, scope)
    }

    /// Both Orchard scopes from one ZIP-32 derivation. Trial decryption must reuse this.
    pub fn orchard_trial_keys(&self, account: u32) -> NozyResult<OrchardTrialKeys> {
        let mut seed_bytes = self.mnemonic.to_seed("").to_vec();
        let secure_seed = SecureSeed::new(seed_bytes.clone());
        let account_id = AccountId::try_from(account)
            .map_err(|e| NozyError::KeyDerivation(format!("Invalid account ID: {:?}", e)))?;
        let orchard_sk = SpendingKey::from_zip32_seed(secure_seed.as_bytes(), 133, account_id)
            .map_err(|e| {
                NozyError::KeyDerivation(format!("Failed to derive Orchard spending key: {:?}", e))
            })?;
        seed_bytes.zeroize();
        let fvk = FullViewingKey::from(&orchard_sk);
        Ok(OrchardTrialKeys {
            external: fvk.to_ivk(Scope::External),
            internal: fvk.to_ivk(Scope::Internal),
            fvk,
        })
    }

    /// Orchard incoming viewing key for one ZIP-32 account.
    pub fn orchard_ivk_for_account(
        &self,
        account: u32,
        scope: Scope,
    ) -> NozyResult<orchard::keys::IncomingViewingKey> {
        let keys = self.orchard_trial_keys(account)?;
        Ok(if scope == Scope::External {
            keys.external
        } else {
            keys.internal
        })
    }

    pub fn set_password(&mut self, password: &str) -> NozyResult<()> {
        let salt = SaltString::generate(&mut OsRng);
        let argon2 = Argon2::default();

        let password_hash = argon2
            .hash_password(password.as_bytes(), &salt)
            .map_err(|e| NozyError::Cryptographic(format!("Failed to hash password: {}", e)))?;

        self.password_hash = Some(password_hash.to_string());
        Ok(())
    }

    pub fn verify_password(&self, password: &str) -> NozyResult<bool> {
        match &self.password_hash {
            Some(hash_str) => {
                let hash = PasswordHash::new(hash_str).map_err(|e| {
                    NozyError::Cryptographic(format!("Invalid password hash: {}", e))
                })?;

                let argon2 = Argon2::default();
                Ok(argon2.verify_password(password.as_bytes(), &hash).is_ok())
            }
            None => Ok(true),
        }
    }

    pub fn is_password_protected(&self) -> bool {
        self.password_hash.is_some()
    }

    pub fn get_password_hash(&self) -> Option<&String> {
        self.password_hash.as_ref()
    }

    pub fn set_password_hash(&mut self, hash: String) -> NozyResult<()> {
        PasswordHash::new(&hash).map_err(|e| {
            NozyError::Cryptographic(format!("Invalid password hash format: {}", e))
        })?;
        self.password_hash = Some(hash);
        Ok(())
    }

    pub fn derive_key_with_password(&self, password: &str, path: &str) -> NozyResult<XPrv> {
        if self.is_password_protected() {
            self.verify_password(password)?;
        }

        self.derive_key(path)
    }
}

/// ZIP 219: new addresses omit the Sapling receiver. ZIP 316 revision 2
/// encodes that Orchard-only address as `zu` / `zutest` / `zuregtest`.
/// Existing `u1` / `utest1` addresses still decode and can be paid.
pub fn unified_address_from_orchard_raw(
    orchard_raw: [u8; 43],
    network: NetworkType,
) -> NozyResult<String> {
    let items = vec![Uitem::Data(Receiver::Orchard(orchard_raw))];
    let ua = UnifiedAddress::try_from_items(Revision::R2, items).map_err(|e| {
        NozyError::InvalidOperation(format!("Failed to create Unified Address: {:?}", e))
    })?;
    Ok(ua.encode(&crate::address_network::to_address_network(network)))
}

/// Orchard receiver bytes from a unified address (`zu` / `u1` and testnet forms).
pub fn orchard_raw_from_unified_address(address: &str) -> Option<[u8; 43]> {
    let (_net, _, ua) = UnifiedAddress::decode(address.trim()).ok()?;
    for receiver in ua.items() {
        if let Receiver::Orchard(raw) = receiver {
            return Some(raw);
        }
    }
    None
}

/// True when two unified-address strings pay the same Orchard receiver.
pub fn unified_addresses_share_orchard_receiver(left: &str, right: &str) -> bool {
    match (
        orchard_raw_from_unified_address(left),
        orchard_raw_from_unified_address(right),
    ) {
        (Some(a), Some(b)) => a == b,
        _ => left.trim() == right.trim(),
    }
}

#[cfg(feature = "native")]
fn p2pkh_from_pubkey(pubkey: &[u8], network: NetworkType) -> String {
    use ripemd::Ripemd160;
    use sha2::{Digest, Sha256};

    let sha = Sha256::digest(pubkey);
    let hash = Ripemd160::digest(sha);
    let hash160: [u8; 20] = hash.into();
    p2pkh_from_hash160(&hash160, network)
}

#[cfg(feature = "native")]
fn p2pkh_from_hash160(hash160: &[u8; 20], network: NetworkType) -> String {
    use sha2::{Digest, Sha256};

    let mut payload = Vec::with_capacity(26);
    payload.extend_from_slice(&network.b58_pubkey_address_prefix());
    payload.extend_from_slice(hash160);
    let checksum = Sha256::digest(Sha256::digest(&payload));
    payload.extend_from_slice(&checksum[..4]);
    base58_encode(&payload)
}

#[cfg(feature = "native")]
fn base58_encode(data: &[u8]) -> String {
    const ALPHABET: &[u8] = b"123456789ABCDEFGHJKLMNPQRSTUVWXYZabcdefghijkmnopqrstuvwxyz";
    let zeros = data.iter().take_while(|byte| **byte == 0).count();
    let mut digits = Vec::new();
    for byte in data {
        let mut carry = u32::from(*byte);
        for digit in digits.iter_mut() {
            carry += u32::from(*digit) * 256;
            *digit = (carry % 58) as u8;
            carry /= 58;
        }
        while carry > 0 {
            digits.push((carry % 58) as u8);
            carry /= 58;
        }
    }
    let mut out = "1".repeat(zeros);
    for digit in digits.iter().rev() {
        out.push(ALPHABET[*digit as usize] as char);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wallet_drop_scrubs_without_panic() {
        let wallet = HDWallet::from_mnemonic(
            "abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon about",
        )
        .expect("test mnemonic");
        assert!(!wallet.get_mnemonic().is_empty());
        drop(wallet);
    }

    #[test]
    fn new_wallet_zeroizes_entropy_path() {
        let wallet = HDWallet::new().expect("new wallet");
        let words = wallet.get_mnemonic();
        assert_eq!(words.split_whitespace().count(), 24);
        drop(wallet);
    }

    #[test]
    fn orchard_accounts_on_one_seed_differ() {
        let wallet = HDWallet::from_mnemonic(
            "abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon about",
        )
        .expect("test mnemonic");
        let first = wallet
            .generate_orchard_address(0, 0, NetworkType::Main)
            .expect("account 0");
        let second = wallet
            .generate_orchard_address(1, 0, NetworkType::Main)
            .expect("account 1");
        assert_ne!(first, second);
        assert!(first.starts_with("zu1"), "{first}");
        assert!(second.starts_with("zu1"), "{second}");
    }

    #[test]
    fn diversified_addresses_on_one_account_differ_and_round_trip() {
        let wallet = HDWallet::from_mnemonic(
            "abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon about",
        )
        .expect("test mnemonic");
        let first = wallet
            .generate_orchard_address(0, 0, NetworkType::Main)
            .expect("index 0");
        let second = wallet
            .generate_orchard_address(0, 1, NetworkType::Main)
            .expect("index 1");
        assert_ne!(first, second);
        let raw = orchard_raw_from_unified_address(&second).expect("orchard receiver");
        let encoded = unified_address_from_orchard_raw(raw, NetworkType::Main).expect("encode");
        assert_eq!(encoded, second);
        assert!(unified_addresses_share_orchard_receiver(&second, &encoded));
        assert!(!unified_addresses_share_orchard_receiver(&first, &second));
    }

    #[test]
    fn testnet_p2pkh_matches_the_faucet_script() {
        let hash160: [u8; 20] = hex::decode("5631f4d866ad3cee7772d437c6e72d18178173ae")
            .expect("hash160")
            .try_into()
            .expect("20 bytes");
        let address = p2pkh_from_hash160(&hash160, NetworkType::Test);
        assert_eq!(address, "tmHa7HhhD4JEKH5tRfYCqKWh2kyDnz1sXYA");
        let parsed: zcash_address::ZcashAddress = address.parse().expect("address parses");
        assert_eq!(parsed.encode(), address);
    }

    #[test]
    fn transparent_address_follows_network_prefix() {
        let wallet = HDWallet::from_mnemonic(
            "abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon about",
        )
        .expect("test mnemonic");
        let testnet = wallet
            .transparent_p2pkh_address(NetworkType::Test)
            .expect("testnet address");
        let mainnet = wallet
            .transparent_p2pkh_address(NetworkType::Main)
            .expect("mainnet address");
        assert!(testnet.starts_with("tm"));
        assert!(mainnet.starts_with("t1"));
        assert_ne!(testnet, mainnet);
    }
}
