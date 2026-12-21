//! Air-gapped Orchard PCZT signing.
//!
//! Desktop builds a proved transaction and calls [`redact_pczt_for_signer`]. The signer
//! reads the recipient, amount, and fee from those bytes, then calls
//! [`sign_pczt_orchard_spends`]. This module does not sync, talk to lightwalletd, or
//! broadcast. Issue #372.
//!
//! Spend full viewing keys and spend values are crate-private on `pczt`. A key that
//! cannot sign is refused by [`sign_pczt_orchard_spends`]; the review calls that check
//! before it returns a payment to show.

use crate::error::{NozyError, NozyResult};
use crate::hd_wallet::HDWallet;
use orchard::keys::{FullViewingKey, Scope, SpendAuthorizingKey, SpendingKey};
use pczt::roles::signer::Signer;
use pczt::Pczt;
use zcash_address::unified::{Container, Encoding};
use zcash_keys::keys::UnifiedFullViewingKey;
use zcash_protocol::consensus::{MainNetwork, NetworkType, TestNetwork};
use zeroize::Zeroize;

pub const UR_TYPE_ZCASH_PCZT: &str = "zcash-pczt";
pub const DEFAULT_UR_FRAGMENT_SIZE: usize = 200;

/// What the signer shows before it signs. Taken from the PCZT, not from a caption.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OrchardSendReview {
    /// Mainnet unified address containing the Orchard receiver this output pays.
    pub recipient: String,
    pub amount_zatoshis: u64,
    pub fee_zatoshis: u64,
}

/// Mainnet receive address (`u1`) and unified full viewing key (`uview1`) for account 0.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MainnetSignerIdentity {
    pub receive_address: String,
    pub ufvk: String,
}

/// Strip local-wallet metadata before sending PCZT to a signer (matches zafu/zcli redaction).
pub fn redact_pczt_for_signer(pczt: Pczt) -> Pczt {
    pczt::roles::redactor::Redactor::new(pczt)
        .redact_global_with(|mut g| {
            g.clear_proprietary();
        })
        .redact_orchard_with(|mut o| {
            o.redact_actions(|mut a| {
                a.clear_spend_witness();
                a.clear_spend_zip32_derivation();
                a.clear_spend_dummy_sk();
                a.clear_spend_proprietary();
                a.clear_output_zip32_derivation();
                a.clear_output_user_address();
                a.clear_output_proprietary();
            });
        })
        .redact_transparent_with(|mut t| {
            t.redact_outputs(|mut o| {
                o.clear_user_address();
                o.clear_proprietary();
            });
        })
        .finish()
}

/// Export the wallet's UFVK (ZIP-316) for watch-only pairing.
/// Account 0 is the personal account used by Keystone and the signer.
pub fn export_ufvk_from_wallet(wallet: &HDWallet, network: NetworkType) -> NozyResult<String> {
    export_ufvk_for_account(wallet, network, 0)
}

/// Export a viewing key for one Orchard account. Business checkout uses account 1.
pub fn export_ufvk_for_account(
    wallet: &HDWallet,
    network: NetworkType,
    account: u32,
) -> NozyResult<String> {
    use zcash_keys::keys::UnifiedSpendingKey;
    use zip32::AccountId;

    let mut seed_bytes = wallet.get_mnemonic_object().to_seed("").to_vec();
    let account = AccountId::try_from(account)
        .map_err(|e| NozyError::KeyDerivation(format!("Invalid account ID: {e:?}")))?;

    let exported = match network {
        NetworkType::Main => {
            let usk =
                UnifiedSpendingKey::from_seed(&MainNetwork, &seed_bytes, account).map_err(|e| {
                    NozyError::KeyDerivation(format!(
                        "Failed to derive unified spending key: {e:?}"
                    ))
                })?;
            Ok(usk.to_unified_full_viewing_key().encode(&MainNetwork))
        }
        NetworkType::Test | NetworkType::Regtest => {
            let usk =
                UnifiedSpendingKey::from_seed(&TestNetwork, &seed_bytes, account).map_err(|e| {
                    NozyError::KeyDerivation(format!(
                        "Failed to derive unified spending key: {e:?}"
                    ))
                })?;
            Ok(usk.to_unified_full_viewing_key().encode(&TestNetwork))
        }
    };
    seed_bytes.zeroize();
    exported
}

/// Validate a UFVK imported for watch-only pairing.
pub fn validate_ufvk(ufvk: &str, network: NetworkType) -> NozyResult<()> {
    let ufvk = match network {
        NetworkType::Main => UnifiedFullViewingKey::decode(&MainNetwork, ufvk),
        NetworkType::Test | NetworkType::Regtest => {
            UnifiedFullViewingKey::decode(&TestNetwork, ufvk)
        }
    }
    .map_err(|e| NozyError::InvalidOperation(format!("Invalid UFVK: {e}")))?;
    if ufvk.orchard().is_none() {
        return Err(NozyError::InvalidOperation(
            "UFVK must include an Orchard receiver for NozyWallet".to_string(),
        ));
    }
    Ok(())
}

/// Derive the default-account Orchard spending key (ZIP-32 coin type 133).
pub fn orchard_spending_key_from_wallet(wallet: &HDWallet) -> NozyResult<SpendingKey> {
    use zip32::AccountId;

    let seed_bytes = wallet.get_mnemonic_object().to_seed("");
    let account = AccountId::try_from(0)
        .map_err(|e| NozyError::KeyDerivation(format!("Invalid account ID: {e:?}")))?;
    SpendingKey::from_zip32_seed(&seed_bytes, 133, account).map_err(|e| {
        NozyError::KeyDerivation(format!("Failed to derive Orchard spending key: {e:?}"))
    })
}

/// Add Orchard spend authorization signatures to a proved, IO-finalized PCZT.
pub fn sign_pczt_orchard_spends(
    pczt_bytes: &[u8],
    spending_key: &SpendingKey,
) -> NozyResult<Vec<u8>> {
    let pczt = Pczt::parse(pczt_bytes)
        .map_err(|e| NozyError::InvalidOperation(format!("PCZT parse failed: {e:?}")))?;

    let action_count = pczt.orchard().actions().len();
    if action_count == 0 {
        return Err(NozyError::InvalidOperation(
            "PCZT has no Orchard actions to sign".to_string(),
        ));
    }

    let ask = SpendAuthorizingKey::from(spending_key);
    let mut signer = Signer::new(pczt)
        .map_err(|e| NozyError::InvalidOperation(format!("PCZT signer init failed: {e:?}")))?;

    let mut signed_any = false;
    for index in 0..action_count {
        if signer.sign_orchard(index, &ask).is_ok() {
            signed_any = true;
        }
    }

    if !signed_any {
        return Err(NozyError::InvalidOperation(
            "This spend key cannot sign the transaction".to_string(),
        ));
    }

    signer
        .finish()
        .serialize()
        .map_err(|e| NozyError::InvalidOperation(format!("PCZT serialize failed: {e:?}")))
}

fn require_24_word_phrase(mnemonic: &str) -> NozyResult<HDWallet> {
    let wallet = HDWallet::from_mnemonic(mnemonic.trim())?;
    let words = wallet.get_mnemonic().split_whitespace().count();
    if words != 24 {
        return Err(NozyError::KeyDerivation(
            "The signer requires a 24-word recovery phrase".to_string(),
        ));
    }
    Ok(wallet)
}

/// Mainnet account-0 address and viewing key. The phrase must be 24 words.
pub fn mainnet_signer_identity(mnemonic: &str) -> NozyResult<MainnetSignerIdentity> {
    let wallet = require_24_word_phrase(mnemonic)?;
    let receive_address = wallet.generate_orchard_address(0, 0, NetworkType::Main)?;
    let ufvk = export_ufvk_from_wallet(&wallet, NetworkType::Main)?;
    if !receive_address.starts_with("zu1") || !ufvk.starts_with("uview1") {
        return Err(NozyError::InvalidOperation(
            "Signer is mainnet-only".to_string(),
        ));
    }
    Ok(MainnetSignerIdentity {
        receive_address,
        ufvk,
    })
}

/// Read one mainnet Orchard payment from a proved PCZT and refuse a key that cannot sign it.
pub fn review_mainnet_orchard_pczt(
    mnemonic: &str,
    pczt_bytes: &[u8],
) -> NozyResult<OrchardSendReview> {
    let wallet = require_24_word_phrase(mnemonic)?;
    let review = review_orchard_send(&wallet, pczt_bytes)?;
    let spending_key = orchard_spending_key_from_wallet(&wallet)?;
    // Confirms the spend key matches. The signed bytes are discarded; the caller signs
    // again when the person accepts the review.
    sign_pczt_orchard_spends(pczt_bytes, &spending_key)?;
    Ok(review)
}

/// Review, then return the signed PCZT bytes.
pub fn sign_mainnet_orchard_pczt(mnemonic: &str, pczt_bytes: &[u8]) -> NozyResult<Vec<u8>> {
    let wallet = require_24_word_phrase(mnemonic)?;
    let _review = review_orchard_send(&wallet, pczt_bytes)?;
    let spending_key = orchard_spending_key_from_wallet(&wallet)?;
    sign_pczt_orchard_spends(pczt_bytes, &spending_key)
}

fn review_orchard_send(wallet: &HDWallet, pczt_bytes: &[u8]) -> NozyResult<OrchardSendReview> {
    let pczt = Pczt::parse(pczt_bytes)
        .map_err(|e| NozyError::InvalidOperation(format!("PCZT parse failed: {e:?}")))?;

    if !pczt.sapling().spends().is_empty() || !pczt.sapling().outputs().is_empty() {
        return Err(NozyError::InvalidOperation(
            "This signer only signs Orchard shielded sends".to_string(),
        ));
    }
    if !pczt.transparent().inputs().is_empty() || !pczt.transparent().outputs().is_empty() {
        return Err(NozyError::InvalidOperation(
            "This signer only signs Orchard shielded sends".to_string(),
        ));
    }
    if !pczt.ironwood().actions().is_empty() {
        return Err(NozyError::InvalidOperation(
            "Ironwood signing is not available on this signer".to_string(),
        ));
    }

    let (magnitude, negative) = *pczt.orchard().value_sum();
    if negative {
        return Err(NozyError::InvalidOperation(
            "This signer only confirms a shielded send that pays a fee".to_string(),
        ));
    }

    let spending_key = orchard_spending_key_from_wallet(wallet)?;
    let fvk = FullViewingKey::from(&spending_key);
    let change_raw = fvk
        .to_ivk(Scope::Internal)
        .address_at(0u64)
        .to_raw_address_bytes();

    let mut payments: Vec<(String, u64)> = Vec::new();
    for action in pczt.orchard().actions() {
        let output = action.output();
        let value = (*output.value()).ok_or_else(|| {
            NozyError::InvalidOperation(
                "The transaction does not show an output amount".to_string(),
            )
        })?;
        if value == 0 {
            continue;
        }
        let recipient_raw = output.recipient().as_ref().ok_or_else(|| {
            NozyError::InvalidOperation("The transaction does not show a recipient".to_string())
        })?;
        if let Some(caption) = output.user_address().as_ref() {
            if !unified_contains_orchard(caption, recipient_raw) {
                return Err(NozyError::InvalidOperation(
                    "The address stored on the output does not match its Orchard receiver"
                        .to_string(),
                ));
            }
        }
        if recipient_raw == &change_raw {
            continue;
        }
        payments.push((encode_mainnet_orchard_receiver(recipient_raw)?, value));
    }

    let (recipient, amount_zatoshis) = match payments.as_slice() {
        [(recipient, amount)] => (recipient.clone(), *amount),
        [] => {
            return Err(NozyError::InvalidOperation(
                "This transaction has no Orchard recipient".to_string(),
            ))
        }
        _ => {
            return Err(NozyError::InvalidOperation(
                "This signer confirms one Orchard recipient".to_string(),
            ))
        }
    };

    Ok(OrchardSendReview {
        recipient,
        amount_zatoshis,
        fee_zatoshis: magnitude,
    })
}

fn unified_contains_orchard(address: &str, raw: &[u8; 43]) -> bool {
    let Ok((_, _, ua)) = zcash_address::unified::Address::decode(address) else {
        return false;
    };
    ua.items().iter().any(
        |item| matches!(item, zcash_address::unified::Receiver::Orchard(bytes) if bytes == raw),
    )
}

fn encode_mainnet_orchard_receiver(raw: &[u8; 43]) -> NozyResult<String> {
    let addr = orchard::Address::from_raw_address_bytes(raw)
        .into_option()
        .ok_or_else(|| {
            NozyError::AddressParsing("Invalid Orchard receiver in the transaction".to_string())
        })?;
    let ua = zcash_address::unified::Address::try_from_items(
        zcash_address::unified::Revision::R2,
        vec![zcash_address::unified::Uitem::Data(
            zcash_address::unified::Receiver::Orchard(addr.to_raw_address_bytes()),
        )],
    )
    .map_err(|e| NozyError::AddressParsing(format!("Could not encode the recipient: {e:?}")))?;
    let encoded = ua.encode(&crate::address_network::to_address_network(
        NetworkType::Main,
    ));
    if !encoded.starts_with("zu1") {
        return Err(NozyError::InvalidOperation(
            "Signer is mainnet-only".to_string(),
        ));
    }
    Ok(encoded)
}

/// CBOR map `{1: bytes}` envelope expected by the `zcash-pczt` UR type.
pub fn wrap_pczt_cbor(pczt_bytes: &[u8]) -> Vec<u8> {
    let mut cbor = Vec::with_capacity(pczt_bytes.len() + 8);
    cbor.push(0xa1); // map(1)
    cbor.push(0x01); // key 1
    encode_cbor_bytes(pczt_bytes, &mut cbor);
    cbor
}

pub fn unwrap_pczt_cbor(cbor: &[u8]) -> NozyResult<Vec<u8>> {
    if cbor.len() < 3 || cbor[0] != 0xa1 {
        return Err(NozyError::InvalidOperation(
            "Invalid PCZT CBOR envelope (expected map)".to_string(),
        ));
    }
    if cbor[1] != 0x01 {
        return Err(NozyError::InvalidOperation(
            "Invalid PCZT CBOR envelope (expected key 1)".to_string(),
        ));
    }
    decode_cbor_bytes(&cbor[2..])
}

fn encode_cbor_bytes(data: &[u8], out: &mut Vec<u8>) {
    let len = data.len();
    if len <= 23 {
        out.push(0x40 + len as u8);
    } else if len <= 255 {
        out.push(0x58);
        out.push(len as u8);
    } else if len <= 65535 {
        out.push(0x59);
        out.extend_from_slice(&(len as u16).to_be_bytes());
    } else {
        out.push(0x5a);
        out.extend_from_slice(&(len as u32).to_be_bytes());
    }
    out.extend_from_slice(data);
}

fn decode_cbor_bytes(cbor: &[u8]) -> NozyResult<Vec<u8>> {
    if cbor.is_empty() {
        return Err(NozyError::InvalidOperation(
            "Truncated CBOR bytes field".to_string(),
        ));
    }
    let (len, header_len) = match cbor[0] {
        b if (0x40..=0x57).contains(&b) => ((b - 0x40) as usize, 1),
        0x58 if cbor.len() >= 2 => (cbor[1] as usize, 2),
        0x59 if cbor.len() >= 3 => (u16::from_be_bytes([cbor[1], cbor[2]]) as usize, 3),
        0x5a if cbor.len() >= 5 => (
            u32::from_be_bytes([cbor[1], cbor[2], cbor[3], cbor[4]]) as usize,
            5,
        ),
        _ => {
            return Err(NozyError::InvalidOperation(
                "Unsupported CBOR bytes prefix".to_string(),
            ))
        }
    };
    let start: usize = header_len;
    let end = start.saturating_add(len);
    if end > cbor.len() {
        return Err(NozyError::InvalidOperation(
            "Truncated CBOR bytes payload".to_string(),
        ));
    }
    Ok(cbor[start..end].to_vec())
}

/// Encode PCZT bytes as BC-UR frames (`zcash-pczt`).
pub fn encode_pczt_ur_frames(pczt_bytes: &[u8], fragment_size: usize) -> NozyResult<Vec<String>> {
    let cbor = wrap_pczt_cbor(pczt_bytes);
    if fragment_size == 0 || cbor.len() <= fragment_size {
        return Ok(vec![ur::ur::encode(
            &cbor,
            &ur::ur::Type::Custom(UR_TYPE_ZCASH_PCZT),
        )]);
    }
    let mut encoder = ur::ur::Encoder::new(&cbor, fragment_size, UR_TYPE_ZCASH_PCZT)
        .map_err(|e| NozyError::InvalidOperation(format!("UR encoder: {e:?}")))?;
    let count = encoder.fragment_count();
    let mut parts = Vec::with_capacity(count.saturating_mul(2));
    for _ in 0..count.saturating_mul(2) {
        parts.push(
            encoder
                .next_part()
                .map_err(|e| NozyError::InvalidOperation(format!("UR part: {e:?}")))?,
        );
    }
    Ok(parts)
}

/// Decode BC-UR frames back into raw PCZT bytes.
pub fn decode_pczt_ur_frames(parts: &[String]) -> NozyResult<Vec<u8>> {
    if parts.is_empty() {
        return Err(NozyError::InvalidOperation(
            "No UR parts provided".to_string(),
        ));
    }
    let cbor = if parts.len() == 1 {
        ur::ur::decode(&parts[0])
            .map_err(|e| NozyError::InvalidOperation(format!("UR decode: {e:?}")))?
            .1
    } else {
        let mut decoder = ur::ur::Decoder::default();
        for part in parts {
            decoder
                .receive(part)
                .map_err(|e| NozyError::InvalidOperation(format!("UR decode: {e:?}")))?;
        }
        decoder
            .message()
            .map_err(|e| NozyError::InvalidOperation(format!("UR message incomplete: {e:?}")))?
            .ok_or_else(|| {
                NozyError::InvalidOperation("UR decoder returned no message".to_string())
            })?
    };
    unwrap_pczt_cbor(&cbor)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cbor_pczt_roundtrip() {
        let payload = b"pczt-test-bytes-12345";
        let cbor = wrap_pczt_cbor(payload);
        let decoded = unwrap_pczt_cbor(&cbor).unwrap();
        assert_eq!(decoded, payload);
    }

    #[test]
    fn ur_single_frame_roundtrip() {
        let pczt = b"sample-pczt";
        let frames = encode_pczt_ur_frames(pczt, 0).unwrap();
        assert_eq!(frames.len(), 1);
        let decoded = decode_pczt_ur_frames(&frames).unwrap();
        assert_eq!(decoded, pczt);
    }

    #[test]
    fn twelve_word_phrase_is_refused() {
        let phrase = "abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon about";
        let err = mainnet_signer_identity(phrase).unwrap_err();
        assert!(err.to_string().contains("24-word"));
    }

    #[test]
    fn business_viewing_key_differs_from_personal() {
        let wallet = HDWallet::from_mnemonic(
            "abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon about",
        )
        .expect("wallet");
        let personal = export_ufvk_for_account(&wallet, NetworkType::Main, 0).expect("account 0");
        let business = export_ufvk_for_account(&wallet, NetworkType::Main, 1).expect("account 1");
        assert_ne!(personal, business);
        assert!(business.starts_with("uview1"), "{business}");
    }
}
