# Browser extension releases (Chrome & Edge)

## 2.0.5 — 2026-12-16 — Sweet Chili

New receive addresses are revision 2. Sapling recipients are refused. Shielded spends follow the NU8 height reported by the connected node and do not pin one. Connect can reach `rpc.fastz.cash:443` for mainnet compact sync and `testnet.fastz.cash:443` for the public testnet. Same food name as 2.0.0.

## 2.0.4 — 2026-11-12 — Sweet Chili

Shielded send uses Zebrad for the chain tip and rebuilds a missing Orchard witness from the note's block. Same food name as 2.0.0.

## 2.0.3 — 2026-10-18 — Sweet Chili

Send shows Valid address / Valid ZNS / Invalid for recipients. ZNS resolve falls back to the public indexer if the companion is down. Pre-NU7 10× faster-inclusion UI removed; standard fee only. Same food name as 2.0.0.

## 2.0.2 — 2026-10-16 — Sweet Chili

Deposits show in Activity, a blank restore scans existing shielded history, the recovery-phrase quiz is required before send, and auto-lock is no longer reset by background polls. One seed can hold up to 21 accounts. Same food name as 2.0.0.

## 2.0.0 — 2026-09-30

Service worker starts again (static WASM import). Popup shows NozyWallet versus a local node. Crosslink is coming soon on testnet.

## 0.1.26 — 2026-09-29 — Sweet Chili

Full-wallet popup, public compact sync (`lwd.nozywallet.org`) when no local node is found, Orchard scan resume after a service-worker restart, and recovery-phrase backup with a word check. Keys stay in the extension. Same food name as 0.1.10.

## 0.1.10 — 2026-08-03 — Sweet Chili

Mandatory ZIP-317 ×4 on extension WASM/prove path (closes legacy 10k default). Rebuild WASM required.

## 0.1.9 — 2026-08-02 — Sweet Chili

ZNS resolve on Send; tagged with CLI v2.4.4 / Desktop beta.5. Extension WASM was out of the Aug 2026 AI-assisted self-review scope (`docs/reference/security-audit/`).

## 0.1.8 — 2026-07-31

Quiet Sapling legacy via companion API (companionSaplingStatus / Scan / Shield, Companion popup UX). Refs #200 / #207.

## For maintainers — publish a GitHub Release

1. **Version** — Set `version` in `manifest.json` and add a section to `CHANGELOG.md` for this release.
2. **Automatic attach** — When you **publish any GitHub Release** on this repo, workflow **`extension-release-bundles`** builds WASM + popup and **attaches**:
   - `nozy-extension-chromium-<manifestVersion>.zip`
   - `nozy-extension-firefox-<manifestVersion>.zip` (copy of Chromium zip; validate in Firefox before AMO).
   - **`nozy-extension-chromium.zip`** and **`nozy-extension-firefox.zip`** — stable names under **Assets** on the main versioned release once the workflow succeeds. Do **not** assume `https://github.com/LEONINE-DAO/Nozy-wallet/releases/latest/download/nozy-extension-chromium.zip` works: it **404s** if that asset is missing from the current “latest” release (e.g. workflow failed or has not finished). Point users to the **[latest release page](https://github.com/LEONINE-DAO/Nozy-wallet/releases/latest)** to pick the zip from **Assets**.
3. **Manual extension-only release** — **Actions** → **extension-release-bundles** → **Run workflow** with input matching `manifest.json` (e.g. `0.1.4`). Creates/updates tag **`extension-v0.1.4`** and a dedicated release.
4. **CRX** — CI ships **zip** only. Signed **`.crx`** / store uploads use Chrome Web Store or Edge Add-ons (see **`STORE_SUBMISSION_CHECKLIST.md`**).
5. **Share** — Point users to **`browser-extension/README.md`** and **`COMPANION.md`**.

## For users — install from a release zip

- **Latest Chromium zip:** open **[Releases — latest](https://github.com/LEONINE-DAO/Nozy-wallet/releases/latest)** and download `nozy-extension-chromium.zip` from **Assets** (avoid bookmarking `/latest/download/…` unless you have confirmed that file exists for the current release).
- **Chrome**: `chrome://extensions` → enable **Developer mode** → **Load unpacked** (folder extracted from the chromium zip).
- **Edge**: `edge://extensions` → **Developer mode** → **Load unpacked**.

Shielded sync with Zebrad/lightwalletd still needs the **desktop companion** (`nozywallet-api`); see **`COMPANION.md`**.

## Store listings (optional)

When ready for Chrome Web Store / Edge Add-ons, follow **`STORE_SUBMISSION_CHECKLIST.md`**.
