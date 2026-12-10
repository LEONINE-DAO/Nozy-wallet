//! `zcash_address` 0.14 uses `zcash_protocol` 0.11 for network tags.
//! The wallet keeps the vendored Ironwood protocol. These two enums match
//! variant for variant; this module is the only place they meet.

use zcash_protocol::consensus::NetworkType;
use zcash_protocol11::consensus::NetworkType as AddressNetwork;

pub fn to_address_network(network: NetworkType) -> AddressNetwork {
    match network {
        NetworkType::Main => AddressNetwork::Main,
        NetworkType::Test => AddressNetwork::Test,
        NetworkType::Regtest => AddressNetwork::Regtest,
    }
}

pub fn from_address_network(network: AddressNetwork) -> NetworkType {
    match network {
        AddressNetwork::Main => NetworkType::Main,
        AddressNetwork::Test => NetworkType::Test,
        AddressNetwork::Regtest => NetworkType::Regtest,
    }
}
