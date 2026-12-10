# NU8 still open

Checked off as the work lands. The 10 December 2026 desktop send of 0.01 ZEC at height 4,720,934 is already done and is not on this list.

- [x] **1. Remove the sync debug logs.** The investigation was still writing `fa1a28` logs from the desktop and the wallet. Those writes are gone. The faucet card, the shield button, and the reset-chain note drop are still only on this machine until they are committed.
- [x] **2. Refuse Sapling recipients on Send.** `zs1`, `ztestsapling`, and `zregtestsapling` are rejected on the desktop, extension, and mobile send forms, and on the CLI. The reason is that NU8 makes Sapling withdrawal-only. A unified address that still has an Orchard receiver can be paid on that receiver.
- [x] **3. Unified address revision 2.** New receive addresses are ZIP 316 revision 2: `zu` on mainnet and `zutest` on testnet, Orchard only. `zcash_address` 0.14.1 does the encoding. Existing `u1` and `utest1` addresses still send and receive. Viewing keys stay `uview` until that crate moves too.
- [ ] **4. Extension and mobile fork path.** Neither surface points at the NU8 fork yet. Send on those surfaces does refuse a Sapling recipient.
- [ ] **5. Local sync engine height.** The engine still does not report the NU8 height. A wallet that asks only that server will not learn the upgrade from it.
- [ ] **6. Post-quantum transparent coins (Bonsai generation 3).** The live fork is `Nu8PowTestnet3` (magic `6e500003`, NU8 at height 4,720,144 as of the 10 December 2026 reset). Nozy still receives a normal `tm` faucet coin, shields it, and spends Ironwood. Generation 3 address derivation starts in [`nozy-bonsai`](../../nozy-bonsai/README.md) on `test/bonsai-gen3`. That crate stays outside the Ironwood build and pins `wallet-libraries@fcfa779f` and `common@38ce6314`. Spending a ZIP 248 v7 output is not wired.
