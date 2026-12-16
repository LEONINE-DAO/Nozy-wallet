# IEEE Nym paper — manuscript working notes

**Status:** lab notebook. Not a submission, not an abstract, not a claim of peer review.  
**Draft:** [`docs/ieee-submission/_body.md`](../ieee-submission/_body.md).  
**Scoreboard:** [`NYM_IP_PRIVACY_CASE_BREAKDOWN.md`](NYM_IP_PRIVACY_CASE_BREAKDOWN.md).  
**Rule for this file:** write what was checked, why it matters to the paper, and what evidence exists. Do not fill gaps with expected results. Add a dated entry when a slice lands.

The draft already names the two subprocess helpers (`tools/nym-smolmix-broadcast-spike`, `tools/nym-dvpn-lwd-spike`) under Dependency isolation. These notes record the supply-chain state of those helpers. They are not a new measurement campaign.

---

## Where a later draft can use this

Candidate limitation, not yet copied into the submission:

The mixnet and dVPN helpers are separate processes so the wallet does not link the Nym crate graph. That split does not by itself put those lockfiles on a patched `rsa`. As of 2026-12-15 both helper lockfiles still resolve `rsa` 0.9.10, and the public Nym `develop` lock does too.

Do not write that current `develop` clears the Marvin advisory. The Nym call site we read signs and verifies upgrade-mode JWTs with Ed25519. RSA-OAEP decrypt in `jwt-simple` is behind the `jwe` feature, and this pin turns that feature off. `superboring` 0.1.17 still contains `private_decrypt` because its default `enabled` feature links `rsa` with `hazmat`. We did not prove the spike calls that function.

---

## Log

### 2026-12-15 — Dependabot on the helper lockfiles

GitHub Dependabot on `LEONINE-DAO/Nozy-wallet` still has two open alerts, both [GHSA-c38w-74pg-36hr](https://github.com/advisories/GHSA-c38w-74pg-36hr) (Marvin Attack: potential key recovery through timing side channels). The patched crate release is `rsa` 0.10.0. There is no 0.9 backport. Nozy wallet code does not call `rsa`. The crate appears only because the Nym helpers pull it in.

| Helper | Lockfile parents | Resolved `rsa` |
|--------|------------------|----------------|
| `tools/nym-smolmix-broadcast-spike` | `sqlx-mysql` 0.8.6 (`rsa ^0.9`); `superboring` 0.1.17 (`rsa ^0.9.10`, features include `hazmat`) | 0.9.10 |
| `tools/nym-dvpn-lwd-spike` | `sqlx-mysql` 0.8.6 (`rsa ^0.9`); `superboring` 0.1.12 (`rsa ^0.9.10`, features include `hazmat`) | 0.9.10 |

Pins already written in those `Cargo.toml` files:

- Smolmix crates are `=1.21.6`. A caret also selects 1.22, and that mix does not compile. The compiler error is not copied in the manifest.
- The dVPN spike follows Nym `develop` and is locked at `78281fb8d361c66b45b0a27d8c5b2f0ed58851d9`. Local patches on that snapshot: rustls 0.23 swaps for `tungstenite`, `tokio-tungstenite`, and `tendermint-rpc`; vendored `libcrux-psq` and `nym-kkt`.

`cargo update -p rsa --precise 0.10.0` cannot land. The parent requirements do not allow 0.10.

Public check the same night, `nymtech/nym` branch `develop`, file `Cargo.lock` (16680 lines):

| Crate | Version in that lock |
|-------|----------------------|
| `rsa` | 0.9.10 and 0.10.0-rc.18 |
| `sqlx` | 0.9.0 |
| `sqlx-mysql` | 0.9.0 |
| `superboring` | 0.1.11 |

`develop`'s `Cargo.toml` says `sqlx = "0.9.0"`. Moving the dVPN spike onto that lock would still contain `rsa` 0.9.10.

Published crates that ask for `rsa` 0.10, read from crates.io the same night, and not what Nym `develop` has locked:

- `sqlx-mysql` 0.9.1 depends on `rsa ^0.10.0-rc.18` (optional).
- `superboring` 0.1.19 depends on `rsa ^0.10.0`.

`rsa` 0.10.0-rc.18 is still below the patched 0.10.0 release named in the advisory.

### Same week — other Dependabot work (not a result of this paper)

Recorded so the supply-chain pass is not confused with the Nym measurement study.

- [PR 421](https://github.com/LEONINE-DAO/Nozy-wallet/pull/421), merged 2026-12-16: the Dependabot bumps whose own checks were already green, landed in one lockfile pass. Babel's nested `semver` pinned to 6.3.2 because GHSA-rfgr-cjwv-66j6 was already on master.
- Closed without merging: desktop `@solar-icons/react` 2.8.0 (icon names the desktop imports are gone), desktop `@vitejs/plugin-react` 6 (major, npm audit failed), `pasta_curves` 0.6.4, `zcash_note_encryption` 0.5.0, and `bech32` 0.11.1. The last three failed CI. They are not drop-in upgrades for the NU8 address and curve code.
- [PR 422](https://github.com/LEONINE-DAO/Nozy-wallet/pull/422), merged 2026-12-16: mobile Expo lockfile overrides. `semver` 5.7.3 / 6.3.2 / 7.8.6, `cross-spawn` 6.0.10 and 7.1.2, `ws` 8.23.2, `glob` 14.0.6. Glob 14 still provides `sync` and `hasMagic`, which React Native codegen and rimraf call. A local `glob.sync` of `nozy-mobile/src/**/*.tsx` returned 52 files.
- NU8 receive addresses (ZIP 316 revision 2), Sapling send refusal, and the sync-engine activation height are already on master. Generation-3 transparent coins stay in `nozy-bonsai`, outside the Ironwood wallet. Checklist: [`NU8_OPEN.md`](NU8_OPEN.md).

---

### 2026-12-15 — traced the two edges, stopped at the Nym pin

No spike `.rs` file calls `rsa`, `sqlx`, or `superboring`. The lockfile parents are:

```text
nym-upgrade-mode-check 1.21.6
  jwt-simple ^0.12.12, default-features = false, features = ["pure-rust"]
    superboring ^0.1.12, default features on
      rsa ^0.9.10 (features include hazmat)     → 0.9.10

nym-credential-storage, nym-client-core-*-storage,
nym-bandwidth-fetcher, nym-sqlx-pool-guard
  sqlx ^0.8.6, features sqlite / runtime-tokio-rustls
    sqlx-mysql =0.8.6 (optional; not in those feature lists)
      rsa ^0.9                                         → 0.9.10
```

`nym-crypto` 1.21.6 also depends on `jwt-simple` with `pure-rust`, optional. `nym-upgrade-mode-check` depends on it unconditionally, and the smolmix manifest lists `nym-upgrade-mode-check` as a direct dependency. The dVPN lock has the same shape at Nym `1.21.5-rc.1`.

Public sources read the same night:

- `superboring` 0.1.17 `Cargo.toml`: default feature `enabled` includes `rrsa`, which is crate `rsa` 0.9.10 with `hazmat`. `src/implementation.rs` has `private_decrypt` calling `decrypt_blinded` (`Pkcs1v15Encrypt` and OAEP), and also RSA sign and verify.
- `jwt-simple` 0.12.17: `pure-rust` enables `superboring`. Module `src/algorithms/rsa.rs` is always compiled and, under `pure-rust`, uses `superboring` for signatures. `src/algorithms/jwe/` (RSA-OAEP decrypt) is `#[cfg(feature = "jwe")]`. Nym sets `default-features = false`, so `jwe` is off. `optimal` (BoringSSL) is also off.
- Nym `develop` `common/upgrade-mode-check/src/jwt.rs`: `generate_jwt_for_upgrade_mode_attestation` and `validate_upgrade_mode_jwt` use `ed25519` via `jwt-simple`. No RSA call in that file.
- `sqlx` 0.8.6 default features are `any`, `macros`, `migrate`, `json`. `mysql` is a separate feature and is what pulls `sqlx-mysql`. The Nym storage crates we read request `sqlite`, not `mysql`. Cargo still records `sqlx-mysql` 0.8.6 and its `rsa` dependency in the lock, which is what Dependabot alerts on.

`superboring` 0.1.19 allows `rsa ^0.10.0`. `sqlx-mysql` 0.9.0 allows `rsa ^0.10.0-rc.18`, which can resolve to final 0.10.0. Those two parents can share `rsa` 0.10.0. Nym 1.21.6 cannot: its storage crates require `sqlx ^0.8.6`, and 0.8.6's `sqlx-mysql` requires `rsa ^0.9`. Current public `develop` is not that pair either. Its lock has `superboring` 0.1.11 (`rsa ^0.9.10`) next to `sqlx-mysql` 0.9.0.

No local patch clears both copies. Patching only `superboring` leaves `rsa` 0.9.10 on `sqlx-mysql` 0.8.6. Cargo allows both versions in one lock, and Dependabot alerts on the 0.9.10 copy.

## Open question for Harry and Mark

The call path is answered from public source. What is not public is a Nym revision we are supposed to build.

Ask: when will one Nym revision put `superboring` on 0.1.19 (or later) and `sqlx` on 0.9 together, so both `rsa` copies can resolve to final 0.10.0? 1.21.6 and `develop` as of 2026-12-15 do not. We should wait for that revision rather than fork `sqlx` 0.8 inside the spike.

---

## Do not claim yet

- That the helpers are free of GHSA-c38w-74pg-36hr.
- That Nym `develop` as of 2026-12-15 fixes it.
- That `rsa` 0.10.0-rc.18 is the patched release. The advisory names 0.10.0.
- That the spike calls `private_decrypt`. The function is in `superboring` 0.1.17. The Nym JWT file we read uses Ed25519, and `jwe` is off. Uncalled is not the same as absent from the crate.
- Any new IP-relocation, sync-cost, or handshake number. None were measured in this pass.
