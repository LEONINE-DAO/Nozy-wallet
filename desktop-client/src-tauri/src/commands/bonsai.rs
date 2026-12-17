//! Agent desk for a throwaway Bonsai `tutest1` address.
//!
//! The Zakura pins cannot link into this binary beside the Ironwood wallet.
//! Signing stays in the `nozy-bonsai` helper. This command talks to the public
//! testnet lightwalletd, then asks the helper to derive, claim, or sign.
//! The seed is not the wallet seed and is not returned to the desk.

use crate::error::TauriError;
use directories::ProjectDirs;
use nozy::nu8::{activation_from_reports, LwdNu8Report, Nu8Height};
use serde::Serialize;
use std::path::{Path, PathBuf};
use std::process::Command;
use tauri::command;
use zeaking::lwd::proto::{Empty, TxFilter};

const SPENDABLE_CONFIRMATIONS: u32 = 6;

#[derive(Debug, Serialize)]
pub struct BonsaiDeskStatus {
    pub enabled: bool,
    pub address: String,
    pub txid: String,
    pub confirmed_zatoshis: u64,
    pub pending_zatoshis: u64,
    pub confirmations: u32,
    pub spendable: bool,
    pub message: String,
}

#[derive(Debug, Serialize)]
pub struct BonsaiFaucetResponse {
    pub address: String,
    pub txid: String,
    pub value_zatoshis: u64,
    pub message: String,
}

#[derive(Debug, Serialize)]
pub struct BonsaiSpendResponse {
    pub txid: String,
    pub recipient: String,
    pub paid_zatoshis: u64,
    pub fee_zatoshis: u64,
    pub message: String,
}

struct Fork {
    url: String,
    nu8_height: u32,
    tip: u32,
}

struct SavedGrant {
    txid: String,
    zatoshis: u64,
}

fn desk_err(message: impl Into<String>) -> TauriError {
    TauriError {
        message: message.into(),
        code: Some("BONSAI".into()),
    }
}

fn data_dir() -> Result<PathBuf, TauriError> {
    let dir = ProjectDirs::from("org", "LeonineDAO", "NozyBonsai")
        .map(|dirs| dirs.data_dir().to_path_buf())
        .ok_or_else(|| desk_err("the Bonsai test key folder is unavailable"))?;
    std::fs::create_dir_all(&dir)
        .map_err(|err| desk_err(format!("could not store the test key: {err}")))?;
    Ok(dir)
}

fn seed_hex(dir: &Path) -> Result<String, TauriError> {
    let path = dir.join("seed.hex");
    if let Ok(existing) = std::fs::read_to_string(&path) {
        let trimmed = existing.trim().to_string();
        if hex::decode(&trimmed)
            .map(|bytes| bytes.len() == 32)
            .unwrap_or(false)
        {
            return Ok(trimmed);
        }
    }
    let mut bytes = [0u8; 32];
    getrandom::getrandom(&mut bytes)
        .map_err(|_| desk_err("this computer could not make a test key"))?;
    let encoded = hex::encode(bytes);
    std::fs::write(&path, &encoded)
        .map_err(|err| desk_err(format!("could not store the test key: {err}")))?;
    Ok(encoded)
}

fn grant_path(dir: &Path) -> PathBuf {
    dir.join("faucet.txt")
}

fn load_grant(dir: &Path) -> Option<SavedGrant> {
    let raw = std::fs::read_to_string(grant_path(dir)).ok()?;
    let mut lines = raw.lines();
    let txid = lines.next()?.trim().to_string();
    let zatoshis = lines.next()?.trim().parse().ok()?;
    if hex::decode(&txid)
        .map(|bytes| bytes.len() == 32)
        .unwrap_or(false)
    {
        Some(SavedGrant { txid, zatoshis })
    } else {
        None
    }
}

fn save_grant(dir: &Path, txid: &str, zatoshis: u64) -> Result<(), TauriError> {
    std::fs::write(grant_path(dir), format!("{txid}\n{zatoshis}\n"))
        .map_err(|err| desk_err(format!("could not remember the faucet payment: {err}")))
}

fn helper_path() -> Result<PathBuf, TauriError> {
    if let Ok(raw) = std::env::var("NOZY_BONSAI_BIN") {
        let path = PathBuf::from(raw);
        if path.is_file() {
            return Ok(path);
        }
        return Err(desk_err(format!(
            "NOZY_BONSAI_BIN is not a file: {}",
            path.display()
        )));
    }
    let exe_name = if cfg!(windows) {
        "nozy-bonsai.exe"
    } else {
        "nozy-bonsai"
    };
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            let mut dirs = vec![dir.to_path_buf(), dir.join("resources")];
            if let Some(parent) = dir.parent() {
                dirs.push(parent.join("resources"));
            }
            for folder in dirs {
                let sibling = folder.join(&exe_name);
                if sibling.is_file() {
                    return Ok(sibling);
                }
                if let Ok(entries) = std::fs::read_dir(&folder) {
                    for entry in entries.flatten() {
                        let name = entry.file_name();
                        let name = name.to_string_lossy();
                        if name.starts_with("nozy-bonsai") && entry.path().is_file() {
                            return Ok(entry.path());
                        }
                    }
                }
            }
        }
    }
    let mut cursor = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    for _ in 0..4 {
        for profile in ["release", "debug"] {
            let candidate = cursor
                .join("nozy-bonsai")
                .join("target")
                .join(profile)
                .join(&exe_name);
            if candidate.is_file() {
                return Ok(candidate);
            }
        }
        if !cursor.pop() {
            break;
        }
    }
    Err(desk_err(
        "the Bonsai helper is not built. From the repo, run: cargo build --release --manifest-path nozy-bonsai/Cargo.toml",
    ))
}

fn redact(text: &str, seed: &str) -> String {
    text.replace(seed, "[test key]")
}

fn run_helper(args: &[&str], height: u32, target: Option<u32>) -> Result<String, TauriError> {
    let bin = helper_path()?;
    let dir = data_dir()?;
    let seed = seed_hex(&dir)?;
    let mut command = Command::new(&bin);
    command
        .args(args)
        .env("NOZY_BONSAI_SEED_HEX", &seed)
        .env("NOZY_BONSAI_NU8_HEIGHT", height.to_string())
        .env_remove("NOZY_BONSAI_RPC");
    if let Some(target) = target {
        command.env("NOZY_BONSAI_TARGET_HEIGHT", target.to_string());
    }
    let output = command
        .output()
        .map_err(|err| desk_err(format!("could not start the Bonsai helper: {err}")))?;
    let stdout = String::from_utf8_lossy(&output.stdout).to_string();
    let stderr = String::from_utf8_lossy(&output.stderr).to_string();
    if !output.status.success() {
        let detail = if stderr.trim().is_empty() {
            stdout.trim()
        } else {
            stderr.trim()
        };
        let detail = if detail.is_empty() {
            "the Bonsai helper failed".to_string()
        } else {
            redact(detail, &seed)
        };
        return Err(desk_err(detail));
    }
    Ok(stdout)
}

async fn open_fork() -> Result<Fork, TauriError> {
    let urls = [
        nozy::nu8::NU8_TESTNET_FORK_LWD,
        nozy::nu8::NU8_TESTNET_LWD_FALLBACK,
    ];
    let mut last = "the public testnet lightwalletd did not answer".to_string();
    for url in urls {
        match fork_from(url).await {
            Ok(fork) => return Ok(fork),
            Err(err) => last = err.message,
        }
    }
    Err(desk_err(last))
}

async fn fork_from(url: &str) -> Result<Fork, TauriError> {
    let mut client = zeaking::lwd::connect_lightwalletd(url)
        .await
        .map_err(|err| desk_err(format!("{url} did not connect: {err}")))?;
    let info = client
        .get_lightd_info(Empty {})
        .await
        .map_err(|err| desk_err(format!("{url} did not report the chain: {err}")))?
        .into_inner();
    let report = LwdNu8Report {
        chain_name: info.chain_name,
        upgrade_name: info.upgrade_name,
        upgrade_height: info.upgrade_height,
        consensus_branch_id: info.consensus_branch_id,
        block_height: info.block_height,
    };
    let nu8_height = match activation_from_reports(std::slice::from_ref(&report), true) {
        Nu8Height::Active(height) => height,
        Nu8Height::Conflict => {
            return Err(desk_err("the testnet servers disagree on the NU8 height"))
        }
        Nu8Height::Unknown => return Err(desk_err(format!("{url} has not listed an NU8 height"))),
    };
    let tip = u32::try_from(info.block_height).unwrap_or(u32::MAX);
    Ok(Fork {
        url: url.to_string(),
        nu8_height,
        tip,
    })
}

async fn faucet_transaction(url: &str, txid: &str) -> Result<Option<(Vec<u8>, u64)>, TauriError> {
    let mut client = zeaking::lwd::connect_lightwalletd(url)
        .await
        .map_err(|err| desk_err(format!("{url} did not connect: {err}")))?;
    let raw = hex::decode(txid.trim())
        .map_err(|_| desk_err("the faucet transaction id is 64 hex characters"))?;
    if raw.len() != 32 {
        return Err(desk_err("the faucet transaction id is 64 hex characters"));
    }
    let mut flipped = raw.clone();
    flipped.reverse();
    let hashes = if flipped == raw {
        vec![raw]
    } else {
        vec![raw, flipped]
    };
    for hash in hashes {
        match client
            .get_transaction(TxFilter {
                block: None,
                index: 0,
                hash,
            })
            .await
        {
            Ok(response) => {
                let tx = response.into_inner();
                if !tx.data.is_empty() {
                    return Ok(Some((tx.data, tx.height)));
                }
            }
            Err(status) => {
                let text = status.to_string().to_ascii_lowercase();
                if text.contains("not found") || text.contains("invalid") {
                    continue;
                }
                return Err(desk_err(format!(
                    "could not read the faucet transaction: {status}"
                )));
            }
        }
    }
    Ok(None)
}

fn confirmations(mined: u64, tip: u32) -> u32 {
    let mined = u32::try_from(mined).unwrap_or(0);
    if mined == 0 || mined > tip {
        0
    } else {
        tip.saturating_sub(mined).saturating_add(1)
    }
}

fn field_after(text: &str, label: &str) -> Option<String> {
    text.lines().find_map(|line| {
        let (name, value) = line.split_once(':')?;
        if name.trim().eq_ignore_ascii_case(label) {
            Some(value.trim().to_string())
        } else {
            None
        }
    })
}

fn status_from(
    address: String,
    grant: Option<SavedGrant>,
    seen: Option<(u64, u32)>,
) -> BonsaiDeskStatus {
    let (txid, amount, mined_height, confs) = match (grant, seen) {
        (Some(grant), Some((height, confs))) => (grant.txid, grant.zatoshis, height, confs),
        (Some(grant), None) => (grant.txid, grant.zatoshis, 0, 0),
        (None, _) => (String::new(), 0, 0, 0),
    };
    let on_chain = mined_height > 0;
    let confirmed_zatoshis = if on_chain { amount } else { 0 };
    let pending_zatoshis = if !txid.is_empty() && !on_chain {
        amount
    } else {
        0
    };
    let spendable = confirmed_zatoshis > 0 && confs >= SPENDABLE_CONFIRMATIONS;
    let message = if spendable {
        format!(
            "{:.8} TAZ is confirmed on the Bonsai address. It can be spent to the next test address.",
            confirmed_zatoshis as f64 / 100_000_000.0
        )
    } else if confirmed_zatoshis > 0 {
        format!(
            "{:.8} TAZ has {confs} confirmation(s). It spends after {SPENDABLE_CONFIRMATIONS}.",
            confirmed_zatoshis as f64 / 100_000_000.0
        )
    } else if pending_zatoshis > 0 {
        format!(
            "{:.8} TAZ is waiting to be seen on the public testnet. It spends after {SPENDABLE_CONFIRMATIONS} confirmations.",
            pending_zatoshis as f64 / 100_000_000.0
        )
    } else {
        "No Bonsai coins yet. Request the faucet. These coins have no value.".into()
    };
    BonsaiDeskStatus {
        enabled: true,
        address,
        txid,
        confirmed_zatoshis,
        pending_zatoshis,
        confirmations: confs,
        spendable,
        message,
    }
}

#[command]
pub async fn get_bonsai_desk_status() -> Result<BonsaiDeskStatus, TauriError> {
    let _ = helper_path()?;
    let dir = data_dir()?;
    let _ = seed_hex(&dir)?;
    let fork = open_fork().await?;
    let stdout = run_helper(&["address"], fork.nu8_height, None)?;
    let address = stdout
        .lines()
        .find(|line| line.starts_with("tutest1"))
        .unwrap_or("")
        .trim()
        .to_string();
    if !address.starts_with("tutest1") {
        return Err(desk_err(
            "the Bonsai helper did not return a tutest1 address",
        ));
    }
    let grant = load_grant(&dir);
    let seen = match &grant {
        Some(grant) => match faucet_transaction(&fork.url, &grant.txid).await? {
            Some((_, height)) => Some((height, confirmations(height, fork.tip))),
            None => None,
        },
        None => None,
    };
    Ok(status_from(address, grant, seen))
}

#[command]
pub async fn request_bonsai_faucet() -> Result<BonsaiFaucetResponse, TauriError> {
    let dir = data_dir()?;
    let fork = open_fork().await?;
    let stdout = run_helper(&["faucet"], fork.nu8_height, None)?;
    let address = field_after(&stdout, "address").unwrap_or_default();
    let txid = field_after(&stdout, "txid").unwrap_or_default();
    let value_zatoshis = field_after(&stdout, "zatoshis")
        .and_then(|value| value.parse().ok())
        .unwrap_or(0);
    if !address.starts_with("tutest1")
        || hex::decode(&txid)
            .map(|bytes| bytes.len() != 32)
            .unwrap_or(true)
    {
        return Err(desk_err(
            "the faucet did not return a Bonsai address and transaction id",
        ));
    }
    save_grant(&dir, &txid, value_zatoshis)?;
    Ok(BonsaiFaucetResponse {
        address,
        txid,
        value_zatoshis,
        message: format!(
            "Faucet paid {:.8} TAZ. It spends after {SPENDABLE_CONFIRMATIONS} confirmations. These coins have no value.",
            value_zatoshis as f64 / 100_000_000.0
        ),
    })
}

#[command]
pub async fn spend_bonsai_faucet() -> Result<BonsaiSpendResponse, TauriError> {
    let dir = data_dir()?;
    let grant = load_grant(&dir).ok_or_else(|| desk_err("Request the faucet before spending"))?;
    let fork = open_fork().await?;
    let (raw, mined) = faucet_transaction(&fork.url, &grant.txid)
        .await?
        .ok_or_else(|| {
            desk_err("the public testnet lightwalletd does not have that faucet transaction yet")
        })?;
    let confs = confirmations(mined, fork.tip);
    if confs < SPENDABLE_CONFIRMATIONS {
        return Err(desk_err(format!(
            "the faucet transaction has {confs} confirmation(s). It spends after {SPENDABLE_CONFIRMATIONS}."
        )));
    }
    let target = fork.tip.saturating_add(1);
    let raw_hex = hex::encode(&raw);
    let stdout = run_helper(&["sign", &raw_hex], fork.nu8_height, Some(target))?;
    let signed: serde_json::Value = serde_json::from_str(stdout.trim())
        .map_err(|_| desk_err("the signed test transaction was unreadable"))?;
    let raw_hex = signed
        .get("rawHex")
        .and_then(|value| value.as_str())
        .ok_or_else(|| desk_err("the signed test transaction was empty"))?;
    let raw_tx =
        hex::decode(raw_hex).map_err(|_| desk_err("the signed test transaction was not hex"))?;
    let mut client = zeaking::lwd::connect_lightwalletd(&fork.url)
        .await
        .map_err(|err| desk_err(format!("could not broadcast: {err}")))?;
    zeaking::lwd::send_transaction(&mut client, raw_tx)
        .await
        .map_err(|err| desk_err(format!("the testnet rejected the spend: {err}")))?;
    let txid = signed
        .get("txid")
        .and_then(|value| value.as_str())
        .unwrap_or("")
        .to_string();
    let recipient = signed
        .get("recipient")
        .and_then(|value| value.as_str())
        .unwrap_or("")
        .to_string();
    let paid_zatoshis = signed
        .get("paidZatoshis")
        .and_then(|value| value.as_u64())
        .unwrap_or(0);
    let fee_zatoshis = signed
        .get("feeZatoshis")
        .and_then(|value| value.as_u64())
        .unwrap_or(0);
    Ok(BonsaiSpendResponse {
        txid,
        recipient,
        paid_zatoshis,
        fee_zatoshis,
        message: format!(
            "Spent {:.8} TAZ to the next Bonsai address. Fee {:.8} TAZ.",
            paid_zatoshis as f64 / 100_000_000.0,
            fee_zatoshis as f64 / 100_000_000.0
        ),
    })
}
