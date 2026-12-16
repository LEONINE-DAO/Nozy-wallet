//! One external Bonsai receiver. Index 0 is the faucet receiver.

use crate::error::BonsaiError;
use crate::fork::ForkAt;
use secrecy::SecretVec;
use transparent::pq::{single_key, ParameterSet};
use zakura_pq_keys::{PqKeyIndex, PqKeyOrigin, PqKeyPolicy, PqSigner, SeedPqSigner};
use zcash_address::unified::{Container, PqScheme, Receiver};
use zcash_address::{TryFromAddress, ZcashAddress};
use zcash_keys::address::UnifiedAddress;
use zcash_protocol::consensus::{BlockHeight, NetworkType};
use zip32::AccountId;

pub(crate) struct Derived {
    pub(crate) origin: PqKeyOrigin,
    pub(crate) public_key: [u8; zakura_pq_keys::PQ_PUBLIC_KEY_BYTES],
    pub(crate) commitment: [u8; 32],
    pub(crate) address: String,
}

/// `tutest1` for this throwaway seed at the NU8 height the caller just learned.
pub fn receive_address(seed: &[u8], nu8_height: u32) -> Result<String, BonsaiError> {
    Ok(external_key(seed, nu8_height, 0)?.address)
}

/// The format-0 commitment inside that `tutest1`.
pub fn receive_commitment(seed: &[u8], nu8_height: u32) -> Result<[u8; 32], BonsaiError> {
    Ok(external_key(seed, nu8_height, 0)?.commitment)
}

/// The Bonsai commitment inside a testnet `tutest1` address.
///
/// Mainnet encoding stays out until that address format is published.
pub fn commitment_of_address(address: &str) -> Result<[u8; 32], BonsaiError> {
    let parsed = ZcashAddress::try_from_encoded(address.trim()).map_err(|_| {
        BonsaiError::Spend("Enter a testnet Bonsai address that starts with tutest1.".into())
    })?;
    let receiver = parsed
        .convert_if_network::<BonsaiCommitment>(NetworkType::Test)
        .map_err(|err| BonsaiError::Spend(err.to_string()))?;
    Ok(receiver.0)
}

struct BonsaiCommitment([u8; 32]);

impl TryFromAddress for BonsaiCommitment {
    type Error = &'static str;

    fn try_from_unified(
        _net: NetworkType,
        data: zcash_address::unified::Address,
    ) -> Result<Self, zcash_address::ConversionError<Self::Error>> {
        data.items()
            .into_iter()
            .find_map(|item| match item {
                Receiver::PqTransparent(receiver) if receiver.scheme() == PqScheme::Bonsai => {
                    Some(BonsaiCommitment(*receiver.commitment()))
                }
                _ => None,
            })
            .ok_or(zcash_address::ConversionError::User(
                "That address has no Bonsai receiver.",
            ))
    }
}

pub(crate) fn external_key(
    seed: &[u8],
    nu8_height: u32,
    index: u32,
) -> Result<Derived, BonsaiError> {
    if seed.len() != 32 {
        return Err(BonsaiError::SeedLength);
    }
    let secret = SecretVec::new(seed.to_vec());
    let params = ForkAt { nu8_height };
    let target = BlockHeight::from_u32(nu8_height);
    let mut signer = SeedPqSigner::new(&secret, &params, target)
        .map_err(|err| BonsaiError::Signer(err.to_string()))?;
    let start = PqKeyIndex::new(index).ok_or_else(|| BonsaiError::Signer("index".into()))?;
    let end = PqKeyIndex::new(index.saturating_add(1))
        .ok_or_else(|| BonsaiError::Signer("index".into()))?;
    if end == start {
        return Err(BonsaiError::Signer("index".into()));
    }
    let keys = signer
        .keygen_public(AccountId::ZERO, PqKeyPolicy::first_slice(), start..end)
        .map_err(|err| BonsaiError::Signer(err.to_string()))?;
    let record = keys
        .first()
        .ok_or_else(|| BonsaiError::Signer("no key".into()))?;
    let commitment = single_key::commitment(ParameterSet::Bonsai, &record.public_key)
        .map_err(|_| BonsaiError::Commitment)?;
    let unified =
        UnifiedAddress::from_pq_transparent_receiver(PqScheme::Bonsai, commitment, None, None);
    Ok(Derived {
        origin: record.origin,
        public_key: record.public_key,
        commitment,
        address: unified.to_zcash_address(NetworkType::Test).to_string(),
    })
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
