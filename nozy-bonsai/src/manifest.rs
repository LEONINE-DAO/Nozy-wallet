//! Live fork description. The height in a saved manifest is a record of one
//! reset, not a height the wallet should pin.

use serde::Deserialize;

/// `GET` this. A later reset replaces the body.
pub const MANIFEST_URL: &str = "https://nu8.valargroup.dev/v1/network";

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
