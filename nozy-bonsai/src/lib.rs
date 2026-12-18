//! Bonsai generation 3, kept out of the Ironwood wallet.
//!
//! The pins are the public testnet pins:
//! `zakura-core/wallet-libraries@03ec5e85` and `zakura-core/common@c5019da0`.
//! The NU8 height is an argument. This crate does not bake a fork height into
//! the consensus parameters.
//!
//! Mainnet Bonsai receive addresses are ZIP 316 revision 2 `tu` strings.
//! The seed is the wallet seed. Testnet faucet coins are not this path.

mod address;
#[cfg(not(target_arch = "wasm32"))]
mod c_api;
mod error;
#[cfg(not(target_arch = "wasm32"))]
mod faucet;
mod fork;
mod manifest;
#[cfg(not(target_arch = "wasm32"))]
mod rpc;
mod spend;
#[cfg(not(target_arch = "wasm32"))]
mod t1;
#[cfg(target_arch = "wasm32")]
mod wasm_api;

pub use address::{commitment_of_address, receive_address, receive_commitment};
pub use error::BonsaiError;
#[cfg(not(target_arch = "wasm32"))]
pub use faucet::{parse_grant, request_grant, FaucetGrant};
pub use manifest::{
    parse_manifest, public_mainnet, public_testnet, BonsaiNetwork, MAINNET_LWD, MANIFEST_URL,
    PUBLIC_TESTNET_FAUCET, PUBLIC_TESTNET_LWD, PUBLIC_TESTNET_RPC,
};
#[cfg(not(target_arch = "wasm32"))]
pub use rpc::{
    block_count, broadcast, nu8_activation_height, raw_transaction, ChainTx,
    SPENDABLE_CONFIRMATIONS,
};
pub use spend::{
    coin_paying, quote_payment, spend_coin, spend_payment, watch_transaction, BonsaiCoin,
    PaymentQuote, SignedSpend, WatchedTx,
};
#[cfg(not(target_arch = "wasm32"))]
pub use t1::{sweep_t1_to_bonsai, t1_receive_address, watch_t1_transaction};
