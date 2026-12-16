//! Bonsai generation 3, kept out of the Ironwood wallet.
//!
//! The pins are the public testnet pins:
//! `zakura-core/wallet-libraries@03ec5e85` and `zakura-core/common@c5019da0`.
//! The NU8 height is an argument. This crate does not bake a fork height into
//! the consensus parameters.
//!
//! `zakura-pq-keys` still calls its derivation provisional. A `tutest1` from
//! this crate is for a throwaway seed on the Bonsai testnet, not for a wallet
//! that holds real funds.

mod address;
mod c_api;
mod error;
mod faucet;
mod fork;
mod manifest;
mod rpc;
mod spend;

pub use address::{commitment_of_address, receive_address, receive_commitment};
pub use error::BonsaiError;
pub use faucet::{parse_grant, request_grant, FaucetGrant};
pub use manifest::{
    parse_manifest, public_testnet, BonsaiNetwork, MANIFEST_URL, PUBLIC_TESTNET_FAUCET,
    PUBLIC_TESTNET_LWD, PUBLIC_TESTNET_RPC,
};
pub use rpc::{
    block_count, broadcast, nu8_activation_height, raw_transaction, ChainTx,
    SPENDABLE_CONFIRMATIONS,
};
pub use spend::{
    coin_paying, quote_payment, spend_coin, spend_payment, watch_transaction, BonsaiCoin,
    PaymentQuote, SignedSpend, WatchedTx,
};
