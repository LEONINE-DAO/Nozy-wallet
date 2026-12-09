//! Teach the pinned librustzcash crates about `BranchId::Nu8`.
//!
//! `zcash_primitives` and `pczt` at rev 4d9a68dc match on `BranchId` exhaustively
//! and do not know NU8. This runs before those crates compile because they depend
//! on `zcash_protocol`. A fresh checkout is patched in place; an already-patched
//! tree is left alone.

use std::fs;
use std::path::{Path, PathBuf};

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo::rustc-check-cfg=cfg(zcash_unstable, values(\"nu7\"))");
    let Ok(cargo_home) = cargo_home() else {
        return;
    };
    let checkouts = cargo_home.join("git").join("checkouts");
    let Ok(entries) = fs::read_dir(&checkouts) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if !name.starts_with("librustzcash-") {
            continue;
        }
        let Ok(revs) = fs::read_dir(entry.path()) else {
            continue;
        };
        for rev in revs.flatten() {
            if rev.file_name().to_string_lossy() != "4d9a68d" {
                continue;
            }
            patch_tree(&rev.path());
        }
    }
}

fn cargo_home() -> Result<PathBuf, std::env::VarError> {
    if let Ok(home) = std::env::var("CARGO_HOME") {
        return Ok(PathBuf::from(home));
    }
    let home = std::env::var("USERPROFILE").or_else(|_| std::env::var("HOME"))?;
    Ok(PathBuf::from(home).join(".cargo"))
}

fn patch_tree(root: &Path) {
    patch_file(
        &root.join("zcash_primitives/src/transaction/mod.rs"),
        &[
            (
                "            #[cfg(zcash_unstable = \"nu7\")]\n            BranchId::Nu7 => TxVersion::V6,\n        }",
                "            #[cfg(zcash_unstable = \"nu7\")]\n            BranchId::Nu7 => TxVersion::V6,\n            BranchId::Nu8 => TxVersion::V6,\n        }",
            ),
            (
                "                Nu7 => false, // ZIP 2003\n            },",
                "                Nu7 => false, // ZIP 2003\n                Nu8 => false,\n            },",
            ),
            (
                "                Nu7 => true,\n            },\n            TxVersion::V6 => match consensus_branch_id {",
                "                Nu7 => true,\n                Nu8 => true,\n            },\n            TxVersion::V6 => match consensus_branch_id {",
            ),
            (
                "                Nu7 => true, // ZIP 230 or ZIP 248, whichever is chosen for activation\n            },",
                "                Nu7 => true, // ZIP 230 or ZIP 248, whichever is chosen for activation\n                Nu8 => true,\n            },",
            ),
            (
                "            BranchId::Nu7 => Just(TxVersion::V6).boxed(),\n        }",
                "            BranchId::Nu7 => Just(TxVersion::V6).boxed(),\n            BranchId::Nu8 => Just(TxVersion::V6).boxed(),\n        }",
            ),
        ],
    );
    patch_file(
        &root.join("zcash_primitives/src/transaction/builder.rs"),
        &[(
            "                BranchId::Nu7 => true,\n                _ => false,",
            "                BranchId::Nu7 => true,\n                BranchId::Nu8 => true,\n                _ => false,",
        )],
    );
    patch_file(
        &root.join("pczt/src/roles/creator/mod.rs"),
        &[(
            "            BranchId::Nu7 => (V6_TX_VERSION, V6_VERSION_GROUP_ID),\n        };",
            "            BranchId::Nu7 => (V6_TX_VERSION, V6_VERSION_GROUP_ID),\n            BranchId::Nu8 => (V6_TX_VERSION, V6_VERSION_GROUP_ID),\n        };",
        )],
    );
}

fn patch_file(path: &Path, replacements: &[(&str, &str)]) {
    let Ok(mut source) = fs::read_to_string(path) else {
        return;
    };
    let mut changed = false;
    for (from, to) in replacements {
        if source.contains(to) {
            continue;
        }
        let updated = source.replacen(from, to, 1);
        if updated != source {
            source = updated;
            changed = true;
        }
    }
    if changed {
        let _ = fs::write(path, source);
    }
}
