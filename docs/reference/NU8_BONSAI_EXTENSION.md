# NU8 Bonsai, and the extension signer

Notes from 17 December 2026. Mainnet NU8 is live. The desktop Agent desk and the `nozy-bonsai` helper derive a mainnet `tu` address. The browser extension still cannot sign one. This file is the follow-up so that gap gets closed without merging the Zakura crates into the Ironwood wallet.

Open checklist: [NU8_OPEN.md](NU8_OPEN.md) item 6.

## What already works

`nozy-bonsai` stays out of the root workspace (`Cargo.toml` `exclude`). It pins:

- `zakura-core/wallet-libraries@03ec5e85f21878f7fd43977be93e6fcf0972119c`
- `zakura-core/common@c5019da0691e9da47372cb8f94c1bde15d5b10f1`

Those crates are `7.0.0-alpha.8`. The product wallet stays on librustzcash `4d9a68dc80508e7644aa99e1b4add7c831057bba`. Do not bump the Ironwood pin to make Bonsai fit.

Mainnet receive addresses are ZIP 316 revision 2 `tu` strings. Check `tutest` and `tureg` before `tu`, because `starts_with("tu")` also matches the testnet prefix. A seed is 32 to 252 bytes. This wallet's recovery phrase becomes a 64-byte seed through `mnemonic.to_seed("")`. A random 32-byte file is a second key and does not restore from the phrase.

The NU8 height comes from lightwalletd `GetLightdInfo`. Mainnet compact sync is `https://rpc.fastz.cash:443`. The height has to be above the previous mainnet upgrade, 3,543,405. Do not compile 3,685,000 into the signer. Shielded spends use branch id `0x42E13092` once the tip reaches the height the server reports, and stay on NU7 `0x77190AD9` until then.

There is no public mainnet JSON-RPC and no mainnet Bonsai faucet. Scan with `GetTaddressTxids`. The helper signs. Lightwalletd `SendTransaction` broadcasts. A Bonsai coin is public. It is not a move of shielded ZEC into a post-quantum pool. Orchard stays classical.

Surfaces that already call this helper:

| Surface | How it signs | Still open |
| --- | --- | --- |
| CLI `nozy bonsai` | Unlocked wallet seed, shells to `nozy-bonsai` beside the binary (or `NOZY_BONSAI_BIN`). `status` / `address` / `pay`. | Ship `nozy-bonsai-*` on the CLI release next to `nozy`. |
| Companion API | `POST /api/bonsai/status` and `POST /api/bonsai/pay` with the wallet password. Same helper. | Same sidecar next to `nozywallet-api`. |
| CLI `nozy-bonsai` | Low-level `address`, `watch`, `pay`. Seed in `NOZY_BONSAI_SEED_HEX`. | Used by the product CLI and API as a sidecar. |
| Desktop Agent desk | Unlocked session seed, then the `nozy-bonsai` sidecar. | Needs a desktop tag after this mainnet code. `desktop-v1.0.0-beta.14` was the testnet desk and was deleted. |
| Phone | `bonsai_seed_hex_from_phrase` in `nozy-ffi`, then the C API in `nozy-bonsai`. Mainnet lightwalletd. | iOS and Android need a rebuilt `libnozy_ffi`. Android still throws until that library exists. |

`cargo test --manifest-path nozy-bonsai/Cargo.toml` passed on 17 December 2026, including a 64-byte seed encoding a `tu1` address. The desktop crate typechecked the same day. None of that is tagged.

## Why the extension cannot sign

The extension is one WASM module, `browser-extension/wasm-core` (`nozy-wasm`). It links the Ironwood wallet: librustzcash `4d9a68dc` and `zcash_address` 0.14.1. That address crate has no post-quantum receiver, so it cannot build or parse a `tu` address, and it has no ZIP 248 v7 signer.

The signer is `zakura-pq-keys` plus the Zakura copies of `orchard`, `zcash_address`, `zcash_primitives`, and `transparent`. Those package names are `zakura-*`, but the Rust crate names inside them are still `zcash_address`, `orchard`, and the rest. One crate that depends on both the Ironwood copy and the Zakura copy fails to compile. That is why `nozy-bonsai` is excluded from the workspace, why the desktop launches a second executable, and why the phone calls a separate static library through C.

The extension has no second process and no native library. Adding `nozy-bonsai` to `nozy-wasm` or to the root `nozy` package is the wrong fix.

## Extension path

The extension now has that second WASM. `wasm-pack build` in `nozy-bonsai` writes `browser-extension/wasm-bonsai/pkg`. The service worker loads it beside the Ironwood module. `bonsai_address`, `bonsai_watch`, and `bonsai_pay` accept a recovery phrase and do not return the seed. `reqwest` stays out of the wasm32 build. `getrandom` 0.2 uses the `js` feature and `getrandom` 0.4 uses `wasm_js`.

In the popup, the extension provides a **separate** mainnet Bonsai wallet with its own recovery phrase (create, restore, reveal, and remove), encrypted in `chrome.storage.local` under `nozy_bonsai_mnemonic_enc_v1` using the unlocked main wallet's recovery phrase. It is reachable from the Home screen Bonsai button, the Receive screen (`Bonsai (tu1)` toggle), the More sheet, and the full-page sidebar. Creating or removing it does not touch the main shielded wallet.

Scanning and broadcast are gRPC to `https://rpc.fastz.cash:443`: `GetLightdInfo`, `GetTaddressTxids`, and `SendTransaction`. The live server reports branch `42e13092` at the tip and does not repeat the activation height, so the scan starts at the previous mainnet upgrade (3,543,405) and the signer uses a height where that branch is active. It pays a `tu1` address and does not move shielded ZEC. The `t1 -> tu1` sweep remains native-only (`nozy-bonsai/src/t1.rs` is excluded from `wasm32`).

Do not add `nozy-bonsai` as a dependency of `browser-extension/wasm-core` or the root `nozy` package. Rebuild the signer WASM when the Zakura pins move: `wasm-pack build --target web --out-dir ../browser-extension/wasm-bonsai/pkg --release` from `nozy-bonsai`.
