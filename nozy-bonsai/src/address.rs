//! One external Bonsai receiver at account 0, index 0.

use secrecy::SecretVec;
use thiserror::Error;
use transparent::pq::{single_key, ParameterSet};
use zakura_pq_keys::{PqKeyIndex, PqKeyPolicy, PqSigner, SeedPqSigner};
use zcash_address::unified::PqScheme;
use zcash_keys::address::UnifiedAddress;
use zcash_protocol::consensus::{BlockHeight, NetworkType, NetworkUpgrade, Parameters};
use zip32::AccountId;

#[derive(Debug, Error)]
pub enum BonsaiError {
    #[error("a Bonsai seed is 32 bytes")]
    SeedLength,
    #[error("Bonsai key derivation failed: {0}")]
    Signer(String),
    #[error("Bonsai commitment failed")]
    Commitment,
}

#[derive(Clone)]
struct ForkAt {
    nu8_height: u32,
}

impl Parameters for ForkAt {
    fn network_type(&self) -> NetworkType {
        NetworkType::Test
    }

    fn activation_height(&self, upgrade: NetworkUpgrade) -> Option<BlockHeight> {
        match upgrade {
            NetworkUpgrade::Nu8 => Some(BlockHeight::from_u32(self.nu8_height)),
            _ => Some(BlockHeight::from_u32(1)),
        }
    }
}

/// `tutest1` for this throwaway seed at the NU8 height the caller just learned.
pub fn receive_address(seed: &[u8], nu8_height: u32) -> Result<String, BonsaiError> {
    if seed.len() != 32 {
        return Err(BonsaiError::SeedLength);
    }
    let secret = SecretVec::new(seed.to_vec());
    let params = ForkAt { nu8_height };
    let target = BlockHeight::from_u32(nu8_height);
    let mut signer = SeedPqSigner::new(&secret, &params, target)
        .map_err(|err| BonsaiError::Signer(err.to_string()))?;
    let end = PqKeyIndex::new(1).ok_or_else(|| BonsaiError::Signer("index 1".into()))?;
    let keys = signer
        .keygen_public(
            AccountId::ZERO,
            PqKeyPolicy::first_slice(),
            PqKeyIndex::ZERO..end,
        )
        .map_err(|err| BonsaiError::Signer(err.to_string()))?;
    let public_key = &keys
        .first()
        .ok_or_else(|| BonsaiError::Signer("no key".into()))?
        .public_key;
    let commitment = single_key::commitment(ParameterSet::Bonsai, public_key)
        .map_err(|_| BonsaiError::Commitment)?;
    let unified =
        UnifiedAddress::from_pq_transparent_receiver(PqScheme::Bonsai, commitment, None, None);
    Ok(unified.to_zcash_address(NetworkType::Test).to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn throwaway_seed_encodes_a_testnet_bonsai_address() {
        let address = receive_address(&[7u8; 32], 4_720_144).unwrap();
        assert!(
            address.starts_with("tutest1"),
            "generation 3 testnet receiver, got {address}"
        );
    }

    #[test]
    fn rejects_a_short_seed() {
        assert!(receive_address(&[1, 2, 3], 4_720_144).is_err());
    }
}
