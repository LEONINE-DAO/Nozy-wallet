# nozy-bonsai

Isolated generation-3 helper for mainnet Bonsai. It is excluded from the root workspace so the Zakura pins cannot replace the Ironwood wallet.

Pins:

- `zakura-core/wallet-libraries@03ec5e85f21878f7fd43977be93e6fcf0972119c`
- `zakura-core/common@c5019da0691e9da47372cb8f94c1bde15d5b10f1`

Mainnet compact sync is `https://rpc.fastz.cash:443`. There is no public JSON-RPC and no mainnet faucet. Set `NOZY_BONSAI_NU8_HEIGHT` to the activation height lightwalletd reported. The height is not compiled in.

The seed is the wallet seed, hex encoded in `NOZY_BONSAI_SEED_HEX` (64 bytes from the recovery phrase, 128 hex characters). The tool does not print it. `pay` signs a payment to a `tu` address and does not broadcast.

```bash
$env:NOZY_BONSAI_SEED_HEX = "<128 hex chars>"
$env:NOZY_BONSAI_NU8_HEIGHT = "<height from lightwalletd>"
cargo run --manifest-path nozy-bonsai/Cargo.toml -- address
```

Mainnet `tu` addresses from the wallet seed are the product path. Desktop calls this binary as a sidecar. The phone calls the static library. The extension loads a second WASM built from this crate (`wasm-pack build --target web --out-dir ../browser-extension/wasm-bonsai/pkg --release`). It must not be linked into the Ironwood WASM. Notes: [docs/reference/NU8_BONSAI_EXTENSION.md](../docs/reference/NU8_BONSAI_EXTENSION.md). This crate does not shield a Bonsai coin into Orchard.
