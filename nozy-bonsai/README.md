# nozy-bonsai

Isolated generation-3 helper for the public Bonsai testnet. It is excluded from the root workspace so the Zakura pins cannot replace the Ironwood wallet.

Pins, from the 10 December 2026 reset:

- `zakura-core/wallet-libraries@fcfa779fc76788932586cfc5e6d4b44ba12c0760`
- `zakura-core/common@38ce631413d609bbd5878c7c848d622db301ddf2`

The NU8 height comes from <https://nu8.valargroup.dev/v1/network> at the moment you run the tool. It is not compiled in as the activation height.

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
