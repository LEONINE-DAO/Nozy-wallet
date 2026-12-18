//! Failures of the throwaway Bonsai helper.

use thiserror::Error;

#[derive(Debug, Error)]
pub enum BonsaiError {
    #[error("a Bonsai seed is 32 to 252 bytes")]
    SeedLength,
    #[error("Bonsai key derivation failed: {0}")]
    Signer(String),
    #[error("Bonsai commitment failed")]
    Commitment,
    #[error("{0}")]
    Faucet(String),
    #[error("{0}")]
    Spend(String),
    #[error("that transaction has no Bonsai output for this seed")]
    Coin,
    #[error("the coin does not cover the ZIP 317 fee")]
    Fee,
    #[error("{0}")]
    Rpc(String),
}
