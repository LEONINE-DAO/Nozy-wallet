# NU8 testnet CLI check

Record of the first CLI pass against the public NU8 testnet fork on 8 December 2026. Coins on this chain have no value. This note has no seed and no wallet password.

What is still open is in [NU8_OPEN.md](NU8_OPEN.md).

## Network

Published manifest: `https://nu8.valargroup.dev/v1/network`

| Field | Value |
| --- | --- |
| Name | `Nu8PowTestnet1` |
| Chain name | `test` |
| Magic | `6e500001` |
| NU8 height | 4,714,777 |
| Branch id | `42e13092` |
| lightwalletd | `https://nu8.valargroup.dev:443` |
| Node RPC | `http://nu8.valargroup.dev:18232` |
| Reset | 2026-12-08 12:41 UTC |

`GetLightdInfo` on the lightwalletd answered in 166 ms: chain `test`, height 4,715,433, backend `/Zakura:1.9.0/`. The node reported NU8 as active, with `consensus.chaintip` and `consensus.nextblock` both `42e13092`.

## Wallet

CLI profile `NU8 Testnet` (`8ee883fc8a685d07`), network `testnet`, RPC `http://nu8.valargroup.dev:18232`. The receive address is a testnet unified address with Orchard and Sapling receivers only.

`nozy sync --to-tip --start-height 4715200` scanned blocks 4,715,200 through 4,715,494. A follow-up `--to-tip` reached chain tip 4,715,511. Shielded balance after both scans: **0**.

## What landed on the fork

User transactions in blocks 4,715,479 through 4,715,505 are version 7 (`versiongroupid` `8787a320`). They carry post-quantum transparent outputs (`pqvout`) and, in one case, Ironwood actions. Orchard and Sapling output counts on those transactions were 0. Amounts seen were faucet-sized (about 0.2 TAZ), not a 0.7 TAZ Orchard note to this wallet.

The CLI can stamp branch `42e13092` and submit through this RPC once an Orchard or Sapling note is in the wallet. A post-quantum transparent payment does not show up on this receive address, so it cannot be spent from this CLI yet.

## Transaction `2e3ba908…`

[testnet.zcashexplorer.app](https://testnet.zcashexplorer.app/transactions/2e3ba9083d26d9d1da83e0869a6a32ab36f34792b7f575703191a39e64e8dcb5) is the public testnet explorer. Zexplorer reports this tx mined there at height 4,715,796 (73 confirmations at tip 4,715,868), shielded-only, with 2 Ironwood actions and no Orchard, Sapling, or transparent outputs.

The NU8 fork RPC `http://nu8.valargroup.dev:18232` returns `Transaction not found in mempool or best chain`. The fork diverged at height 4,714,777, so this payment is not in the chain the CLI scanned.

## Transaction `717282fc…`

[testnet.zcashexplorer.app](https://testnet.zcashexplorer.app/transactions/717282fc31e2e46f5515af9d48ab7eb38bc03a87b35ba7e5106c7645048d6139) is the same public testnet explorer. Zexplorer reports this tx mined there at height 4,715,898 (7 confirmations at tip 4,715,904), shielded-only, size 9166 bytes, with 2 Ironwood actions and no Orchard, Sapling, or transparent outputs.

The NU8 fork does not contain it. At the time of the check the fork tip was 4,715,559 (`00296763bdfee2593409c96512192a29e0f1cb99430ac18fa69ded1d97cb8a1b`), so height 4,715,898 does not exist there, and `getrawtransaction` returns `Transaction not found in mempool or best chain`. Consensus on that tip is still `42e13092`. Zingo is paying the public testnet, not the NU8 fork.

## Faucet

The faucet at `https://nu8.valargroup.dev/v1/faucet` pays `tm…`, `t2…`, or `tutest1…` only. It does not pay the shielded `utest1` receive address.

For profile `NU8 Testnet` the testnet transparent address at `m/44'/1'/0'/0/0` is `tmHa7HhhD4JEKH5tRfYCqKWh2kyDnz1sXYA`. A faucet request returned txid `e9249dd97a13f404e10bf54cc81e6650b12e032e0bbdef1202e2da974471c7c1` and value `20000000` zatoshis (0.2 TAZ). The fork RPC shows that as a version 7 transaction (`versiongroupid` `8787a320`) mined at height 4,715,581, with a transparent P2PKH output of 0.2 TAZ to that address. It is not an Orchard or Sapling note, so the shielded balance stays 0 until it is shielded. `nozy sync` and `nozy status` also ask the node for this address with `getaddressbalance` and print that transparent balance separately. The faucet treats the coins as spendable after 6 confirmations.

`nozy shield-transparent` spent that coin into an Ironwood note on the wallet's own `utest1` receiver. The fork mined version 6 transaction `a2ff5529c13cc0ebd7d659c99b478bb78a7280daa58f8a4c0065d780d7311b32` at height 4,716,499, with 2 Ironwood actions. The fee was 12,000 zatoshis. A scan from 4,716,490 found 1 note and a shielded balance of 0.19988000 ZEC. The transparent balance is 0 after that spend.

`nozy send` of 0.01 ZEC back to that same `utest1`, memo `nu8 cli test`, is on the fork. The node returned version 6 transaction `05ef56aa1470cba7f06768f6b1b6ccc8c67a3d92403973e3b03a3acbdd16a6ed`, mined at height 4,716,601, with 2 Ironwood actions and no Orchard actions. The fee was 8,000 zatoshis. A scan from 4,716,590 found 2 new notes and a shielded balance of 0.19980000 ZEC. The first attempt of this send sat on `Processing...` inside the Nym smolmix helper and was stopped before the node saw it. This broadcast posted `sendrawtransaction` straight to `http://nu8.valargroup.dev:18232`. The CLI "Remaining" line printed 0 because `notes.json` is encrypted; the scan balance above is the one that counts.
