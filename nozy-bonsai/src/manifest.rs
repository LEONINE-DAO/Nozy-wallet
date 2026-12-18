//! Public testnet endpoints, plus the parser for the retired pow-fork manifest.
//! The height in a saved manifest is a record of one reset, not a height this
//! tool should pin.

use serde::Deserialize;

/// Retired pow-fork manifest. Public testnet does not publish this document.
pub const MANIFEST_URL: &str = "https://nu8.valargroup.dev/v1/network";

pub const PUBLIC_TESTNET_LWD: &str = "https://testnet.fastz.cash:443";
pub const PUBLIC_TESTNET_FAUCET: &str = "https://faucet.testnet.valargroup.dev/api/claim";
pub const PUBLIC_TESTNET_RPC: &str = "http://127.0.0.1:18232";

/// Mainnet compact sync. There is no public mainnet JSON-RPC.
pub const MAINNET_LWD: &str = "https://rpc.fastz.cash:443";

/// Mainnet. `nu8_height` is the activation height lightwalletd just reported.
pub fn public_mainnet(nu8_height: u32) -> BonsaiNetwork {
    BonsaiNetwork {
        name: "mainnet".to_string(),
        generation: 3,
        magic: String::new(),
        nu8_height,
        grpc: MAINNET_LWD.to_string(),
        rpc: String::new(),
        faucet: String::new(),
    }
}

/// Public testnet. `nu8_height` is whatever the operator's node just reported.
pub fn public_testnet(rpc: String, nu8_height: u32) -> BonsaiNetwork {
    BonsaiNetwork {
        name: "public testnet".to_string(),
        generation: 3,
        magic: String::new(),
        nu8_height,
        grpc: PUBLIC_TESTNET_LWD.to_string(),
        rpc,
        faucet: PUBLIC_TESTNET_FAUCET.to_string(),
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BonsaiNetwork {
    pub name: String,
    pub generation: u32,
    pub magic: String,
    pub nu8_height: u32,
    pub grpc: String,
    pub rpc: String,
    pub faucet: String,
}

#[derive(Debug, Deserialize)]
struct ManifestFile {
    network: NetworkBody,
    endpoints: Endpoints,
}

#[derive(Debug, Deserialize)]
struct NetworkBody {
    name: String,
    generation: u32,
    magic: String,
    #[serde(rename = "nu8Height")]
    nu8_height: u32,
}

#[derive(Debug, Deserialize)]
struct Endpoints {
    grpc: String,
    rpc: String,
    faucet: String,
}

pub fn parse_manifest(body: &str) -> Result<BonsaiNetwork, serde_json::Error> {
    let file: ManifestFile = serde_json::from_str(body)?;
    Ok(BonsaiNetwork {
        name: file.network.name,
        generation: file.network.generation,
        magic: file.network.magic,
        nu8_height: file.network.nu8_height,
        grpc: file.endpoints.grpc,
        rpc: file.endpoints.rpc,
        faucet: file.endpoints.faucet,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_generation_3_manifest_shape() {
        let network = parse_manifest(include_str!("../fixtures/network-gen3.json")).unwrap();
        assert_eq!(network.name, "Nu8PowTestnet3");
        assert_eq!(network.generation, 3);
        assert_eq!(network.magic, "6e500003");
        assert_eq!(network.nu8_height, 4_720_144);
        assert_eq!(network.grpc, "https://nu8.valargroup.dev:443");
    }
}
