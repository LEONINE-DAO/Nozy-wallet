//! Air-gapped mainnet Orchard signer (issue #372).
//!
//! Import a 24-word phrase, show the `u1` address and `uview1` viewing key, review one
//! shielded send from the PCZT bytes, and sign it. This crate does not link compact
//! sync, lightwalletd, or the companion API.
//!
//! The phone build that removes the network permission calls this library. It is not
//! in this crate yet.

pub use nozy::pczt_airgap::{
    decode_pczt_ur_frames, encode_pczt_ur_frames, mainnet_signer_identity,
    review_mainnet_orchard_pczt, sign_mainnet_orchard_pczt, MainnetSignerIdentity,
    OrchardSendReview, DEFAULT_UR_FRAGMENT_SIZE, UR_TYPE_ZCASH_PCZT,
};

#[cfg(test)]
mod tests {
    use super::*;
    use zcash_address::unified::{Container, Encoding, Receiver};

    /// BIP-39 24-word test vector. Not a funded wallet.
    const PHRASE_24: &str = "abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon art";
    const PHRASE_12: &str = "abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon about";

    #[test]
    fn mainnet_identity_is_u1_and_uview_with_both_receivers() {
        let id = mainnet_signer_identity(PHRASE_24).unwrap();
        assert!(
            id.receive_address.starts_with("u1"),
            "{}",
            id.receive_address
        );
        assert!(id.ufvk.starts_with("uview1"), "{}", id.ufvk);
        let (_, ua) = zcash_address::unified::Address::decode(&id.receive_address).unwrap();
        assert!(ua.items().iter().any(|i| matches!(i, Receiver::Orchard(_))));
        assert!(ua.items().iter().any(|i| matches!(i, Receiver::Sapling(_))));
    }

    #[test]
    fn twelve_words_and_garbage_pczt_are_refused() {
        assert!(mainnet_signer_identity(PHRASE_12).is_err());
        assert!(review_mainnet_orchard_pczt(PHRASE_24, b"not-a-pczt").is_err());
        assert!(sign_mainnet_orchard_pczt(PHRASE_24, b"not-a-pczt").is_err());
    }

    #[test]
    fn manifest_does_not_name_sync_stacks() {
        let manifest = include_str!("../Cargo.toml");
        for banned in ["zeaking", "lightwalletd", "tonic", "reqwest"] {
            assert!(
                !manifest.contains(banned),
                "{banned} must not appear in the signer manifest"
            );
        }
    }
}
