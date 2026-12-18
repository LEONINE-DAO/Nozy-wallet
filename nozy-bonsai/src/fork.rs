//! Consensus parameters for one learned NU8 height.
//!
//! Every upgrade before NU8 is treated as already active. The only height that
//! matters here is the one the live manifest reported.

use zcash_protocol::consensus::{BlockHeight, NetworkType, NetworkUpgrade, Parameters};

#[derive(Clone)]
pub(crate) struct ForkAt {
    network: NetworkType,
    pub(crate) nu8_height: u32,
}

impl ForkAt {
    /// Mainnet. NU8 is live, and this helper derives mainnet Bonsai keys.
    pub(crate) fn main(nu8_height: u32) -> Self {
        Self {
            network: NetworkType::Main,
            nu8_height,
        }
    }
}

impl Parameters for ForkAt {
    fn network_type(&self) -> NetworkType {
        self.network
    }

    fn activation_height(&self, upgrade: NetworkUpgrade) -> Option<BlockHeight> {
        match upgrade {
            NetworkUpgrade::Nu8 => Some(BlockHeight::from_u32(self.nu8_height)),
            _ => Some(BlockHeight::from_u32(1)),
        }
    }
}
