# nozy-bonsai

Isolated generation-3 helper for the public Bonsai testnet. It is excluded from the root workspace so the Zakura pins cannot replace the Ironwood wallet.

Pins for the public testnet:

- `zakura-core/wallet-libraries@03ec5e85f21878f7fd43977be93e6fcf0972119c`
- `zakura-core/common@c5019da0691e9da47372cb8f94c1bde15d5b10f1`

Compact sync is `https://testnet.fastz.cash:443` (fallback `https://use.testnet.fastz.cash:443`). The faucet claim is `POST https://faucet.testnet.valargroup.dev/api/claim`. There is no public JSON-RPC. `NOZY_BONSAI_RPC` defaults to `http://127.0.0.1:18232`, a Zakura 1.9.3 node you run. The NU8 height is that node's `getblockchaininfo` activation height, or `NOZY_BONSAI_NU8_HEIGHT` when you already know it. It is not compiled in.

Operator images, not part of this crate: `ghcr.io/zcashlabs/ztreamer:0.4.3-nu8` and `ghcr.io/zcashlabs/lightwalletd:sha-8e77e25`. The lightwalletd image has not been confirmed on public testnet by the people who published these pins.

`zakura-pq-keys` still marks its derivation as provisional. Use a throwaway seed. Do not fund an address from this tool with a seed that holds real ZEC.

```bash
cargo run --manifest-path nozy-bonsai/Cargo.toml -- manifest
```

```bash
# 64 hex characters. The tool does not print them.
$env:NOZY_BONSAI_SEED_HEX = "<64 hex chars>"
cargo run --manifest-path nozy-bonsai/Cargo.toml -- address
cargo run --manifest-path nozy-bonsai/Cargo.toml -- faucet
cargo run --manifest-path nozy-bonsai/Cargo.toml -- spend <faucet-txid>
```

`faucet` asks the live faucet to pay index 0. `spend` waits until that coin has 6 confirmations, then pays index 1 of the same throwaway seed with a ZIP 248 v7 signature and broadcasts it.

What this crate does not do yet: shield a Bonsai coin into Ironwood, or put the address on the desktop, extension, or mobile.
