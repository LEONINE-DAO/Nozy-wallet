//! Bonsai generation 3, kept out of the Ironwood wallet.
//!
//! The pins are the ones named for the 10 December 2026 reset:
//! `zakura-core/wallet-libraries@fcfa779f` and `zakura-core/common@38ce6314`.
//! The NU8 height is an argument. This crate does not bake a fork height into
//! the consensus parameters.
//!
//! `zakura-pq-keys` still calls its derivation provisional. A `tutest1` from
//! this crate is for a throwaway seed on the Bonsai testnet, not for a wallet
//! that holds real funds.

mod address;
mod manifest;

pub use address::{receive_address, BonsaiError};
pub use manifest::{parse_manifest, BonsaiNetwork, MANIFEST_URL};
