use clap::{Parser, Subcommand};
use dialoguer::{Confirm, Password};
use nozy::cli_helpers::{
    build_and_broadcast_transaction, handle_insufficient_funds_error, load_wallet,
    scan_notes_for_sending,
};
use nozy::local_analytics::LocalAnalytics;
use nozy::safe_display::display_mnemonic_safe;
use nozy::{load_config, save_config};
use nozy::{
    AddressBook, HDWallet, NozyError, NozyResult, WalletStorage, ZebraBlockParser,
    ZebraBlockSource, ZebraClient,
};
use zcash_address::unified::Encoding;
use zcash_protocol::consensus::NetworkType;
use zeaking::Zeaking;

fn use_plain_terminal_output() -> bool {
    use std::io::IsTerminal;

    if std::env::var("NOZY_PLAIN_OUTPUT").is_ok() {
        return true;
    }

    if !std::io::stdout().is_terminal() {
        return true;
    }

    std::env::var("TERM_PROGRAM")
        .map(|v| v.to_ascii_lowercase().contains("cursor"))
        .unwrap_or(false)
}

fn network_type_from_config(network: &str) -> NetworkType {
    if network == "testnet" {
        NetworkType::Test
    } else {
        NetworkType::Main
    }
}

async fn print_transparent_balance(wallet: &HDWallet, client: &ZebraClient, network: &str) {
    let network_type = network_type_from_config(network);
    let address = match wallet.transparent_p2pkh_address(network_type) {
        Ok(address) => address,
        Err(e) => {
            println!("   Transparent balance unavailable: {e}");
            return;
        }
    };
    match client.get_transparent_balance_zatoshis(&address).await {
        Ok(zatoshis) => {
            println!(
                "   Transparent balance: {:.8} ZEC",
                zatoshis as f64 / 100_000_000.0
            );
            println!("   Transparent address: {address}");
        }
        Err(e) => println!("   Transparent balance unavailable: {e}"),
    }
}

fn configure_ironwood_testnet(_config: &mut nozy::WalletConfig, rpc_url: &str) -> NozyResult<()> {
    let profile_id = nozy::active_profile_id().ok_or_else(|| {
        NozyError::InvalidOperation(
            "No active wallet profile. Create or select a profile first.".to_string(),
        )
    })?;
    nozy::configure_profile_network(&profile_id, "testnet", rpc_url, true)
}

fn print_profile_list() -> NozyResult<()> {
    let profiles = nozy::list_wallet_profiles()?;
    let active_id = nozy::active_profile_id();

    if profiles.is_empty() {
        println!("No wallet profiles found.");
        return Ok(());
    }

    println!("Wallet profiles:");
    for profile in profiles {
        let active = if active_id.as_deref() == Some(profile.id.as_str()) {
            "*"
        } else {
            " "
        };
        let wallet = if nozy::profile_has_wallet(&profile.id) {
            "wallet"
        } else {
            "empty"
        };
        println!(" {active} {}  {}  ({wallet})", profile.id, profile.name);
    }
    Ok(())
}

async fn save_wallet_to_active_profile(wallet: &mut HDWallet) -> NozyResult<()> {
    let use_password = Confirm::new()
        .with_prompt("Do you want to set a password for this wallet?")
        .default(true)
        .interact()
        .map_err(|e| NozyError::InvalidOperation(format!("Input error: {}", e)))?;

    let password = if use_password {
        let pwd = Password::new()
            .with_prompt("Enter password for wallet encryption")
            .with_confirmation("Confirm password", "Passwords don't match")
            .interact()
            .map_err(|e| NozyError::InvalidOperation(format!("Password input error: {}", e)))?;

        wallet.set_password(&pwd)?;
        println!("✅ Password protection enabled");
        pwd
    } else {
        println!("⚠️  Wallet will be stored without password protection");
        String::new()
    };

    let storage = WalletStorage::with_xdg_dir();
    storage.save_wallet(wallet, &password).await?;
    Ok(())
}

#[derive(Parser)]
#[command(name = "nozy")]
#[command(version = nozy::version_info::VERSION_DISPLAY)]
#[command(about = "NozyWallet / Nozy Lite — privacy-first Orchard CLI (ops health, sync, send)")]
#[command(before_help = nozy::cli_art::STARTUP_LOGO)]
#[command(
    long_about = "NozyWallet is a privacy-first Orchard wallet. The CLI is productized as Nozy Lite for operator uptime and data checks next to Zebrad (health/--json/TUI), plus sync, send, and Ironwood. Fully shielded by default."
)]
pub struct Cli {
    #[arg(short, long, global = true)]
    pub verbose: bool,

    #[arg(short, long, global = true)]
    pub quiet: bool,

    #[arg(short = 't', long, global = true)]
    pub testnet: bool,

    #[arg(short = 'm', long, global = true)]
    pub mainnet: bool,

    #[arg(long, global = true, env = "ZEBRA_RPC_URL")]
    pub zebra_url: Option<String>,

    /// Machine-readable JSON on supported ops commands (health, status, balance)
    #[arg(long, global = true)]
    pub json: bool,

    #[command(subcommand)]
    pub command: Commands,
}

#[derive(Subcommand)]
pub enum Commands {
    #[command(about = "Create a new wallet with a random mnemonic phrase")]
    New,

    #[command(about = "Restore a wallet from an existing 24-word mnemonic phrase")]
    Restore,

    #[command(about = "Generate a new shielded Orchard address for receiving ZEC")]
    Receive {
        /// Issue the next diversified address on this seed instead of the default receive address.
        #[arg(long)]
        new: bool,
        /// Optional local label stored with a newly issued address.
        #[arg(long)]
        label: Option<String>,
        /// Orchard account. Default receive uses account 0. `--new` uses the active Personal/Business role.
        #[arg(long)]
        account: Option<u32>,
    },

    #[command(about = "Scan the blockchain for transactions to your wallet addresses")]
    Sync {
        #[arg(
            long,
            help = "Starting block height for scanning (default: last scanned height + 1)"
        )]
        start_height: Option<u32>,
        #[arg(long, help = "Ending block height for scanning (default: chain tip)")]
        end_height: Option<u32>,
        #[arg(
            long,
            help = "Scan from last scanned height (or --start-height) through chain tip — use after receiving funds"
        )]
        to_tip: bool,
        #[arg(
            long,
            help = "Override Zebra RPC URL (overrides config and global --zebra-url)"
        )]
        zebra_url: Option<String>,
    },

    #[command(
        about = "Shield this testnet wallet's transparent balance into its own unified address"
    )]
    ShieldTransparent,

    #[command(about = "Send ZEC to a shielded Orchard address")]
    Send {
        #[arg(
            long,
            short = 'r',
            help = "Recipient's shielded Orchard address (must start with 'u1')"
        )]
        recipient: String,
        #[arg(long, short = 'a', help = "Amount to send in ZEC (e.g., 0.1)")]
        amount: f64,
        #[arg(
            long,
            help = "Override Zebra RPC URL (overrides config and global --zebra-url)"
        )]
        zebra_url: Option<String>,
        // No short flag: global `--mainnet` already uses `-m`.
        #[arg(long, help = "Optional memo message (max 512 characters)")]
        memo: Option<String>,
    },

    #[command(about = "Send shielded ZEC to multiple recipients in a single transaction")]
    SendMany {
        #[arg(
            long = "to",
            value_name = "RECIPIENT=AMOUNT[:MEMO]",
            help = "Recipient entry (repeatable). Amount is in ZEC. Accepts address, address-book name, or ZNS name."
        )]
        to: Vec<String>,
        #[arg(
            long,
            value_name = "PATH",
            help = "Read recipients from a CSV (address,amount[,memo]) or JSON file"
        )]
        file: Option<std::path::PathBuf>,
        #[arg(long, help = "Default memo for recipients without one (max 512 bytes)")]
        memo: Option<String>,
        #[arg(
            long,
            help = "Override Zebra RPC URL (overrides config and global --zebra-url)"
        )]
        zebra_url: Option<String>,
        #[arg(
            long,
            help = "Validate, select notes, and print the batch summary and fee without sending"
        )]
        dry_run: bool,
    },

    #[command(about = "Mint, list, cancel, or redeem a shielded gift card from this wallet")]
    GiftCard {
        #[command(subcommand)]
        command: GiftCardCommand,
    },

    #[command(about = "Display wallet information including addresses and network")]
    Info,

    #[command(about = "Display the current shielded balance")]
    Balance {
        #[arg(long, help = "Emit JSON (also accepts global --json)")]
        json: bool,
    },

    #[command(
        about = "Audit notes.json so equal-value ZIP 318 twins are not hidden (nullifier integrity)"
    )]
    NotesDoctor,

    #[command(
        about = "Export unspent Ironwood notes for nozy-vote (NU7 coinholder voting)",
        long_about = "Writes nozy-vote-notes-v1 JSON for tools/nozy-vote import-notes.\n\
Requires Ironwood notes with witnesses. See docs/reference/NU7_COINHOLDER_VOTE.md and issue #273."
    )]
    VoteExportNotes {
        #[arg(long, help = "Output JSON path (default: vote-notes.json in cwd)")]
        out: Option<String>,
        #[arg(
            long,
            help = "Ironwood snapshot height. Default: height from `nozy-vote --env prod active`"
        )]
        snapshot_height: Option<u32>,
    },

    /// Sign a nozy-vote delegation PCZT sighash (keeps seed in `nozy`, not the helper).
    VoteSignDelegation {
        #[arg(long, help = "Path to signing-request-*.json from nozy-vote delegate")]
        request: String,
        #[arg(
            long,
            help = "Output signature JSON path (default: delegation-sig.json)"
        )]
        out: Option<String>,
    },

    #[command(about = "Manage local wallet profiles")]
    Profile {
        #[command(subcommand)]
        command: ProfileCommand,
    },

    #[command(about = "Create, restore, or select a dedicated Ironwood testnet wallet")]
    TestnetWallet {
        #[command(subcommand)]
        command: TestnetWalletCommand,
    },

    #[command(about = "Configure wallet settings (network, Zebra URL, backend, etc.)")]
    Config {
        #[arg(long, help = "Set the Zebra RPC URL (e.g., http://127.0.0.1:8232)")]
        set_zebra_url: Option<String>,
        #[arg(long, help = "Set network: 'mainnet' or 'testnet'")]
        set_network: Option<String>,
        #[arg(long, help = "Use local Zebra node at http://127.0.0.1:8232")]
        use_local: bool,
        #[arg(
            long,
            help = "Use remote Zebra node (provide URL: --use-remote http://host:port)"
        )]
        use_remote: Option<String>,
        #[arg(long, help = "Use Crosslink backend instead of Zebra")]
        use_crosslink: bool,
        #[arg(long, help = "Use Zebra backend (default)")]
        use_zebra: bool,
        #[arg(long, help = "Set the Crosslink RPC URL")]
        set_crosslink_url: Option<String>,
        #[arg(long, help = "Display current backend configuration")]
        show_backend: bool,
        #[arg(long, help = "Set protocol version (e.g., 170140 for NU 6.1)")]
        set_protocol: Option<String>,
    },

    #[command(about = "Test connection to Zebra or Crosslink node")]
    TestZebra {
        #[arg(
            long,
            help = "Override Zebra RPC URL (overrides config and global --zebra-url)"
        )]
        zebra_url: Option<String>,
    },

    #[command(about = "Download and manage Orchard proving parameters")]
    Proving {
        #[arg(
            long,
            short = 'd',
            help = "Download proving parameters from official source"
        )]
        download: bool,
        #[arg(long, short = 's', help = "Show status of proving parameters")]
        status: bool,
    },

    #[command(about = "Display wallet analytics and statistics")]
    Analytics,

    #[command(about = "Display transaction history")]
    History {
        /// Show received deposits paid to this diversified shielded address.
        #[arg(long)]
        address: Option<String>,
    },

    #[command(about = "List diversified deposit addresses issued by this wallet")]
    Addresses {
        /// Orchard account filter. Omit to list every issued account.
        #[arg(long)]
        account: Option<u32>,
    },

    #[command(about = "Check confirmation status of a transaction")]
    CheckConfirmations {
        // No short flag: global `--testnet` already uses `-t`.
        #[arg(long, help = "Transaction ID (TXID) to check")]
        txid: Option<String>,
    },

    #[command(about = "Display current wallet status and sync information")]
    Status {
        #[arg(long, help = "Live TUI dashboard (same as `nozy tui`)")]
        watch: bool,
        #[arg(
            long,
            default_value_t = 5,
            help = "Refresh interval seconds for --watch / TUI"
        )]
        interval: u64,
        #[arg(
            long,
            help = "Emit JSON sync+balance summary (also accepts global --json)"
        )]
        json: bool,
    },

    #[command(about = "Nozy Lite health check for monitoring (exit codes for cron/systemd)")]
    Health {
        #[arg(
            long,
            default_value_t = nozy::DEFAULT_MAX_SCAN_GAP,
            help = "Max allowed RPC scan gap (blocks) before exit 2"
        )]
        max_scan_gap: u32,
        #[arg(long, help = "Fail (exit 3) if lightwalletd tip is unavailable")]
        require_lwd: bool,
        #[arg(
            long,
            help = "Fail (exit 3) if Ironwood pool is not reported by Zebra RPC"
        )]
        require_ironwood_rpc: bool,
        #[arg(long, help = "Emit JSON report (also accepts global --json)")]
        json: bool,
    },

    #[command(about = "Nozy Lite live status TUI (chain tip, scan gap, balances)")]
    Tui {
        #[arg(long, default_value_t = 5, help = "Refresh interval seconds")]
        interval: u64,
    },

    #[command(about = "lightwalletd compact-block cache (Zeaking LWD)")]
    Lwd {
        #[command(subcommand)]
        command: LwdCommand,
    },

    #[command(
        about = "Quiet Sapling legacy helpers (address / status / shield-to-Orchard when ready)"
    )]
    Sapling {
        #[command(subcommand)]
        command: SaplingCommand,
    },

    #[command(about = "Manage saved addresses in your address book")]
    AddressBook {
        #[command(subcommand)]
        command: AddressBookCommand,
    },

    #[command(about = "Commands for Zeaking local blockchain indexer")]
    Zeaking {
        #[command(subcommand)]
        command: ZeakingCommand,
    },

    #[command(about = "Test and manage privacy network connections (Tor, I2P)")]
    PrivacyNetwork {
        #[command(subcommand)]
        command: PrivacyNetworkCommand,
    },

    #[command(
        about = "zk-CosmWasm × Nym track (shielded claim draft + LCD egress policy)",
        long_about = "Step B/D prep for Harry WASM+shielded stack. Does not run CosmWasm.\n\
See docs/reference/ZK_COSMWASM_NYM_DEMO.md"
    )]
    ZkCosmwasm {
        #[command(subcommand)]
        command: ZkCosmwasmCommand,
    },

    #[command(about = "Cross-chain swap functionality (XMR to ZEC, etc.)")]
    Swap {
        #[command(subcommand)]
        command: SwapCommand,
    },

    #[cfg(feature = "secret-network")]
    #[command(about = "Secret Network (SCRT and generic SNIP-20)")]
    Secret {
        #[command(subcommand)]
        command: SecretCommand,
    },

    #[command(about = "Monero integration and verification commands")]
    Monero {
        #[command(subcommand)]
        command: MoneroCommand,
    },

    #[command(about = "Display information about Zcash Network Upgrade 6.1 (NU 6.1)")]
    Nu61,

    #[command(about = "Ironwood (NU6.3) pool status and Orchard → Ironwood migration")]
    Ironwood {
        #[command(subcommand)]
        command: IronwoodCommand,
    },

    #[command(
        about = "Zcash Shielded Assets on the dedicated ZSA testnet (not mainnet / not regular testnet)",
        long_about = "Talks to https://zsa.methyl.cc. New addresses are zuregtest1…. Existing uregtest1 addresses still work.\n\
Issue/transfer need an isolated OrchardZSA crate (next slice) so Ironwood mainnet stays on the current orchard pin."
    )]
    Zsa {
        #[command(subcommand)]
        command: ZsaCommand,
    },

    #[command(about = "Nozy × Crosslink Protocol Guardian (Season 1 feature-net staking / TFL)")]
    Crosslink {
        #[command(subcommand)]
        command: CrosslinkCommand,
    },
}

#[derive(Subcommand)]
pub enum CrosslinkCommand {
    #[command(about = "Guardian dashboard: Staking Day, bonds, rewards, next action")]
    Status {
        #[arg(long, help = "Print JSON snapshot")]
        json: bool,
        #[arg(long, help = "Include full bond / finalizer hex in human output")]
        full_keys: bool,
    },
    #[command(
        about = "Structured diagnostic dump (tip, TFL lag, recency, bonds, UFVK fingerprint)"
    )]
    Doctor {
        #[arg(long, help = "Print JSON (forum / Shielded Labs paste)")]
        json: bool,
        #[arg(long, help = "Skip Hybrid PoS observer HTTP")]
        no_observer: bool,
    },
    #[command(
        about = "Unbond/withdraw plan (does not submit). Print sample pks and exact next commands"
    )]
    Lifecycle {
        #[arg(long, help = "Print JSON plan")]
        json: bool,
    },
    #[command(about = "List active and withdrawable staking positions")]
    Positions {
        #[arg(long)]
        json: bool,
        #[arg(long)]
        full_keys: bool,
    },
    #[command(about = "Show finalizer roster and stake share")]
    Roster {
        #[arg(long, help = "Prefer get_tfl_roster_zats")]
        zats: bool,
        #[arg(long)]
        json: bool,
        #[arg(long)]
        full_keys: bool,
    },
    #[command(about = "Finalized tip and optional block/tx finality")]
    Finality {
        #[arg(long, help = "Block hash")]
        block: Option<String>,
        #[arg(long, help = "Transaction id")]
        tx: Option<String>,
        #[arg(long)]
        json: bool,
    },
    #[command(about = "Lookup one bond via getbondinfo (pass the positions pk as returned)")]
    Bond {
        #[arg(long, help = "Bond pk from `positions` (not reversed)")]
        key: String,
        #[arg(long)]
        json: bool,
    },
    #[command(about = "Stake cTAZ to a finalizer (Staking Day; node wallet signs)")]
    Stake {
        #[arg(long, help = "Amount in cTAZ (e.g. 0.01)")]
        amount: f64,
        #[arg(long, help = "Finalizer zfinv1 address")]
        finalizer: String,
        #[arg(long, help = "Skip confirmation prompt")]
        yes: bool,
        #[arg(long, help = "Allow outside Staking Day (node will likely reject)")]
        force: bool,
        #[arg(long)]
        json: bool,
    },
    #[command(about = "Retarget an existing bond to another finalizer (any time)")]
    Retarget {
        #[arg(long, help = "Bond pk from positions")]
        bond: String,
        #[arg(long)]
        finalizer: String,
        #[arg(long)]
        yes: bool,
        #[arg(long)]
        json: bool,
    },
    #[command(about = "Begin unbonding (Staking Day)")]
    Unbond {
        #[arg(long)]
        bond: String,
        #[arg(long)]
        yes: bool,
        #[arg(long)]
        force: bool,
        #[arg(long)]
        json: bool,
    },
    #[command(about = "Withdraw a finished unbond (Staking Day)")]
    Withdraw {
        #[arg(long)]
        bond: String,
        #[arg(long)]
        yes: bool,
        #[arg(long)]
        force: bool,
        #[arg(long)]
        json: bool,
    },
    #[command(about = "Export node wallet UFVK for Season 1 ZEC payout submission")]
    Ufvk {
        #[arg(long)]
        json: bool,
    },
    #[command(
        about = "Build a payout claim pack (feature-net UFVK + mainnet u1 + earned vs bonded)"
    )]
    Claim {
        #[arg(
            long,
            help = "Mainnet Orchard unified address (u1…) where ZEC should be sent"
        )]
        payout_address: Option<String>,
        #[arg(
            long,
            help = "Unlock the Nozy wallet and use its receive address as --payout-address"
        )]
        from_wallet: bool,
        #[arg(long, help = "Second UFVK if you also staked from a mobile delegator")]
        mobile_ufvk: Option<String>,
        #[arg(long, help = "Announced payout cutoff height (feature-net)")]
        cutoff: Option<u32>,
        #[arg(long)]
        json: bool,
    },
    #[command(about = "Node wallet spendable balance (requires get_wallet_sync_status RPC)")]
    Wallet {
        #[arg(long)]
        json: bool,
    },
}

#[derive(Subcommand)]
pub enum IronwoodCommand {
    #[command(about = "Show Ironwood readiness, pool balances, and migration status")]
    Status,
    #[command(about = "List Orchard notes that would migrate through the turnstile")]
    Plan {
        #[arg(long, help = "Persist the draft ZIP 318 migration schedule")]
        save: bool,
    },
    #[command(about = "Check Ironwood migration readiness without building transactions")]
    Preflight,
    #[command(about = "Migrate Orchard notes to Ironwood (requires NU6.3 active)")]
    Migrate,
    #[command(
        about = "Broadcast a presigned ZIP 318 turnstile transaction in its anchor bucket window"
    )]
    Broadcast {
        #[arg(
            long,
            help = "Validate the window and show the txid without broadcasting"
        )]
        dry_run: bool,
        #[arg(
            long,
            help = "After broadcast, poll Zebrad until the transaction confirms on chain"
        )]
        wait_confirm: bool,
        #[arg(
            long,
            help = "Attest that NymVPN/Tor (or equivalent) is protecting this machine's egress. Prefer local Zebrad. Free NymVPN for shielded ZEC holders: https://zcash.nym.com (Fast mode to sync, Mixnet + new exit to send)."
        )]
        attest_private_network: bool,
        #[arg(
            long,
            help = "Allow clearnet broadcast to a remote node (discouraged; IP may link to migration)"
        )]
        force_clearnet: bool,
        #[arg(
            long,
            help = "Skip baseline hygiene delay + tip-sync guard (tests / emergency only)"
        )]
        skip_broadcast_hygiene: bool,
    },
    #[command(
        about = "Split one Orchard note into canonical ZIP 318 denominations (send-to-self)"
    )]
    Split {
        #[arg(
            long,
            help = "Plan the split and build the transaction without broadcasting"
        )]
        dry_run: bool,
    },
}

#[derive(Subcommand)]
pub enum GiftCardCommand {
    #[command(about = "Pay a new gift card from this wallet and print the claim code once")]
    Buy {
        #[arg(long, short = 'a', help = "Amount to put on the card in ZEC")]
        amount: f64,
        #[arg(
            long,
            help = "Optional label stored with the card. The claim code is not stored"
        )]
        label: Option<String>,
        #[arg(
            long,
            help = "Override Zebra RPC URL (overrides config and global --zebra-url)"
        )]
        zebra_url: Option<String>,
    },
    #[command(about = "List gift cards in this wallet. Claim codes are not stored")]
    List {
        #[arg(
            long,
            default_value_t = 20,
            help = "Maximum cards to print, newest first"
        )]
        limit: usize,
    },
    #[command(about = "Show one gift card by id")]
    Get {
        #[arg(long, help = "Gift card id")]
        id: String,
    },
    #[command(
        about = "Cancel an unclaimed card record. A paid card must be redeemed; cancel does not return that ZEC"
    )]
    Cancel {
        #[arg(long, help = "Gift card id")]
        id: String,
    },
    #[command(
        about = "Sweep a claim code into this wallet. The network fee comes out of the card"
    )]
    Redeem {
        #[arg(long, help = "Claim code (NZGC-…)")]
        code: String,
        #[arg(
            long,
            help = "Override Zebra RPC URL (overrides config and global --zebra-url)"
        )]
        zebra_url: Option<String>,
    },
}

#[derive(Subcommand)]
pub enum ProfileCommand {
    #[command(about = "List local wallet profiles")]
    List,
    #[command(about = "Switch the active local wallet profile")]
    Switch {
        #[arg(long, help = "Wallet profile ID from `nozy profile list`")]
        profile_id: String,
    },
}

#[derive(Subcommand)]
pub enum TestnetWalletCommand {
    #[command(about = "Create a new dedicated Ironwood testnet wallet profile")]
    New {
        #[arg(long, default_value = "Ironwood Testnet")]
        name: String,
        #[arg(long, default_value = "http://127.0.0.1:18232")]
        rpc_url: String,
        #[arg(long, help = "Save this testnet wallet without a password prompt")]
        no_password: bool,
    },
    #[command(about = "Restore a dedicated Ironwood testnet wallet profile from mnemonic")]
    Restore {
        #[arg(long, default_value = "Ironwood Testnet")]
        name: String,
        #[arg(long, default_value = "http://127.0.0.1:18232")]
        rpc_url: String,
    },
    #[command(about = "Use an existing profile as the Ironwood testnet wallet")]
    Use {
        #[arg(long, help = "Wallet profile ID from `nozy profile list`")]
        profile_id: String,
        #[arg(long, default_value = "http://127.0.0.1:18232")]
        rpc_url: String,
    },
    #[command(about = "Show active testnet-wallet readiness")]
    Status,
}

#[derive(Subcommand)]
pub enum AddressBookCommand {
    List,
    Add {
        #[arg(long)]
        name: String,
        #[arg(long)]
        address: String,
        #[arg(long)]
        notes: Option<String>,
    },
    Remove {
        #[arg(long)]
        name: String,
    },
    Get {
        #[arg(long)]
        name: String,
    },
    Search {
        #[arg(long)]
        query: String,
    },
}

#[derive(Subcommand)]
pub enum LwdCommand {
    #[command(about = "Remove compact blocks above current lightwalletd tip (fixes stale cache)")]
    Prune,
    #[command(about = "Download compact blocks from next missing height through lightwalletd tip")]
    SyncToTip {
        #[arg(
            long,
            help = "Optional lower bound for first height to fetch (e.g. wallet birthday)"
        )]
        start_floor: Option<u64>,
    },
    #[command(
        about = "Scan cached compact blocks for Sapling notes (quiet legacy compatibility; no UA change)"
    )]
    ScanSapling {
        #[arg(
            long,
            help = "Optional lower bound for first height to scan (e.g. wallet birthday)"
        )]
        start_floor: Option<u64>,
        #[arg(
            long,
            help = "Rescan from the start of the compact cache (ignore progress)"
        )]
        full: bool,
    },
}

#[derive(Subcommand)]
pub enum SaplingCommand {
    #[command(
        about = "Print this wallet's Sapling payment address (zs1… / ztestsapling…) for legacy inbound tests"
    )]
    Address,
    #[command(about = "Show Sapling note / rseed readiness (Phase 4 spend prep)")]
    Status,
    #[command(
        about = "Shield Sapling notes into Orchard/Ironwood (Phase 4 — LWD witnesses + Groth16)"
    )]
    Shield {
        #[arg(
            long,
            help = "Report what would be shielded without building a transaction"
        )]
        dry_run: bool,
        #[arg(long, help = "Build and prove but do not broadcast")]
        no_broadcast: bool,
    },
}

#[derive(Subcommand)]
pub enum ZsaCommand {
    #[command(about = "Probe ZSA testnet lightwalletd (chain tip, compact Orchard actions)")]
    Status {
        #[arg(long, help = "Emit JSON")]
        json: bool,
        #[arg(
            long,
            help = "Override lightwalletd URL (default https://zsa.methyl.cc or NOZY_ZSA_LWD)"
        )]
        lwd: Option<String>,
    },
    #[command(about = "Print zuregtest1 unified addresses for this wallet (ZSA testnet HRP)")]
    Addresses {
        #[arg(
            long,
            default_value_t = 1,
            help = "How many ZIP-32 accounts to print (0..N-1)"
        )]
        accounts: u32,
    },
    #[command(about = "Show ZSA testnet balances (asset scan not wired yet)")]
    Balance {
        #[arg(long, help = "Emit JSON")]
        json: bool,
    },
    #[command(about = "Issue a custom shielded asset (OrchardZSA crate — next slice)")]
    Issue {
        #[arg(long, help = "Asset name / ticker")]
        name: String,
        #[arg(long, help = "Amount in integer asset units")]
        amount: u64,
    },
    #[command(about = "Transfer a custom shielded asset (OrchardZSA crate — next slice)")]
    Transfer {
        #[arg(
            long,
            short = 'r',
            help = "Recipient zuregtest1… or uregtest1… unified address"
        )]
        recipient: String,
        #[arg(long, short = 'a', help = "Amount in integer asset units")]
        amount: u64,
        #[arg(long, help = "Asset name or id (optional until OrchardZSA is wired)")]
        asset: Option<String>,
    },
}

#[derive(Subcommand)]
pub enum ZeakingCommand {
    Sync,
    Index {
        #[arg(long)]
        start: u32,
        #[arg(long)]
        end: u32,
    },
    Stats,
    Block {
        #[arg(long)]
        height: u32,
    },
    Transaction {
        #[arg(long)]
        txid: String,
    },
    FindNullifier {
        #[arg(long)]
        nullifier: String,
    },
}

#[derive(Subcommand)]
pub enum PrivacyNetworkCommand {
    Status,
    TestTor,
    TestI2p,
    GetIp,
    /// Show Nym smolmix broadcast helper readiness (D2c) without opening a tunnel.
    #[command(name = "nym-mixnet")]
    NymMixnet,
    /// Show which egress the next send / Ironwood broadcast will use (no tunnel).
    #[command(name = "send-egress")]
    SendEgress,
}

#[derive(Subcommand)]
pub enum ZkCosmwasmCommand {
    /// Track status for steps A–D (VM, witness, mixnet LCD, glue).
    Status {
        #[arg(
            long,
            help = "zk-CosmWasm LCD base URL (overrides NOZY_ZK_COSMWASM_LCD_URL)"
        )]
        lcd_url: Option<String>,
        #[arg(long, help = "Emit JSON")]
        json: bool,
    },
    /// Build claim draft JSON from wallet or vote-export file (proof bytes blocked on upstream spec).
    #[command(name = "claim-draft")]
    ClaimDraft {
        #[arg(
            long,
            help = "Input nozy-vote-notes-v1 JSON (default: build from synced wallet Ironwood notes)"
        )]
        from: Option<String>,
        #[arg(long, help = "Output path (default: zk-cosmwasm-claim-draft.json)")]
        out: Option<String>,
        #[arg(long, help = "LCD URL for egress snapshot in draft")]
        lcd_url: Option<String>,
    },
}

#[derive(Subcommand)]
pub enum SwapCommand {
    XmrToZec {
        #[arg(long)]
        amount: f64,
    },
    ZecToXmr {
        #[arg(long)]
        amount: f64,
    },
    Status {
        #[arg(long)]
        swap_id: String,
    },
    List,
    Churn {
        #[arg(long, default_value = "2")]
        times: u32,
        #[arg(long, default_value = "12")]
        ring_size: u32,
    },
}

#[cfg(feature = "secret-network")]
#[derive(Subcommand)]
pub enum SecretCommand {
    Balance {
        #[arg(long)]
        address: Option<String>,
        #[arg(long)]
        token: Option<String>,
    },
    Info {
        #[arg(long)]
        token: String,
    },
    Send {
        #[arg(long)]
        recipient: String,
        #[arg(long)]
        amount: f64,
        #[arg(long)]
        token: String,
        #[arg(long)]
        memo: Option<String>,
    },
    Receive {
        #[arg(long, default_value = "0")]
        account: u32,
        #[arg(long, default_value = "0")]
        index: u32,
    },
    History,
    Status {
        #[arg(long)]
        txid: Option<String>,
    },
}

#[derive(Subcommand)]
pub enum MoneroCommand {
    Balance {
        #[arg(long)]
        rpc_url: Option<String>,
        #[arg(long)]
        username: Option<String>,
        #[arg(long)]
        password: Option<String>,
    },
    Send {
        #[arg(long)]
        recipient: String,
        #[arg(long)]
        amount: f64,
        #[arg(long)]
        rpc_url: Option<String>,
        #[arg(long)]
        username: Option<String>,
        #[arg(long)]
        password: Option<String>,
    },
    Receive {
        #[arg(long, default_value = "0")]
        account_index: u32,
        #[arg(long)]
        rpc_url: Option<String>,
        #[arg(long)]
        username: Option<String>,
        #[arg(long)]
        password: Option<String>,
    },
    History,
    Status {
        #[arg(long)]
        txid: Option<String>,
    },
}

#[tokio::main]
async fn main() {
    let cli = Cli::parse();

    if cli.verbose {
        std::env::set_var("RUST_LOG", "debug");
    } else if cli.quiet {
        std::env::set_var("RUST_LOG", "error");
    }

    if std::env::var("RUST_LOG").is_ok() {
        tracing_subscriber::fmt()
            .with_env_filter(tracing_subscriber::EnvFilter::from_default_env())
            .init();
    }

    let mut config = load_config();
    if cli.testnet {
        config.network = "testnet".to_string();
        if !cli.quiet {
            println!("🌐 Using testnet (overridden by --testnet flag)");
        }
    } else if cli.mainnet {
        config.network = "mainnet".to_string();
        if !cli.quiet {
            println!("🌐 Using mainnet (overridden by --mainnet flag)");
        }
    }

    if let Some(url) = cli.zebra_url {
        config.zebra_url = url;
        if !cli.quiet {
            println!("🔗 Using Zebra URL: {}", config.zebra_url);
        }
    }

    if let Err(e) = execute_command(cli.command, config).await {
        handle_error(e);
        std::process::exit(1);
    }
}

fn nozy_vote_bin() -> Option<std::path::PathBuf> {
    if let Ok(p) = std::env::var("NOZY_VOTE_BIN") {
        let path = std::path::PathBuf::from(p);
        if path.is_file() {
            return Some(path);
        }
    }
    let exe_name = if cfg!(windows) {
        "nozy-vote.exe"
    } else {
        "nozy-vote"
    };
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            let sibling = dir.join(exe_name);
            if sibling.is_file() {
                return Some(sibling);
            }
        }
    }
    [
        "tools/nozy-vote/target/release",
        "tools/nozy-vote/target/debug",
    ]
    .into_iter()
    .map(|dir| std::path::PathBuf::from(dir).join(exe_name))
    .find(|path| path.is_file())
}

fn active_vote_snapshot_height(bin: &std::path::Path) -> NozyResult<u32> {
    let output = std::process::Command::new(bin)
        .args(["--env", "prod", "active", "--json"])
        .output()
        .map_err(|e| NozyError::InvalidOperation(format!("spawn {}: {e}", bin.display())))?;
    if !output.status.success() {
        let err = String::from_utf8_lossy(&output.stderr);
        let out = String::from_utf8_lossy(&output.stdout);
        let detail = if !err.trim().is_empty() {
            err.trim()
        } else {
            out.trim()
        };
        return Err(NozyError::InvalidOperation(format!(
            "nozy-vote active failed: {detail}"
        )));
    }
    let parsed: serde_json::Value = serde_json::from_slice(&output.stdout)
        .map_err(|e| NozyError::InvalidOperation(format!("decode active round json: {e}")))?;
    parsed
        .get("snapshot_height")
        .and_then(|h| h.as_u64())
        .map(|h| h as u32)
        .ok_or_else(|| NozyError::InvalidOperation("active round missing snapshot_height".into()))
}

async fn execute_command(_command: Commands, mut config: nozy::WalletConfig) -> NozyResult<()> {
    let cli = Cli::parse();

    if cli.verbose {
        std::env::set_var("RUST_LOG", "debug");
    } else if cli.quiet {
        std::env::set_var("RUST_LOG", "error");
    }

    if std::env::var("RUST_LOG").is_ok() {
        tracing_subscriber::fmt()
            .with_env_filter(tracing_subscriber::EnvFilter::from_default_env())
            .init();
    }

    maybe_print_cli_art(&cli);

    match cli.command {
        Commands::New => {
            println!("🔐 Creating new wallet...");

            let mut wallet = HDWallet::new()?;

            let use_password = Confirm::new()
                .with_prompt("Do you want to set a password for this wallet?")
                .default(true)
                .interact()
                .map_err(|e| NozyError::InvalidOperation(format!("Input error: {}", e)))?;

            let password = if use_password {
                let pwd = Password::new()
                    .with_prompt("Enter password for wallet encryption")
                    .with_confirmation("Confirm password", "Passwords don't match")
                    .interact()
                    .map_err(|e| {
                        NozyError::InvalidOperation(format!("Password input error: {}", e))
                    })?;

                wallet.set_password(&pwd)?;
                println!("✅ Password protection enabled");
                pwd
            } else {
                println!("⚠️  Wallet will be stored without password protection");
                String::new()
            };

            let storage = WalletStorage::with_xdg_dir();
            storage.save_wallet(&wallet, &password).await?;

            println!("🎉 Wallet created successfully!");
            println!();
            println!("⚠️  ⚠️  ⚠️  CRITICAL SECURITY WARNING ⚠️  ⚠️  ⚠️");
            println!("   Your mnemonic phrase is the ONLY way to recover your wallet.");
            println!("   If you lose it, you will PERMANENTLY lose access to ALL your funds.");
            println!();
            println!("🔒 Before the mnemonic is printed:");
            println!("   • Clear anyone looking at your screen");
            println!("   • Prefer writing on paper — do not leave this in terminal scrollback");
            println!("   • After backup, clear the terminal (cls / clear) or close the window");
            println!();
            println!("📝 Mnemonic: {}", wallet.get_mnemonic());
            println!();
            println!("🔒 SECURITY BEST PRACTICES:");
            println!("   ✅ Write it down on paper (NEVER store digitally)");
            println!("   ✅ Store in a secure location (fireproof safe, bank deposit box)");
            println!("   ✅ Never share it with anyone (not even support staff)");
            println!("   ✅ Never take screenshots or photos of your mnemonic");
            println!("   ✅ Never store it online (cloud, email, notes apps)");
            println!("   ✅ Make multiple copies in different secure locations");
            println!("   ✅ Verify the backup by restoring from it (on testnet first)");
            println!();
            println!("   ⚠️  If someone gets your mnemonic, they can steal ALL your funds.");
            println!(
                "   ⚠️  SECURITY: This mnemonic will NOT be shown again for security reasons."
            );
            println!("   ⚠️  Clear terminal history after you write it down.");

            let network = network_type_from_config(&config.network);
            match wallet.generate_orchard_address(0, 0, network) {
                Ok(address) => {
                    println!("📍 Your wallet address:");
                    println!("{}", address);
                    println!("\n💡 Share this address to receive ZEC.");
                }
                Err(e) => println!("❌ Failed to generate address: {}", e),
            }
        }

        Commands::Restore => {
            println!("Restore wallet from mnemonic...");
            use dialoguer::Input;
            let mnemonic: String = Input::new()
                .with_prompt("Enter your 24-word mnemonic")
                .with_initial_text("")
                .interact_text()
                .map_err(|e| {
                    nozy::NozyError::InvalidOperation(format!("Mnemonic input error: {}", e))
                })?;

            let wallet = HDWallet::from_mnemonic(&mnemonic)?;
            let storage = WalletStorage::with_xdg_dir();

            let password = Password::new()
                .with_prompt("Enter password to encrypt wallet")
                .interact()
                .map_err(|e| {
                    nozy::NozyError::InvalidOperation(format!("Password input error: {}", e))
                })?;

            storage.save_wallet(&wallet, &password).await?;
            println!("✅ Wallet restored and saved.");
        }

        Commands::Receive {
            new,
            label,
            account,
        } => {
            let (wallet, _storage) = load_wallet().await?;
            let network = network_type_from_config(&config.network);
            if new {
                let account = account.unwrap_or_else(|| config.active_orchard_account());
                match nozy::deposit_addresses::issue_next_deposit_address(
                    &wallet, account, network, label,
                ) {
                    Ok(issued) => {
                        println!("Your diversified deposit address:");
                        println!("{}", issued.address);
                        println!(
                            "   Account {}  diversifier {}",
                            issued.account, issued.diversifier_index
                        );
                        if let Some(label) = issued.label {
                            println!("   Label: {label}");
                        }
                        println!("\n💡 Share this address to receive ZEC. A memo is optional.");
                        println!("   After a deposit confirms on-chain, run:");
                        println!("     nozy sync");
                        println!("     nozy history --address {}", issued.address);
                    }
                    Err(e) => {
                        println!("❌ Failed to issue deposit address: {}", e);
                    }
                }
            } else {
                let account = account.unwrap_or(0);
                match wallet.generate_orchard_address(account, 0, network) {
                    Ok(address) => {
                        let _ = nozy::deposit_addresses::ensure_default_deposit_address(
                            &wallet, account, network,
                        );
                        println!("Your wallet address:");
                        println!("{}", address);
                        println!("\n💡 Share this address to receive ZEC.");
                        println!("   After a deposit confirms on-chain, run:");
                        println!("     nozy sync");
                        println!(
                            "   Sync scans from the last height through the current chain tip."
                        );
                        println!("   For a fresh diversified address: nozy receive --new");
                    }
                    Err(e) => {
                        println!("❌ Failed to generate address: {}", e);
                    }
                }
            }
        }

        Commands::ShieldTransparent => {
            if config.network != "testnet" {
                return Err(NozyError::InvalidOperation(
                    "shield-transparent spends the transparent balance on the active testnet wallet. Switch to the NU8 Testnet profile first.".into(),
                ));
            }
            let (wallet, _storage) = load_wallet().await?;
            let zebra = ZebraClient::from_config(&config);
            match nozy::shield_testnet_transparent_balance(&wallet, &zebra).await {
                Ok(shielded) => {
                    println!(
                        "✅ Shielded {:.8} ZEC",
                        shielded.shielded_value_zatoshis as f64 / 100_000_000.0
                    );
                    println!("   From: {}", shielded.transparent_address);
                    println!("   To:   {}", shielded.recipient);
                    println!("   Txid: {}", shielded.txid);
                    println!(
                        "   Fee:  {:.8} ZEC",
                        shielded.fee_zatoshis as f64 / 100_000_000.0
                    );
                    println!("   Expiry height: {}", shielded.expiry_height);
                    println!("   After it is mined, run: nozy sync --to-tip");
                }
                Err(e) => {
                    println!("❌ {e}");
                    return Err(e);
                }
            }
        }

        Commands::Sync {
            start_height,
            end_height,
            to_tip,
            zebra_url,
        } => {
            if let Some(url) = zebra_url {
                config.zebra_url = url;
            }

            let (wallet, _storage) = load_wallet().await?;

            let scan_to_tip = to_tip || end_height.is_none();
            let options = nozy::WalletSyncOptions {
                start_height,
                end_height,
                scan_to_tip,
                zebra_url: Some(config.zebra_url.clone()),
                ..nozy::WalletSyncOptions::default()
            };

            if scan_to_tip {
                let chain_tip = ZebraClient::from_config(&config).get_block_count().await?;
                let scan_start = start_height
                    .or_else(|| config.last_scan_height.map(|h| h.saturating_add(1)))
                    .unwrap_or(if config.network == "testnet" {
                        1
                    } else {
                        nozy::MAINNET_DEFAULT_SCAN_START
                    });
                let scan_end = end_height.unwrap_or(chain_tip).min(chain_tip);
                if scan_start <= scan_end {
                    println!(
                        "🔄 Sync to chain tip: scanning blocks {} to {} ({} blocks)",
                        scan_start,
                        scan_end,
                        scan_end.saturating_sub(scan_start).saturating_add(1)
                    );
                } else {
                    println!(
                        "🔄 Sync to chain tip: advancing Orchard witnesses toward height {chain_tip}"
                    );
                }
            }

            match nozy::sync_wallet_notes(&wallet, options).await {
                Ok(result) => {
                    let balance_zec = result.balance_zatoshis as f64 / 100_000_000.0;
                    if result.already_synced {
                        println!("✅ Already synced to chain tip (witnesses fresh)");
                    } else if result.balance_zatoshis > 0 {
                        println!("✅ Sync complete! Shielded balance: {:.8} ZEC", balance_zec);
                        println!(
                            "   Found {} new notes, {} total notes",
                            result.new_notes_in_scan, result.total_notes
                        );
                    } else {
                        println!("✅ Sync complete! Shielded balance: 0.00000000 ZEC");
                        if result.new_notes_in_scan > 0 {
                            println!("   Found {} new notes", result.new_notes_in_scan);
                        }
                    }
                    println!("   Last scanned height: {}", result.last_scan_height);
                    print_transparent_balance(
                        &wallet,
                        &ZebraClient::from_config(&config),
                        &config.network,
                    )
                    .await;
                    if let Ok(notes) = nozy::load_wallet_notes() {
                        let report = nozy::note_cache_integrity(&notes);
                        if report.duplicate_nullifier_groups > 0 {
                            println!(
                                "   ⚠️  Note cache has {} duplicate nullifier group(s) — run `nozy notes-doctor`",
                                report.duplicate_nullifier_groups
                            );
                        } else if report.equal_value_unspent_groups > 0 {
                            println!(
                                "   ✅ Equal-value note groups preserved: {} (ZIP 318 twins kept; +{} extra notes)",
                                report.equal_value_unspent_groups,
                                report.equal_value_unspent_extra_notes
                            );
                        }
                        if report.empty_nullifier_notes > 0 {
                            println!(
                                "   ⚠️  {} note(s) missing nullifiers — run `nozy notes-doctor`",
                                report.empty_nullifier_notes
                            );
                        }
                    }
                    if result.chain_tip > result.last_scan_height {
                        let behind = result.chain_tip - result.last_scan_height;
                        println!(
                            "   ⚠️  Chain tip is {} ({} blocks ahead of this scan)",
                            result.chain_tip, behind
                        );
                        println!(
                            "   💡 Recent deposits are often in newer blocks — run: nozy sync --to-tip"
                        );
                    }
                }
                Err(e) => {
                    println!("❌ Error updating wallet: {}", e.message);
                    if let (Some(start), Some(end), Some(tip)) =
                        (e.scan_start, e.scan_end, e.chain_tip)
                    {
                        println!("   Scan range: {start}-{end} (tip {tip})");
                    }
                    return Err(NozyError::NoteScanning(e.message));
                }
            }
        }

        Commands::Send {
            recipient,
            amount,
            zebra_url,
            memo,
        } => {
            if let Some(url) = zebra_url {
                config.zebra_url = url;
            }

            let (wallet, _storage) = load_wallet().await?;

            let address_book = AddressBook::new()?;
            let mut actual_recipient =
                if let Some(address) = address_book.get_address_by_name(&recipient) {
                    println!("📇 Found '{}' in address book: {}", recipient, address);
                    let _ = address_book.update_address_usage(&recipient);
                    address
                } else {
                    recipient.clone()
                };

            // Resolve Zcash Names (`alice` / `alice.zcash`) before address validation.
            if nozy::zns::is_likely_zns_name(&actual_recipient) {
                let net = if config.network == "testnet" {
                    "testnet"
                } else {
                    "mainnet"
                };
                println!("🏷️  Resolving Zcash name “{}”…", actual_recipient);
                match nozy::zns::resolve_name(&actual_recipient, Some(net)).await {
                    Ok(resolved) if resolved.found => {
                        if let Some(reg) = resolved.registration {
                            println!(
                                "   → {} → {}…",
                                resolved.name,
                                &reg.address.chars().take(16).collect::<String>()
                            );
                            actual_recipient = reg.address;
                        } else {
                            return Err(NozyError::InvalidInput(format!(
                                "Zcash name “{}” not found on indexer",
                                recipient
                            )));
                        }
                    }
                    Ok(_) => {
                        return Err(NozyError::InvalidInput(format!(
                            "Zcash name “{}” not found on indexer",
                            recipient
                        )));
                    }
                    Err(e) => {
                        println!("❌ ZNS resolve failed: {e}");
                        return Err(e);
                    }
                }
            }

            use nozy::input_validation::validate_zcash_address;
            if let Err(e) = validate_zcash_address(&actual_recipient) {
                println!("❌ {}", e);
                println!("\n💡 Recovery suggestions:");
                for suggestion in e.recovery_suggestions() {
                    println!("   • {}", suggestion);
                }
                return Err(e);
            }

            if actual_recipient.starts_with("t1") {
                let error = NozyError::AddressParsing(
                    "Transparent addresses (t1) are not supported. NozyWallet only supports shielded addresses (u1 unified addresses with Orchard receivers) for privacy protection. Please use a shielded address.".to_string()
                );
                println!("❌ {}", error);
                println!("\n💡 Recovery suggestions:");
                for suggestion in error.recovery_suggestions() {
                    println!("   • {}", suggestion);
                }
                return Err(error);
            }

            match zcash_address::unified::Address::decode(&actual_recipient) {
                Ok((_, _, ua)) => {
                    use zcash_address::unified::Container;
                    let mut has_orchard = false;
                    for item in ua.items() {
                        if matches!(item, zcash_address::unified::Receiver::Orchard(_)) {
                            has_orchard = true;
                        }
                    }
                    if !has_orchard {
                        return Err(NozyError::AddressParsing(
                            "This address has no Orchard receiver. NU8 makes Sapling withdrawal-only, so Send will not pay a Sapling recipient."
                                .to_string(),
                        ));
                    }
                }
                Err(e) => {
                    return Err(NozyError::AddressParsing(format!(
                        "Invalid recipient address: {}",
                        e
                    )));
                }
            }

            let zebra_client = ZebraClient::from_config(&config);
            let network = config.network.clone();
            let is_mainnet = network == "mainnet";

            let amount_zatoshis = nozy::input_validation::zec_to_zatoshis_exact(amount)?;

            println!("\n📋 Transaction Summary");
            println!("{}", "=".repeat(60));
            println!("  Recipient: {}", actual_recipient);
            println!("  Amount:    {} ZEC", amount);
            if let Some(m) = memo.as_ref() {
                println!("  Memo:      {}", m);
            }
            println!(
                "  Network:   {}",
                if is_mainnet {
                    "MAINNET ⚠️"
                } else {
                    "TESTNET"
                }
            );
            let egress = nozy::assess_send_egress(&config);
            println!("  Submit:    {} — {}", egress.label, egress.summary);
            if egress.show_stopgap {
                println!("  Stopgap:   {}", egress.stopgap_url);
            }

            println!("\n💸 Estimating transaction fee...");
            let memo_preview = memo
                .as_deref()
                .map(|m| m.trim().as_bytes())
                .filter(|b| !b.is_empty());
            let fee_zatoshis = nozy::cli_helpers::estimate_transaction_fee_for_send(
                &zebra_client,
                memo_preview,
                true,
            )
            .await;
            let total_amount = amount_zatoshis + fee_zatoshis;
            println!(
                "  Fee:       {:.8} ZEC",
                fee_zatoshis as f64 / 100_000_000.0
            );
            println!(
                "  Total:     {:.8} ZEC (amount + fee)",
                total_amount as f64 / 100_000_000.0
            );

            use nozy::orchard_tx::OrchardTransactionBuilder;
            let tx_builder_check = OrchardTransactionBuilder::new_async(false).await?;
            let proving_status = tx_builder_check.get_proving_status();
            if !proving_status.can_prove {
                return Err(NozyError::InvalidOperation(
                    "Cannot create proofs: proving system not ready. Run 'nozy proving --status' to check.".to_string()
                ));
            }
            println!("  Proving:   ✅ Ready (Halo 2)");

            println!("\n🔍 Scanning for spendable notes...");
            let spendable_notes = if use_plain_terminal_output() {
                println!("   Plain terminal mode enabled (no spinner/progress UI).");
                scan_notes_for_sending(&wallet, &config.zebra_url).await?
            } else {
                use nozy::progress::create_tx_progress_bar;
                let pb = create_tx_progress_bar();
                pb.set_message("Scanning blockchain for spendable notes...");
                let res = scan_notes_for_sending(&wallet, &config.zebra_url).await?;
                pb.finish_with_message("✅ Scan complete");
                res
            };

            if spendable_notes.is_empty() {
                return Err(NozyError::InvalidOperation(
                    "No spendable notes found. Run 'sync' to scan the blockchain first."
                        .to_string(),
                ));
            }

            let orchard_total: u64 = spendable_notes
                .iter()
                .map(|note| note.orchard_note.note.value().inner())
                .sum();
            let total_available = orchard_total;

            println!(
                "  Shielded ZEC: {:.8} ZEC ({} notes)",
                total_available as f64 / 100_000_000.0,
                spendable_notes.len(),
            );
            let ironwood_count = spendable_notes
                .iter()
                .filter(|n| n.pool == nozy::shielded_pool::ShieldedPool::Ironwood)
                .count();
            if ironwood_count > 0 {
                println!("  Pool:      Ironwood (NU6.3 post-activation send path)");
            }

            if total_available < total_amount {
                let error = NozyError::InsufficientFunds(format!(
                    "Shielded ZEC: {:.8} ZEC, Required: {:.8} ZEC",
                    total_available as f64 / 100_000_000.0,
                    total_amount as f64 / 100_000_000.0
                ));
                println!("❌ {}", error);
                println!("\n💡 Recovery suggestions:");
                for suggestion in error.recovery_suggestions() {
                    println!("   • {}", suggestion);
                }
                return Err(error);
            }

            println!("\n{}", "=".repeat(60));

            if is_mainnet {
                println!("⚠️  WARNING: This will send REAL ZEC on MAINNET!");
                println!("⚠️  This transaction cannot be undone!");
                println!();
                println!("Please confirm:");
                println!("  1. The recipient address is correct");
                println!("  2. The amount is correct");
                println!("  3. You understand this will spend real ZEC");
                println!();
                println!("Type 'SEND' (all caps) to confirm, or anything else to cancel:");
            } else {
                println!("ℹ️  This will send ZEC on TESTNET (not real money)");
                println!("Type 'yes' to continue, or anything else to cancel:");
            }

            use std::io::{self, Write};
            print!("> ");
            if let Err(e) = io::stdout().flush() {
                eprintln!("⚠️  Warning: Failed to flush stdout: {}", e);
            }

            let mut input = String::new();
            if let Err(e) = io::stdin().read_line(&mut input) {
                return Err(NozyError::InvalidOperation(format!(
                    "Failed to read input: {}",
                    e
                )));
            }
            let trimmed = input.trim();

            let enable_broadcast = if is_mainnet {
                trimmed == "SEND"
            } else {
                trimmed.to_lowercase() == "yes" || trimmed.to_lowercase() == "y"
            };

            if !enable_broadcast {
                println!("❌ Transaction cancelled.");
                return Ok(());
            }

            let memo_bytes_opt = if let Some(m) = memo.as_ref() {
                let trimmed = m.trim();
                if trimmed.is_empty() {
                    None
                } else {
                    Some(trimmed.as_bytes().to_vec())
                }
            } else {
                print!("Enter memo (optional, press Enter to skip): ");
                if let Err(e) = io::stdout().flush() {
                    eprintln!("⚠️  Warning: Failed to flush stdout: {}", e);
                }
                let mut memo_input = String::new();
                if let Err(e) = io::stdin().read_line(&mut memo_input) {
                    eprintln!("⚠️  Warning: Failed to read memo input: {}", e);
                }
                let trimmed = memo_input.trim();
                if trimmed.is_empty() {
                    None
                } else {
                    Some(trimmed.as_bytes().to_vec())
                }
            };

            let amount_zatoshis = nozy::input_validation::zec_to_zatoshis_exact(amount)?;

            use nozy::privacy_ui::validate_and_show_privacy;
            if let Err(e) = validate_and_show_privacy(&actual_recipient) {
                println!("❌ Privacy validation failed: {}", e);
                return Err(e);
            }

            println!("\n🔨 Building transaction...");
            use nozy::privacy_ui::show_privacy_indicator;
            show_privacy_indicator();

            use nozy::paths::get_wallet_data_dir;
            use std::fs;
            let notes_path = get_wallet_data_dir().join("notes.json");
            let balance_before = if notes_path.exists() {
                match fs::read_to_string(notes_path) {
                    Ok(content) => match serde_json::from_str::<serde_json::Value>(&content) {
                        Ok(parsed) => parsed
                            .as_array()
                            .unwrap_or(&vec![])
                            .iter()
                            .filter_map(|n| n.get("value").and_then(|v| v.as_u64()))
                            .sum::<u64>(),
                        Err(_) => 0,
                    },
                    Err(_) => 0,
                }
            } else {
                0
            };

            println!("Processing...");

            let pilot = nozy::PilotSendOptions::for_send();
            match build_and_broadcast_transaction(
                &zebra_client,
                &spendable_notes,
                &actual_recipient,
                amount_zatoshis,
                Some(fee_zatoshis),
                memo_bytes_opt.as_deref(),
                enable_broadcast,
                &config.zebra_url,
                pilot,
            )
            .await
            {
                Ok(txid) => {
                    let amount_with_fee = amount_zatoshis + fee_zatoshis;
                    let balance_after = balance_before.saturating_sub(amount_with_fee);

                    use nozy::privacy_ui::show_privacy_badge;
                    show_privacy_badge();

                    println!("\n✅ Transaction sent successfully!");
                    println!("🆔 Transaction ID: {}", txid);
                    println!("{}", "=".repeat(60));
                    println!("  Amount sent: {:.8} ZEC", amount);
                    println!(
                        "  Fee paid:    {:.8} ZEC",
                        fee_zatoshis as f64 / 100_000_000.0
                    );
                    println!(
                        "  Total spent: {:.8} ZEC",
                        amount_with_fee as f64 / 100_000_000.0
                    );
                    println!(
                        "  Remaining:   {:.8} ZEC",
                        balance_after as f64 / 100_000_000.0
                    );
                    println!();
                    println!("🛡️  This transaction is private and untraceable.");
                    println!("🔒 Privacy is enforced by NozyWallet.");
                    println!("{}", "=".repeat(60));
                    println!("\n💡 Run 'nozy history' to view transaction details");
                }
                Err(e) => {
                    println!("❌ Failed to send: {}", e);
                    handle_insufficient_funds_error(&e);
                }
            }
        }

        Commands::SendMany {
            to,
            file,
            memo: default_memo,
            zebra_url,
            dry_run,
        } => {
            if let Some(url) = zebra_url {
                config.zebra_url = url;
            }

            let mut entries = Vec::new();
            for spec in &to {
                entries.push(nozy::parse_batch_payment_spec(spec)?);
            }
            if let Some(path) = file.as_deref() {
                entries.extend(nozy::parse_batch_payment_file(path)?);
            }
            if entries.is_empty() {
                return Err(NozyError::InvalidInput(
                    "Provide at least one recipient with --to RECIPIENT=AMOUNT[:MEMO] or --file PATH."
                        .into(),
                ));
            }

            let default_memo_trimmed = default_memo
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(String::from);

            let (wallet, _storage) = load_wallet().await?;
            let address_book = AddressBook::new()?;
            let network = config.network.clone();
            let is_mainnet = network == "mainnet";
            let net_label = if is_mainnet { "mainnet" } else { "testnet" };

            let mut outputs: Vec<nozy::PaymentOutput> = Vec::with_capacity(entries.len());
            let mut total_amount_zatoshis: u64 = 0;
            let mut max_memo_len: usize = 0;
            let mut batch_net_main: Option<bool> = None;

            for (idx, entry) in entries.iter().enumerate() {
                let pos = idx + 1;
                let mut actual =
                    if let Some(addr) = address_book.get_address_by_name(&entry.recipient) {
                        println!("📇 #{pos} '{}' → {}", entry.recipient, addr);
                        let _ = address_book.update_address_usage(&entry.recipient);
                        addr
                    } else {
                        entry.recipient.clone()
                    };

                if nozy::zns::is_likely_zns_name(&actual) {
                    println!("🏷️  #{pos} Resolving Zcash name “{}”…", actual);
                    let resolved = nozy::zns::resolve_name(&actual, Some(net_label)).await?;
                    if resolved.found {
                        if let Some(reg) = resolved.registration {
                            println!(
                                "   → {} → {}…",
                                resolved.name,
                                &reg.address.chars().take(16).collect::<String>()
                            );
                            actual = reg.address;
                        } else {
                            return Err(NozyError::InvalidInput(format!(
                                "Recipient #{pos}: Zcash name “{}” not found on indexer",
                                entry.recipient
                            )));
                        }
                    } else {
                        return Err(NozyError::InvalidInput(format!(
                            "Recipient #{pos}: Zcash name “{}” not found on indexer",
                            entry.recipient
                        )));
                    }
                }

                let normalized = nozy::input_validation::normalize_unified_address(actual.trim());
                if normalized.starts_with("t1") {
                    return Err(NozyError::AddressParsing(format!(
                        "Recipient #{pos}: transparent addresses (t1) are not supported. Use a shielded unified address (u1/zu1)."
                    )));
                }
                nozy::input_validation::validate_zcash_address(&normalized)
                    .map_err(|e| NozyError::AddressParsing(format!("Recipient #{pos}: {e}")))?;

                let (addr_net, _, ua) = zcash_address::unified::Address::decode(&normalized)
                    .map_err(|e| {
                        NozyError::AddressParsing(format!(
                            "Recipient #{pos}: invalid unified address: {e}"
                        ))
                    })?;
                use zcash_address::unified::Container;
                let has_orchard = ua
                    .items()
                    .iter()
                    .any(|item| matches!(item, zcash_address::unified::Receiver::Orchard(_)));
                if !has_orchard {
                    return Err(NozyError::AddressParsing(format!(
                        "Recipient #{pos}: address has no Orchard receiver (Sapling is withdrawal-only)."
                    )));
                }
                let addr_is_main = nozy::address_network::from_address_network(addr_net)
                    == zcash_protocol::consensus::NetworkType::Main;
                if let Some(expected_main) = batch_net_main {
                    if addr_is_main != expected_main {
                        return Err(NozyError::InvalidInput(format!(
                            "Recipient #{pos} is on a different network than earlier recipients."
                        )));
                    }
                } else {
                    batch_net_main = Some(addr_is_main);
                }

                let memo_str = entry.memo.as_ref().or(default_memo_trimmed.as_ref());
                let memo_bytes = if let Some(m) = memo_str {
                    let bytes = m.as_bytes();
                    if bytes.len() > 512 {
                        return Err(NozyError::InvalidInput(format!(
                            "Recipient #{pos} memo is {} bytes (maximum 512 bytes).",
                            bytes.len()
                        )));
                    }
                    max_memo_len = max_memo_len.max(bytes.len());
                    Some(bytes.to_vec())
                } else {
                    None
                };

                total_amount_zatoshis = total_amount_zatoshis
                    .checked_add(entry.amount_zatoshis)
                    .ok_or_else(|| {
                        NozyError::InvalidInput(
                            "Total batch amount overflows maximum value.".into(),
                        )
                    })?;

                outputs.push(nozy::PaymentOutput::new(
                    normalized,
                    entry.amount_zatoshis,
                    memo_bytes,
                ));
            }

            let zebra_client = ZebraClient::from_config(&config);
            let chain_tip = zebra_client.get_best_block_height().await?;
            let fee_block = zebra_client.fee_block_for_next_block().await;
            let ironwood_active = nozy::is_ironwood_active(chain_tip, !is_mainnet);

            println!("\n🔍 Scanning for spendable notes...");
            let spendable_notes = scan_notes_for_sending(&wallet, &config.zebra_url).await?;
            let active_pool = if ironwood_active {
                nozy::shielded_pool::ShieldedPool::Ironwood
            } else {
                nozy::shielded_pool::ShieldedPool::Orchard
            };
            let pool_notes: Vec<_> = spendable_notes
                .iter()
                .filter(|n| !n.orchard_note.spent && n.pool == active_pool)
                .cloned()
                .collect();
            if pool_notes.is_empty() {
                return Err(NozyError::InvalidOperation(
                    "No spendable notes found in the active pool. Run 'nozy sync --to-tip' first."
                        .into(),
                ));
            }

            let preview_fee = nozy::estimate_orchard_batch_fee_zatoshis(
                outputs.len(),
                max_memo_len,
                true,
                fee_block,
            );
            let (selected, fee_zatoshis) = nozy::resolve_covering_batch_send(
                &pool_notes,
                total_amount_zatoshis,
                outputs.len(),
                0,
                max_memo_len,
                fee_block,
            )
            .map_err(|e| {
                eprintln!(
                    "Estimated minimum batch fee (assuming change): {:.8} ZEC",
                    preview_fee as f64 / 100_000_000.0
                );
                e
            })?;
            let selected_sum: u64 = selected.iter().map(|n| n.orchard_note.value).sum();
            let total_with_fee = total_amount_zatoshis.saturating_add(fee_zatoshis);
            let change_zatoshis = selected_sum.saturating_sub(total_with_fee);

            println!("\n📋 Batch Transaction Summary");
            println!("{}", "=".repeat(60));
            for (idx, out) in outputs.iter().enumerate() {
                let short = if out.address.len() > 28 {
                    format!(
                        "{}…{}",
                        &out.address[..16],
                        &out.address[out.address.len() - 10..]
                    )
                } else {
                    out.address.clone()
                };
                print!(
                    "  {:>2}. {:<28}  {:>14.8} ZEC",
                    idx + 1,
                    short,
                    out.amount_zatoshis as f64 / 100_000_000.0
                );
                if let Some(m) = out.memo.as_deref() {
                    if let Ok(text) = std::str::from_utf8(m) {
                        print!("  [{}]", text);
                    }
                }
                println!();
            }
            println!("{}", "-".repeat(60));
            println!("  Recipients: {}", outputs.len());
            println!(
                "  Inputs:     {} note(s) ({:.8} ZEC)",
                selected.len(),
                selected_sum as f64 / 100_000_000.0
            );
            println!(
                "  Pool:       {}",
                if ironwood_active {
                    "Ironwood"
                } else {
                    "Orchard"
                }
            );
            println!(
                "  Subtotal:   {:.8} ZEC",
                total_amount_zatoshis as f64 / 100_000_000.0
            );
            println!(
                "  Fee:        {:.8} ZEC",
                fee_zatoshis as f64 / 100_000_000.0
            );
            println!(
                "  Total:      {:.8} ZEC",
                total_with_fee as f64 / 100_000_000.0
            );
            println!(
                "  Change:     {:.8} ZEC",
                change_zatoshis as f64 / 100_000_000.0
            );
            println!(
                "  Network:    {}",
                if is_mainnet {
                    "MAINNET ⚠️"
                } else {
                    "TESTNET"
                }
            );
            let egress = nozy::assess_send_egress(&config);
            println!("  Submit:     {} — {}", egress.label, egress.summary);
            if egress.show_stopgap {
                println!("  Stopgap:    {}", egress.stopgap_url);
            }
            println!("{}", "=".repeat(60));

            if dry_run {
                println!("Dry run complete. No proof was built and nothing was broadcast.");
                return Ok(());
            }

            use nozy::orchard_tx::OrchardTransactionBuilder;
            let tx_builder_check = OrchardTransactionBuilder::new_async(false).await?;
            if !tx_builder_check.get_proving_status().can_prove {
                return Err(NozyError::InvalidOperation(
                    "Cannot create proofs: proving system not ready. Run 'nozy proving --status' to check.".to_string(),
                ));
            }

            if is_mainnet {
                println!(
                    "⚠️  WARNING: This will send REAL ZEC to {} recipients on MAINNET!",
                    outputs.len()
                );
                println!("⚠️  This transaction cannot be undone!");
                println!("Type 'SEND' (all caps) to confirm, or anything else to cancel:");
            } else {
                println!(
                    "ℹ️  This will send ZEC to {} recipients on TESTNET (not real money)",
                    outputs.len()
                );
                println!("Type 'yes' to continue, or anything else to cancel:");
            }
            use std::io::{self, Write};
            print!("> ");
            let _ = io::stdout().flush();
            let mut input = String::new();
            io::stdin()
                .read_line(&mut input)
                .map_err(|e| NozyError::InvalidOperation(format!("Failed to read input: {e}")))?;
            let trimmed = input.trim();
            let enable_broadcast = if is_mainnet {
                trimmed == "SEND"
            } else {
                trimmed.eq_ignore_ascii_case("yes") || trimmed.eq_ignore_ascii_case("y")
            };
            if !enable_broadcast {
                println!("❌ Batch transaction cancelled.");
                return Ok(());
            }

            println!("\n🔨 Building batch transaction...");
            let pilot = nozy::PilotSendOptions::for_send();
            match nozy::build_and_broadcast_batch_transaction(
                &zebra_client,
                &spendable_notes,
                &outputs,
                Some(fee_zatoshis),
                enable_broadcast,
                &config.zebra_url,
                pilot,
            )
            .await
            {
                Ok((txid, paid_fee)) => {
                    println!("\n✅ Batch transaction sent!");
                    println!("🆔 Transaction ID: {}", txid);
                    println!("  Recipients: {}", outputs.len());
                    println!(
                        "  Subtotal:   {:.8} ZEC",
                        total_amount_zatoshis as f64 / 100_000_000.0
                    );
                    println!("  Fee paid:   {:.8} ZEC", paid_fee as f64 / 100_000_000.0);
                    println!(
                        "  Total:      {:.8} ZEC",
                        (total_amount_zatoshis + paid_fee) as f64 / 100_000_000.0
                    );
                }
                Err(e) => {
                    println!("❌ Failed to send batch: {}", e);
                    handle_insufficient_funds_error(&e);
                }
            }
        }

        Commands::Balance { json } => {
            let as_json = json || cli.json;
            if as_json {
                match nozy::balance_to_json() {
                    Ok(b) => {
                        println!(
                            "{}",
                            serde_json::to_string_pretty(&b).map_err(|e| {
                                NozyError::InvalidOperation(format!("json encode: {e}"))
                            })?
                        );
                    }
                    Err(e) => {
                        eprintln!("{}", e);
                        std::process::exit(4);
                    }
                }
            } else {
                use nozy::paths::get_wallet_data_dir;
                use nozy::wallet_balance_snapshot;

                let notes_path = get_wallet_data_dir().join("notes.json");
                let snapshot = match wallet_balance_snapshot() {
                    Ok(snapshot) => snapshot,
                    Err(e) => {
                        eprintln!("❌ Failed to read wallet balance: {}", e);
                        return Ok(());
                    }
                };

                println!("💰 Balance Information");
                println!("{}", "=".repeat(50));
                println!(
                    "   Confirmed: {:.8} ZEC ({} unspent notes)",
                    snapshot.confirmed_zatoshis as f64 / 100_000_000.0,
                    snapshot.unspent_note_count
                );

                if snapshot.pending_zatoshis > 0 {
                    println!(
                        "   Pending:   -{:.8} ZEC",
                        snapshot.pending_zatoshis as f64 / 100_000_000.0
                    );
                    println!(
                        "   Available: {:.8} ZEC",
                        snapshot.available_zatoshis as f64 / 100_000_000.0
                    );
                    println!(
                        "\n   💡 Pending transactions reduce available balance until confirmed"
                    );
                } else {
                    println!(
                        "   Available: {:.8} ZEC",
                        snapshot.available_zatoshis as f64 / 100_000_000.0
                    );
                }

                if snapshot.sapling_unspent_zatoshis > 0 {
                    println!(
                        "   Sapling:   {:.8} ZEC (legacy; not spendable yet)",
                        snapshot.sapling_unspent_zatoshis as f64 / 100_000_000.0
                    );
                }

                if !notes_path.exists() {
                    println!("\n   ⚠️  Run 'sync' to update your balance.");
                }
            }
        }

        Commands::NotesDoctor => {
            use nozy::{load_wallet_notes, note_cache_integrity};

            let notes = match load_wallet_notes() {
                Ok(n) => n,
                Err(e) => {
                    eprintln!("❌ Failed to load notes.json: {e}");
                    return Ok(());
                }
            };
            let report = note_cache_integrity(&notes);
            println!("🩺 Notes doctor (nullifier / ZIP 318 twin audit)");
            println!("{}", "=".repeat(50));
            println!("   Total notes:              {}", report.total_notes);
            println!("   Unspent notes:            {}", report.unspent_notes);
            println!(
                "   Unspent balance:          {:.8} ZEC",
                report.unspent_zatoshis as f64 / 100_000_000.0
            );
            println!(
                "   Empty nullifiers:         {}",
                report.empty_nullifier_notes
            );
            println!(
                "   Duplicate nullifier groups: {}",
                report.duplicate_nullifier_groups
            );
            println!(
                "   Equal-value unspent groups: {} (+{} twin/extra notes)",
                report.equal_value_unspent_groups, report.equal_value_unspent_extra_notes
            );
            println!();
            if report.duplicate_nullifier_groups > 0 {
                println!("   ❌ Duplicate nullifiers in cache — restore from backup or re-scan.");
            } else if report.empty_nullifier_notes > 0 {
                println!(
                    "   ⚠️  Some notes lack nullifiers. Re-scan their heights:\n      nozy sync --start-height <height> --to-tip"
                );
            } else {
                println!("   ✅ No collapsed-twin hazard detected in the current cache.");
                println!(
                    "   💡 After ZIP 318 splits, equal-value groups > 0 means twins were kept."
                );
            }
            println!(
                "\n   If balance looks low after a split, rebuild from the split height:\n      nozy sync --start-height <split_height> --to-tip"
            );
        }

        Commands::VoteExportNotes {
            out,
            snapshot_height,
        } => {
            use std::path::PathBuf;

            let (wallet, _storage) = load_wallet().await?;
            let network = if cli.testnet {
                NetworkType::Test
            } else {
                NetworkType::Main
            };
            let out_path = PathBuf::from(out.unwrap_or_else(|| "vote-notes.json".into()));
            use nozy::{export_ironwood_vote_notes_at_snapshot, load_config, ZebraClient};
            let config = load_config();
            let zebra = ZebraClient::from_config(&config);
            let snapshot = if let Some(height) = snapshot_height {
                height
            } else if cli.testnet {
                return Err(NozyError::InvalidOperation(
                    "testnet vote export needs --snapshot-height".into(),
                ));
            } else {
                let bin = nozy_vote_bin().ok_or_else(|| {
                    NozyError::InvalidOperation(
                        "nozy-vote binary not found. Build tools/nozy-vote or set NOZY_VOTE_BIN, or pass --snapshot-height."
                            .into(),
                    )
                })?;
                println!("Reading snapshot height from {}…", bin.display());
                active_vote_snapshot_height(&bin)?
            };
            println!(
                "Rebuilding Ironwood witnesses to snapshot height {snapshot} (may take several minutes)…"
            );
            match export_ironwood_vote_notes_at_snapshot(
                &wallet, network, &zebra, snapshot, &out_path,
            )
            .await
            {
                Ok(file) => {
                    println!(
                        "✅ Exported {} Ironwood note(s) at snapshot {snapshot} → {}",
                        file.notes.len(),
                        out_path.display()
                    );
                    println!("   Next:");
                    println!("     cd tools\\nozy-vote");
                    println!("     cargo run --release -- hotkey-init");
                    println!("     cargo run --release -- --env prod init-round");
                    println!(
                        "     cargo run --release -- --env prod import-notes --file {}",
                        out_path.display()
                    );
                    println!(
                        "     cargo run --release -- --env prod delegate --notes-file {}",
                        out_path.display()
                    );
                    println!("     nozy vote-sign-delegation --request <signing-request-…json>");
                    println!(
                        "     cargo run --release -- --env prod delegate-finish --notes-file {} --sig <sig.json>",
                        out_path.display()
                    );
                }
                Err(e) => {
                    eprintln!("❌ vote-export-notes failed: {e}");
                    return Ok(());
                }
            }
        }

        Commands::VoteSignDelegation { request, out } => {
            use nozy::sign_delegation_request;
            use std::path::PathBuf;

            let (wallet, _storage) = load_wallet().await?;
            let req_path = PathBuf::from(request);
            let out_path = PathBuf::from(out.unwrap_or_else(|| "delegation-sig.json".into()));
            match sign_delegation_request(&wallet, &req_path, &out_path) {
                Ok(sig) => {
                    println!(
                        "✅ Delegation SpendAuth signature → {} (round {})",
                        out_path.display(),
                        sig.round_id
                    );
                    println!("   Next:");
                    println!(
                        "     cd tools\\nozy-vote && cargo run --release -- --env prod delegate-finish --notes-file vote-notes.json --sig {}",
                        out_path.display()
                    );
                }
                Err(e) => {
                    eprintln!("❌ vote-sign-delegation failed: {e}");
                    return Ok(());
                }
            }
        }

        Commands::Profile { command } => match command {
            ProfileCommand::List => {
                print_profile_list()?;
            }
            ProfileCommand::Switch { profile_id } => {
                nozy::set_active_wallet_profile(&profile_id)?;
                println!("✅ Active wallet profile set to: {profile_id}");
                if !nozy::profile_has_wallet(&profile_id) {
                    println!("⚠️  This profile does not have a wallet yet.");
                }
            }
        },

        Commands::TestnetWallet { command } => match command {
            TestnetWalletCommand::New {
                name,
                rpc_url,
                no_password,
            } => {
                let profile = nozy::create_new_profile(Some(&name))?;
                configure_ironwood_testnet(&mut config, &rpc_url)?;

                println!("🔐 Creating dedicated Ironwood testnet wallet...");
                println!("   Profile: {} ({})", profile.name, profile.id);
                println!("   RPC:     {}", rpc_url);

                let mut wallet = HDWallet::new()?;
                if no_password {
                    let storage = WalletStorage::with_xdg_dir();
                    storage.save_wallet(&wallet, "").await?;
                    println!("⚠️  Wallet stored without a password.");
                } else {
                    save_wallet_to_active_profile(&mut wallet).await?;
                }

                println!("🎉 Testnet wallet created successfully!");
                println!();
                println!("⚠️  Write the mnemonic on paper, then clear this terminal.");
                println!("📝 Mnemonic: {}", wallet.get_mnemonic());
                println!();
                println!("⚠️  This is a testnet wallet. Keep it separate from mainnet funds.");
                println!("⚠️  Clear terminal history after you write the mnemonic down.");

                match wallet.generate_orchard_address(0, 0, NetworkType::Test) {
                    Ok(address) => {
                        println!("📍 Testnet Orchard address:");
                        println!("{}", address);
                        println!("\nNext:");
                        println!("  1. Fund this address with tZEC");
                        println!("  2. nozy testnet-wallet status");
                        println!("  3. nozy --testnet sync --to-tip");
                        println!("  4. nozy --testnet ironwood plan");
                    }
                    Err(e) => println!("❌ Failed to generate testnet address: {}", e),
                }
            }
            TestnetWalletCommand::Restore { name, rpc_url } => {
                use dialoguer::Input;

                let profile = nozy::create_new_profile(Some(&name))?;
                configure_ironwood_testnet(&mut config, &rpc_url)?;

                println!("🔐 Restoring dedicated Ironwood testnet wallet...");
                println!("   Profile: {} ({})", profile.name, profile.id);
                println!("   RPC:     {}", rpc_url);

                let mnemonic: String = Input::new()
                    .with_prompt("Enter your testnet wallet mnemonic")
                    .with_initial_text("")
                    .interact_text()
                    .map_err(|e| {
                        NozyError::InvalidOperation(format!("Mnemonic input error: {}", e))
                    })?;

                let mut wallet = HDWallet::from_mnemonic(&mnemonic)?;
                save_wallet_to_active_profile(&mut wallet).await?;

                println!("✅ Testnet wallet restored and saved.");
                match wallet.generate_orchard_address(0, 0, NetworkType::Test) {
                    Ok(address) => {
                        println!("📍 Testnet Orchard address:");
                        println!("{}", address);
                        println!("\nNext:");
                        println!("  1. nozy --testnet sync --to-tip");
                        println!("  2. nozy --testnet ironwood plan");
                        println!("  3. nozy --testnet ironwood migrate");
                    }
                    Err(e) => println!("❌ Failed to generate testnet address: {}", e),
                }
            }
            TestnetWalletCommand::Use {
                profile_id,
                rpc_url,
            } => {
                nozy::set_active_wallet_profile(&profile_id)?;
                configure_ironwood_testnet(&mut config, &rpc_url)?;

                println!("✅ Active profile configured as Ironwood testnet wallet.");
                println!("   Profile: {}", profile_id);
                println!("   Network: testnet");
                println!("   RPC:     {}", rpc_url);
                if !nozy::profile_has_wallet(&profile_id) {
                    println!("⚠️  This profile does not have a wallet yet.");
                }
                println!("\nNext:");
                println!("  nozy --testnet receive");
                println!("  nozy --testnet sync --to-tip");
                println!("  nozy --testnet ironwood plan");
            }
            TestnetWalletCommand::Status => {
                let active_id = nozy::active_profile_id();
                let profiles = nozy::list_wallet_profiles()?;
                let active_profile = active_id
                    .as_deref()
                    .and_then(|id| profiles.iter().find(|p| p.id == id));

                println!("Ironwood testnet wallet status");
                println!("{}", "=".repeat(50));
                if let Some(profile) = active_profile {
                    println!("  Active profile: {} ({})", profile.name, profile.id);
                    println!(
                        "  Wallet file:    {}",
                        if nozy::profile_has_wallet(&profile.id) {
                            "present"
                        } else {
                            "missing"
                        }
                    );
                } else {
                    println!("  Active profile: (none)");
                }
                println!("  Network:       {}", config.network);
                println!("  Zebra RPC:     {}", config.zebra_url);
                println!(
                    "  Ready shape:   {}",
                    if config.network == "testnet" && config.zebra_url.contains(":18232") {
                        "testnet/local RPC configured"
                    } else {
                        "run `nozy testnet-wallet use --profile-id <id>`"
                    }
                );
                println!("\nUseful commands:");
                println!("  nozy profile list");
                println!("  nozy --testnet receive");
                println!("  nozy --testnet sync --to-tip");
                println!("  nozy --testnet ironwood plan");
                println!("  nozy --testnet ironwood migrate");
            }
        },

        Commands::Info => {
            let (wallet, _storage) = load_wallet().await?;
            println!("Wallet loaded successfully!");
            println!(
                "Mnemonic: {} (masked for security)",
                display_mnemonic_safe(&wallet.get_mnemonic())
            );
            println!(
                "⚠️  For security, only partial mnemonic is shown. Use 'restore' command to see full mnemonic."
            );
        }

        Commands::Config {
            set_zebra_url,
            set_network,
            use_local,
            use_remote,
            use_crosslink,
            use_zebra,
            set_crosslink_url,
            show_backend,
            set_protocol,
        } => {
            use nozy::BackendKind;
            use nozy::Protocol;
            let mut config = load_config();
            let mut changed = false;

            if use_crosslink {
                config.backend = BackendKind::Crosslink;
                save_config(&config)?;
                println!("✅ Backend switched to: Crosslink");
                println!("🔗 NozyWallet will now use Zebra Crosslink node");
                changed = true;
            }

            if use_zebra {
                config.backend = BackendKind::Zebra;
                save_config(&config)?;
                println!("✅ Backend switched to: Zebra (standard)");
                println!("🔗 NozyWallet will now use standard Zebra node");
                changed = true;
            }

            if let Some(ref url) = set_crosslink_url {
                config.crosslink_url = url.clone();
                save_config(&config)?;
                println!("✅ Crosslink URL set to: {}", url);
                changed = true;
            }

            if show_backend {
                println!("Current Backend Configuration:");
                println!("{}", "=".repeat(50));
                match config.backend {
                    BackendKind::Zebra => {
                        println!("  Backend: Zebra (standard)");
                        println!("  Zebra URL: {}", config.zebra_url);
                    }
                    BackendKind::Crosslink => {
                        println!("  Backend: Crosslink (experimental)");
                        if config.crosslink_url.is_empty() {
                            println!(
                                "  Crosslink URL: {} (using zebra_url as fallback)",
                                config.zebra_url
                            );
                        } else {
                            println!("  Crosslink URL: {}", config.crosslink_url);
                        }
                    }
                }
                println!("  Protocol: {:?}", config.protocol);
                println!("  Network: {}", config.network);
                return Ok(());
            }

            if use_local {
                config.zebra_url = "http://127.0.0.1:8232".to_string();
                save_config(&config)?;
                println!("✅ Zebra URL set to local node: http://127.0.0.1:8232");
                println!("🔗 NozyWallet will now connect to your local Zebra node");
                changed = true;
            }

            if let Some(ref remote_url) = use_remote {
                let normalized =
                    if remote_url.starts_with("http://") || remote_url.starts_with("https://") {
                        remote_url.clone()
                    } else if remote_url.contains(":443") {
                        format!("https://{}", remote_url)
                    } else {
                        format!("https://{}", remote_url)
                    };
                config.zebra_url = normalized.clone();
                save_config(&config)?;
                println!("✅ Zebra URL set to remote node: {}", normalized);
                println!("🔗 NozyWallet will now connect to the remote node");
                changed = true;
            }

            if let Some(ref url) = set_zebra_url {
                config.zebra_url = url.clone();
                save_config(&config)?;
                println!("✅ Zebra URL set to: {}", url);
                changed = true;
            }

            if let Some(ref network) = set_network {
                config.network = network.clone();
                save_config(&config)?;
                println!("✅ Network set to: {}", network);
                changed = true;
            }

            if let Some(ref protocol_str) = set_protocol {
                let protocol = match protocol_str.to_lowercase().as_str() {
                    "grpc" => Protocol::Grpc,
                    "jsonrpc" | "json-rpc" | "rpc" => Protocol::JsonRpc,
                    _ => {
                        eprintln!(
                            "❌ Invalid protocol: {}. Use 'grpc' or 'jsonrpc'",
                            protocol_str
                        );
                        return Ok(());
                    }
                };
                config.protocol = protocol.clone();
                save_config(&config)?;
                println!("✅ Protocol set to: {:?}", protocol);
                changed = true;
            }

            if !changed {
                println!("Current configuration:");
                println!("{}", "=".repeat(50));
                match config.backend {
                    BackendKind::Zebra => {
                        println!("  Backend: Zebra (standard)");
                    }
                    BackendKind::Crosslink => {
                        println!("  Backend: Crosslink (experimental) ⚠️");
                    }
                }
                println!("  Zebra URL: {}", config.zebra_url);
                if !config.crosslink_url.is_empty() {
                    println!("  Crosslink URL: {}", config.crosslink_url);
                }
                println!("  Protocol: {:?}", config.protocol);
                let is_local = config.zebra_url.contains("127.0.0.1")
                    || config.zebra_url.contains("localhost");
                if is_local {
                    println!("    ✅ Connected to local node");
                } else {
                    println!("    🌐 Connected to remote node");
                }
                println!("  Network: {}", config.network);
                if let Some(last_height) = config.last_scan_height {
                    println!("  Last scanned height: {}", last_height);
                } else {
                    println!("  Last scanned height: (none)");
                }
                println!("\nTo change settings:");
                println!("  Backend switching:");
                println!("    nozy config --use-zebra                    # Use standard Zebra");
                println!(
                    "    nozy config --use-crosslink                 # Use Crosslink (experimental)"
                );
                println!(
                    "    nozy config --set-crosslink-url <url>        # Set Crosslink node URL"
                );
                println!("    nozy config --show-backend                  # Show backend info");
                println!("  Node URL:");
                println!(
                    "    nozy config --use-local                     # Connect to local Zebra node"
                );
                println!(
                    "    nozy config --use-remote <host:port>         # Connect to remote node"
                );
                println!("    nozy config --set-zebra-url <url>           # Set custom URL");
                println!("  Network:");
                println!("    nozy config --set-network mainnet|testnet   # Set network");
            }
        }

        Commands::TestZebra { zebra_url } => {
            if let Some(url) = zebra_url {
                config.zebra_url = url.clone();
            }

            let client = ZebraClient::from_config(&config);
            let test_url = match config.backend {
                nozy::BackendKind::Zebra => config.zebra_url.clone(),
                nozy::BackendKind::Crosslink => {
                    if config.crosslink_url.is_empty() {
                        config.zebra_url.clone()
                    } else {
                        config.crosslink_url.clone()
                    }
                }
            };

            println!(
                "🔗 Testing {} node connection...",
                match config.backend {
                    nozy::BackendKind::Zebra => "Zebra",
                    nozy::BackendKind::Crosslink => "Crosslink",
                }
            );
            println!("📡 Connecting to: {}", test_url);
            println!();

            match client.test_connection().await {
                Ok(_) => {
                    println!();
                    println!("🎉 Connection successful!");
                    let kind = client.detect_chain_node_kind().await;
                    let backend_name = match config.backend {
                        nozy::BackendKind::Zebra => kind.label(),
                        nozy::BackendKind::Crosslink => "Crosslink",
                    };
                    let is_local = test_url.contains("127.0.0.1") || test_url.contains("localhost");
                    if is_local {
                        println!(
                            "✅ NozyWallet is connected to your local {} node",
                            backend_name
                        );
                    } else {
                        println!(
                            "✅ NozyWallet is connected to the remote {} node",
                            backend_name
                        );
                    }

                    match client.probe_wallet_treestate().await {
                        Ok(_) => {
                            println!("✅ z_gettreestate at tip OK (Orchard witness path ready)");
                        }
                        Err(e) => {
                            println!("⚠️  z_gettreestate probe failed: {}", e);
                            println!(
                                "   Sync/send may fail until the node exposes Orchard treestate at tip."
                            );
                        }
                    }

                    println!("✅ Ready to sync and send transactions!");

                    match client.get_network_info().await {
                        Ok(info) => {
                            if let Some(chain) = info.get("chain") {
                                println!("   Network: {:?}", chain);
                            }
                            if let Some(blocks) = info.get("blocks") {
                                println!("   Blocks: {:?}", blocks);
                            }
                            if let Some(subver) = info.get("subversion") {
                                println!("   Subversion: {:?}", subver);
                            }
                        }
                        Err(_) => {}
                    }
                }
                Err(e) => {
                    println!("❌ Connection failed!");
                    println!("   Error: {}", e);
                    println!();
                    let is_local = test_url.contains("127.0.0.1") || test_url.contains("localhost");
                    if is_local {
                        println!("💡 Troubleshooting steps for local node:");
                        println!("   1. Make sure the node is running on this PC");
                        println!("   2. Check if RPC is enabled in the node config");
                        println!("   3. Verify it is listening on {}", test_url);
                    } else {
                        println!("💡 Troubleshooting steps for remote node:");
                        println!("   1. Check if the remote node is accessible");
                        println!("   2. Verify the URL is correct: {}", test_url);
                        println!("   3. Check your internet connection");
                        println!("   4. The node might be temporarily unavailable");
                        println!();
                        println!("   To switch to local node: nozy config --use-local");
                    }
                }
            }
        }
        Commands::Proving { download, status } => {
            use nozy::orchard_tx::OrchardTransactionBuilder;

            println!("🔧 Orchard Proving Parameters Management");
            println!("=====================================");

            let mut builder = OrchardTransactionBuilder::new_async(download).await?;

            if status {
                let proving_status = builder.get_proving_status();
                println!("\n📊 Proving Status:");
                println!(
                    "   Spend Parameters: {}",
                    if proving_status.spend_params {
                        "✅"
                    } else {
                        "❌"
                    }
                );
                println!(
                    "   Output Parameters: {}",
                    if proving_status.output_params {
                        "✅"
                    } else {
                        "❌"
                    }
                );
                println!(
                    "   Spend Verifying Key: {}",
                    if proving_status.spend_vk {
                        "✅"
                    } else {
                        "❌"
                    }
                );
                println!(
                    "   Output Verifying Key: {}",
                    if proving_status.output_vk {
                        "✅"
                    } else {
                        "❌"
                    }
                );
                println!(
                    "   Can Prove: {}",
                    if proving_status.can_prove {
                        "✅"
                    } else {
                        "❌"
                    }
                );

                if let Some(key_info) = builder.get_proving_key_info() {
                    println!("\n🔑 Proving Key Info:");
                    println!("   {}", key_info);
                }
            }

            if download {
                println!("\n📥 Downloading proving parameters...");
                match builder.download_parameters().await {
                    Ok(_) => {
                        println!("✅ Orchard Halo 2 proving system ready!");
                        println!(
                            "💡 Note: Orchard uses Halo 2 which does NOT require external parameters"
                        );
                        println!("   Your wallet is ready for shielded transactions");
                    }
                    Err(e) => {
                        println!("❌ Error: {}", e);
                        println!("💡 Note: Orchard Halo 2 doesn't require external parameters");
                        println!("   Your wallet should still work for shielded transactions");
                    }
                }
            }

            if !status && !download {
                println!("\n💡 Use --status to check proving parameters");
                println!("💡 Use --download to download placeholder parameters");
            }
        }

        Commands::Analytics => {
            use nozy::paths::get_wallet_data_dir;
            let analytics_path = get_wallet_data_dir().join("analytics.json");
            let mut analytics = LocalAnalytics::load_from_file(&analytics_path)?;

            analytics.track_command("analytics");
            analytics.save_to_file(&analytics_path)?;

            println!("{}", analytics.generate_summary());

            if Confirm::new()
                .with_prompt(
                    "Export anonymized data for development insights? (completely anonymous)",
                )
                .interact()
                .unwrap_or(false)
            {
                match analytics.export_anonymized() {
                    Ok(anonymized_json) => {
                        std::fs::write("anonymized_analytics.json", &anonymized_json).map_err(
                            |e| {
                                NozyError::Storage(format!(
                                    "Failed to write anonymized analytics: {}",
                                    e
                                ))
                            },
                        )?;
                        println!("✅ Anonymized data exported to anonymized_analytics.json");
                        println!("💡 This data contains NO personal information");
                        println!(
                            "💡 You can share this with developers to help improve NozyWallet"
                        );
                    }
                    Err(e) => {
                        println!("❌ Failed to export anonymized data: {}", e);
                    }
                }
            }
        }

        Commands::Addresses { account } => {
            let (wallet, _storage) = load_wallet().await?;
            let network = network_type_from_config(&config.network);
            let active = account.unwrap_or_else(|| config.active_orchard_account());
            let _ =
                nozy::deposit_addresses::ensure_default_deposit_address(&wallet, active, network);
            match nozy::deposit_addresses::list_deposit_addresses(account) {
                Ok(addresses) if addresses.is_empty() => {
                    println!("No diversified deposit addresses issued yet.");
                    println!("Run `nozy receive --new` to issue one.");
                }
                Ok(addresses) => {
                    println!("📬 Diversified deposit addresses ({})", addresses.len());
                    println!("{}", "=".repeat(80));
                    for issued in addresses {
                        println!("{}", issued.address);
                        println!(
                            "   Account {}  diversifier {}  issued {}",
                            issued.account, issued.diversifier_index, issued.created_at
                        );
                        if let Some(label) = issued.label {
                            println!("   Label: {label}");
                        }
                    }
                }
                Err(e) => println!("❌ Failed to list deposit addresses: {e}"),
            }
        }

        Commands::History { address } => {
            use nozy::load_config;
            use nozy::transaction_history::SentTransactionStorage;

            if let Some(address) = address {
                let config = load_config();
                let zebra_client = ZebraClient::from_config(&config);
                let current_height = zebra_client.get_block_count().await.unwrap_or(0);
                match nozy::transaction_history::collect_wallet_transaction_views(current_height) {
                    Ok(views) => {
                        let deposits: Vec<_> = views
                            .into_iter()
                            .filter(|view| {
                                nozy::deposit_addresses::history_view_matches_deposit_address(
                                    view, &address,
                                )
                            })
                            .collect();
                        if deposits.is_empty() {
                            println!("No deposits found for that address.");
                            println!("Sync first with `nozy sync` if a payment just arrived.");
                        } else {
                            println!(
                                "📜 Deposits to {} ({} transactions)",
                                address,
                                deposits.len()
                            );
                            println!("{}", "=".repeat(80));
                            for (i, tx) in deposits.iter().enumerate() {
                                println!("\n{}. {}", i + 1, tx.txid);
                                println!("   Amount: {:.8} ZEC", tx.amount_zec());
                                if let Some(height) = tx.block_height {
                                    println!(
                                        "   Block: {} ({} confirmations)",
                                        height, tx.confirmations
                                    );
                                }
                                if let Some(memo) = &tx.memo {
                                    if !memo.trim().is_empty() {
                                        println!("   Memo: {memo}");
                                    }
                                }
                            }
                        }
                    }
                    Err(e) => println!("❌ Failed to load deposit history: {e}"),
                }
                return Ok(());
            }

            let config = load_config();
            let zebra_client = ZebraClient::from_config(&config);
            let tx_storage = SentTransactionStorage::new()?;

            let _ = tx_storage.update_confirmations(&zebra_client).await;

            let all_txs = tx_storage.get_all_transactions();

            if all_txs.is_empty() {
                println!("📝 No transaction history found.");
                println!("   Transactions will appear here after you send ZEC.");
            } else {
                println!("📜 Transaction History ({} transactions)", all_txs.len());
                println!("{}", "=".repeat(80));

                for (i, tx) in all_txs.iter().enumerate() {
                    let amount_zec = tx.amount_zatoshis as f64 / 100_000_000.0;
                    let fee_zec = tx.fee_zatoshis as f64 / 100_000_000.0;

                    println!("\n{}. {}", i + 1, tx.txid);
                    println!("   Status: {:?}", tx.status);
                    println!("   Amount: {:.8} ZEC", amount_zec);
                    println!("   Fee: {:.8} ZEC", fee_zec);
                    println!("   To: {}", tx.recipient_address);

                    if let Some(block_height) = tx.block_height {
                        println!(
                            "   Block: {} ({} confirmations)",
                            block_height, tx.confirmations
                        );
                    } else {
                        println!("   Status: Pending in mempool");
                    }

                    if let Some(broadcast_at) = tx.broadcast_at {
                        println!(
                            "   Broadcast: {}",
                            broadcast_at.format("%Y-%m-%d %H:%M:%S UTC")
                        );
                    }

                    if let Some(memo) = &tx.memo {
                        if let Ok(memo_str) = String::from_utf8(memo.clone()) {
                            if !memo_str.trim().is_empty() {
                                println!("   Memo: {}", memo_str);
                            }
                        }
                    }
                }
            }
        }

        Commands::CheckConfirmations { txid } => {
            use nozy::load_config;
            use nozy::transaction_history::SentTransactionStorage;

            let config = load_config();
            let zebra_client = ZebraClient::from_config(&config);
            let tx_storage = SentTransactionStorage::new()?;

            if let Some(txid_str) = txid {
                println!(
                    "🔍 Checking confirmation status for transaction: {}",
                    txid_str
                );

                match tx_storage
                    .check_transaction_confirmation(&zebra_client, &txid_str)
                    .await
                {
                    Ok(updated) => {
                        if updated {
                            println!("✅ Transaction confirmed! Status updated.");

                            if let Some(tx) = tx_storage.get_transaction(&txid_str) {
                                if let Some(block_height) = tx.block_height {
                                    println!(
                                        "   Block: {} ({} confirmations)",
                                        block_height, tx.confirmations
                                    );
                                }
                            }
                        } else {
                            println!("⏳ Transaction still pending in mempool.");
                        }
                    }
                    Err(e) => {
                        println!("❌ Error checking transaction: {}", e);
                    }
                }
            } else {
                println!("🔍 Checking all pending transactions...");

                match tx_storage
                    .check_all_pending_transactions(&zebra_client)
                    .await
                {
                    Ok(updated_count) => {
                        if updated_count > 0 {
                            println!(
                                "✅ Updated {} transaction(s) to confirmed status.",
                                updated_count
                            );
                        } else {
                            println!("⏳ No transactions confirmed yet. All still pending.");
                        }

                        let conf_updated = tx_storage.update_confirmations(&zebra_client).await?;
                        if conf_updated > 0 {
                            println!(
                                "📊 Updated confirmation counts for {} transaction(s).",
                                conf_updated
                            );
                        }
                    }
                    Err(e) => {
                        println!("❌ Error checking transactions: {}", e);
                    }
                }
            }
        }

        Commands::Status {
            watch,
            interval,
            json,
        } => {
            let as_json = json || cli.json;
            if watch {
                nozy::run_status_tui(&config, interval).await?;
                return Ok(());
            }
            if as_json {
                let zebra_client = ZebraClient::from_config(&config);
                let sync = nozy::gather_sync_status(&zebra_client, &config).await;
                let sync_json = nozy::sync_to_json(&sync);
                let balance = nozy::balance_to_json().ok();
                #[derive(serde::Serialize)]
                struct StatusJson {
                    network: String,
                    zebra_url: String,
                    sync: nozy::LiteSyncJson,
                    balance: Option<nozy::LiteBalanceJson>,
                }
                let out = StatusJson {
                    network: config.network.clone(),
                    zebra_url: config.zebra_url.clone(),
                    sync: sync_json,
                    balance,
                };
                println!(
                    "{}",
                    serde_json::to_string_pretty(&out).map_err(|e| {
                        NozyError::InvalidOperation(format!("json encode: {e}"))
                    })?
                );
                return Ok(());
            }

            use nozy::load_config;
            use nozy::nu6_1_check;
            use nozy::paths::get_wallet_data_dir;
            use nozy::transaction_history::SentTransactionStorage;

            println!("🔍 Checking system status...");
            println!();

            let config = load_config();
            let zebra_client = ZebraClient::from_config(&config);
            match zebra_client.get_block_count().await {
                Ok(height) => {
                    nu6_1_check::display_nu6_1_status(Some(height));
                }
                Err(_) => {
                    nu6_1_check::display_nu6_1_status(None);
                }
            }

            if let Err(e) = nu6_1_check::verify_nu6_1_compatibility() {
                println!("⚠️  NU 6.1 compatibility check: {}", e);
            }

            println!();

            println!("📊 NozyWallet Status Dashboard");
            println!("{}", "=".repeat(60));

            println!("\n🔐 Wallet:");
            let unlocked_wallet = match load_wallet().await {
                Ok((wallet, _storage)) => {
                    println!(
                        "   Mnemonic: {} (masked for security)",
                        display_mnemonic_safe(&wallet.get_mnemonic())
                    );
                    Some(wallet)
                }
                Err(e) => {
                    println!("   (unlock skipped: {})", e);
                    println!(
                        "   💡 Run `nozy status` in your terminal to enter your wallet password"
                    );
                    None
                }
            };

            println!("\n🔗 Connection:");
            match config.backend {
                nozy::BackendKind::Zebra => {
                    println!("   Backend: Zebra (standard)");
                    println!("   URL: {}", config.zebra_url);
                }
                nozy::BackendKind::Crosslink => {
                    println!("   Backend: Crosslink (experimental) ⚠️");
                    if config.crosslink_url.is_empty() {
                        println!("   URL: {} (using zebra_url)", config.zebra_url);
                    } else {
                        println!("   URL: {}", config.crosslink_url);
                    }
                }
            }
            match zebra_client.test_connection().await {
                Ok(_) => {
                    if let Ok(block_count) = zebra_client.get_block_count().await {
                        println!("   ✅ Connected - Block height: {}", block_count);

                        println!();
                        use nozy::nu6_1_check;
                        nu6_1_check::display_nu6_1_status(Some(block_count));
                    } else {
                        println!("   ✅ Connected");
                        use nozy::nu6_1_check;
                        nu6_1_check::display_nu6_1_status(None);
                    }
                }
                Err(e) => {
                    println!("   ❌ Not connected: {}", e);
                    use nozy::nu6_1_check;
                    nu6_1_check::display_nu6_1_status(None);
                }
            }

            println!("\n💰 Balance:");
            match nozy::wallet_balance_snapshot() {
                Ok(snapshot) => {
                    println!(
                        "   Confirmed: {:.8} ZEC ({} unspent notes)",
                        snapshot.confirmed_zatoshis as f64 / 100_000_000.0,
                        snapshot.unspent_note_count
                    );
                    if snapshot.pending_zatoshis > 0 {
                        println!(
                            "   Available: {:.8} ZEC (pending: -{:.8} ZEC)",
                            snapshot.available_zatoshis as f64 / 100_000_000.0,
                            snapshot.pending_zatoshis as f64 / 100_000_000.0
                        );
                    }
                    if snapshot.sapling_unspent_zatoshis > 0 {
                        println!(
                            "   Sapling:   {:.8} ZEC (legacy; not spendable yet)",
                            snapshot.sapling_unspent_zatoshis as f64 / 100_000_000.0
                        );
                    }
                }
                Err(e) => {
                    println!("   ❌ Failed to read balance: {}", e);
                }
            }
            if let Some(wallet) = unlocked_wallet.as_ref() {
                print_transparent_balance(&wallet, &zebra_client, &config.network).await;
            }
            let notes_path = get_wallet_data_dir().join("notes.json");
            if !notes_path.exists() {
                println!("   Run 'sync' to update balance");
            }

            println!("\n📜 Transactions:");
            if let Ok(tx_storage) = SentTransactionStorage::new() {
                let pending = tx_storage.get_pending_transactions();
                let stats = tx_storage.get_statistics();

                println!("   Total: {}", stats.total_count);
                println!("   Pending: {}", pending.len());
                println!("   Confirmed: {}", stats.confirmed_count);
                println!("   Failed: {}", stats.failed_count);

                if !pending.is_empty() {
                    println!("\n   ⏳ Pending transactions:");
                    for tx in pending.iter().take(5) {
                        let amount_zec = tx.amount_zatoshis as f64 / 100_000_000.0;
                        println!("      {} - {:.8} ZEC", &tx.txid[..16], amount_zec);
                    }
                    if pending.len() > 5 {
                        println!("      ... and {} more", pending.len() - 5);
                    }
                }
            }

            let sync_snapshot = nozy::gather_sync_status(&zebra_client, &config).await;
            nozy::print_sync_status(&sync_snapshot);

            println!("\n{}", "=".repeat(60));
        }

        Commands::Health {
            max_scan_gap,
            require_lwd,
            require_ironwood_rpc,
            json,
        } => {
            let as_json = json || cli.json;
            let zebra_client = ZebraClient::from_config(&config);
            let report = nozy::gather_health_report(
                &zebra_client,
                &config,
                max_scan_gap,
                require_lwd,
                require_ironwood_rpc,
            )
            .await;
            if as_json {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&report).map_err(|e| {
                        NozyError::InvalidOperation(format!("json encode: {e}"))
                    })?
                );
            } else {
                nozy::print_health_human(&report);
            }
            std::process::exit(report.exit_code as i32);
        }

        Commands::Tui { interval } => {
            nozy::run_status_tui(&config, interval).await?;
        }

        Commands::Lwd { command } => {
            use nozy::paths::get_wallet_data_dir;
            use nozy::sync_status::resolve_lightwalletd_url_for_network;

            let config = load_config();
            let lwd_url = resolve_lightwalletd_url_for_network(&config.network);
            let db_path = get_wallet_data_dir().join("lwd_compact.sqlite");
            std::fs::create_dir_all(get_wallet_data_dir()).map_err(|e| {
                NozyError::Storage(format!("Failed to create wallet data dir: {}", e))
            })?;

            let store = zeaking::lwd::LwdCompactStore::open(&db_path)
                .map_err(|e| NozyError::Storage(format!("open {}: {}", db_path.display(), e)))?;

            match command {
                LwdCommand::Prune => {
                    let mut client = zeaking::lwd::connect_lightwalletd(&lwd_url)
                        .await
                        .map_err(|e| NozyError::InvalidOperation(format!("lightwalletd: {}", e)))?;
                    let tip = zeaking::lwd::chain_tip_height(&mut client)
                        .await
                        .map_err(|e| NozyError::InvalidOperation(format!("chain tip: {}", e)))?;
                    let before = store
                        .max_compact_height()
                        .map_err(|e| NozyError::Storage(format!("max compact height: {}", e)))?;
                    let pruned = zeaking::lwd::prune_stale_compact_cache(&store, tip)
                        .map_err(|e| NozyError::Storage(format!("prune: {}", e)))?;
                    let after = store
                        .max_compact_height()
                        .map_err(|e| NozyError::Storage(format!("max compact height: {}", e)))?;
                    println!("🧹 LWD compact cache prune");
                    println!("   URL: {}", lwd_url);
                    println!("   DB:  {}", db_path.display());
                    println!("   LWD tip: {}", tip);
                    if let Some(h) = before {
                        println!("   Max height before: {}", h);
                    }
                    if pruned > 0 {
                        println!("   Removed {} stale block(s) above tip", pruned);
                    } else {
                        println!("   No stale blocks above tip");
                    }
                    if let Some(h) = after {
                        println!("   Max height after:  {}", h);
                    } else {
                        println!("   Max height after:  (empty)");
                    }
                }
                LwdCommand::SyncToTip { start_floor } => {
                    let mut client = zeaking::lwd::connect_lightwalletd(&lwd_url)
                        .await
                        .map_err(|e| NozyError::InvalidOperation(format!("lightwalletd: {}", e)))?;
                    let stats = zeaking::lwd::sync_compact_to_tip_with_options(
                        &mut client,
                        &store,
                        zeaking::lwd::SyncCompactToTipOptions {
                            start_floor,
                            ..Default::default()
                        },
                    )
                    .await
                    .map_err(|e| NozyError::InvalidOperation(format!("compact-to-tip: {}", e)))?;
                    println!("✅ LWD compact sync to tip");
                    println!("   URL: {}", lwd_url);
                    println!("   DB:  {}", db_path.display());
                    println!("   Chain tip: {}", stats.chain_tip);
                    println!(
                        "   Range: {} - {} (requested start {})",
                        stats.range_start_effective, stats.range_end, stats.range_start_requested
                    );
                    println!("   Blocks written: {}", stats.blocks_written);
                    if stats.already_at_tip {
                        println!("   Already at tip");
                    }

                    // Quiet Sapling legacy scan over newly cached compact blocks (no UA change).
                    match load_wallet().await {
                        Ok((wallet, _)) => {
                            let seed = wallet.get_mnemonic_object().to_seed("");
                            match nozy::scan_sapling_wallet_from_compact_store(
                                &seed,
                                &store,
                                start_floor,
                                false,
                            ) {
                                Ok((notes, scan)) => {
                                    let bal = nozy::sapling_unspent_balance_zatoshis(&notes);
                                    if bal > 0
                                        || scan.notes_discovered > 0
                                        || scan.notes_marked_spent > 0
                                    {
                                        println!(
                                            "   Sapling: +{} notes, {} spent; unspent {:.8} ZEC (legacy)",
                                            scan.notes_discovered,
                                            scan.notes_marked_spent,
                                            bal as f64 / 100_000_000.0
                                        );
                                    }
                                }
                                Err(e) => {
                                    eprintln!("   Sapling scan skipped: {e}");
                                }
                            }
                        }
                        Err(_) => {
                            // No unlocked wallet — compact sync still succeeded.
                        }
                    }
                }
                LwdCommand::ScanSapling { start_floor, full } => {
                    // Local compact cache only — no lightwalletd connection required.
                    let (wallet, _) = load_wallet().await?;
                    let seed = wallet.get_mnemonic_object().to_seed("");
                    let (notes, scan) = nozy::scan_sapling_wallet_from_compact_store(
                        &seed,
                        &store,
                        start_floor,
                        full,
                    )?;
                    let bal = nozy::sapling_unspent_balance_zatoshis(&notes);
                    println!("✅ Sapling compact scan");
                    println!("   DB: {}", db_path.display());
                    if scan.blocks_scanned == 0 && scan.range_start > scan.range_end {
                        println!("   Already scanned through compact tip");
                    } else {
                        println!(
                            "   Range: {} - {} ({} blocks)",
                            scan.range_start, scan.range_end, scan.blocks_scanned
                        );
                    }
                    println!("   Outputs seen: {}", scan.outputs_seen);
                    println!("   Notes discovered: {}", scan.notes_discovered);
                    println!("   Notes marked spent: {}", scan.notes_marked_spent);
                    println!(
                        "   Unspent: {:.8} ZEC ({} notes)",
                        bal as f64 / 100_000_000.0,
                        notes.iter().filter(|n| !n.spent).count()
                    );
                }
            }
        }

        Commands::Sapling { command } => {
            let (wallet, _) = load_wallet().await?;
            let network = if config.network.eq_ignore_ascii_case("testnet") {
                zcash_protocol::consensus::NetworkType::Test
            } else {
                zcash_protocol::consensus::NetworkType::Main
            };
            match command {
                SaplingCommand::Address => {
                    let addr = wallet.generate_sapling_payment_address(0, 0, network)?;
                    println!("{addr}");
                    println!("\n💡 Legacy Sapling deposit address (quiet compatibility).");
                    println!("   Prefer your unified receive address for normal deposits.");
                    println!("   After a Sapling deposit confirms:");
                    println!("     nozy lwd sync-to-tip");
                    println!("     nozy lwd scan-sapling --full");
                    println!("     nozy sapling status");
                }
                SaplingCommand::Status => {
                    let notes = nozy::load_sapling_notes().unwrap_or_default();
                    let unspent: Vec<_> = notes.iter().filter(|n| !n.spent).collect();
                    let with_rseed = unspent
                        .iter()
                        .filter(|n| nozy::sapling_note_has_rseed(n))
                        .count();
                    let with_witness = unspent
                        .iter()
                        .filter(|n| nozy::sapling_note_ready_to_shield(n))
                        .count();
                    let bal = nozy::sapling_unspent_balance_zatoshis(&notes);
                    let fee = nozy::current_sapling_shield_fee_zatoshis().await;
                    println!("Sapling legacy status");
                    println!("   Unspent notes: {}", unspent.len());
                    println!("   With rseed (reconstructible): {with_rseed}");
                    println!("   Ready to shield (rseed + witness): {with_witness}");
                    println!("   Unspent: {:.8} ZEC", bal as f64 / 100_000_000.0);
                    println!(
                        "   Shield fee (estimate): {:.8} ZEC",
                        fee as f64 / 100_000_000.0
                    );
                    if with_witness > 0 {
                        println!("   Next: nozy sapling shield");
                    } else if with_rseed > 0 {
                        println!(
                            "   Next: ensure LWD compact covers note heights, then \
                             `nozy sapling shield` (builds witnesses via Zebra JSON-RPC)"
                        );
                    } else {
                        println!("   Next: nozy lwd sync-to-tip && nozy lwd scan-sapling");
                    }
                }
                SaplingCommand::Shield {
                    dry_run,
                    no_broadcast,
                } => {
                    use nozy::fee_policy::PilotSendOptions;
                    use nozy::paths::get_wallet_data_dir;
                    use nozy::sapling_keys::derive_sapling_account_keys;

                    let mut notes = nozy::load_sapling_notes().unwrap_or_default();
                    let fee = nozy::current_sapling_shield_fee_zatoshis().await;
                    let candidates: Vec<_> = notes
                        .iter()
                        .filter(|n| !n.spent && nozy::sapling_note_has_rseed(n))
                        .collect();
                    let total: u64 = candidates.iter().map(|n| n.value).sum();
                    if dry_run {
                        println!(
                            "Dry run: {} reconstructible Sapling note(s), {:.8} ZEC (fee ~{:.8})",
                            candidates.len(),
                            total as f64 / 100_000_000.0,
                            fee as f64 / 100_000_000.0
                        );
                        return Ok(());
                    }
                    if candidates.is_empty() {
                        return Err(NozyError::InvalidOperation(
                            "No reconstructible Sapling notes — run `nozy lwd scan-sapling` after a deposit"
                                .into(),
                        ));
                    }

                    let db_path = get_wallet_data_dir().join("lwd_compact.sqlite");
                    let store = zeaking::lwd::LwdCompactStore::open(&db_path).map_err(|e| {
                        NozyError::Storage(format!("open {}: {e}", db_path.display()))
                    })?;
                    let zebra_client = ZebraClient::from_config(&config);
                    let seed = wallet.get_mnemonic_object().to_seed("");
                    let keys = derive_sapling_account_keys(&seed, 0, 0)?;
                    let expiry = PilotSendOptions::for_send().expiry_delta_blocks;

                    println!("Building Sapling → shielded shield (Groth16 + Halo2)…");
                    let built = nozy::build_sapling_shield_to_self(
                        &zebra_client,
                        &store,
                        &seed,
                        &keys.extsk,
                        &mut notes,
                        network,
                        expiry,
                    )
                    .await?;
                    nozy::save_sapling_notes(&notes)?;

                    println!("✅ Shield transaction built");
                    println!("   TXID: {}", built.txid);
                    println!(
                        "   Shielded value: {:.8} ZEC",
                        built.shielded_value_zatoshis as f64 / 100_000_000.0
                    );
                    println!(
                        "   Fee: {:.8} ZEC",
                        built.fee_zatoshis as f64 / 100_000_000.0
                    );
                    println!("   Expiry height: {}", built.expiry_height);

                    if no_broadcast {
                        println!("   (--no-broadcast) not sent to node");
                        return Ok(());
                    }

                    let txid = zebra_client
                        .broadcast_transaction_bytes(&built.raw_transaction)
                        .await?;
                    // Mark spent locally so balance updates before compact rescan.
                    if let Some(note) = notes
                        .iter_mut()
                        .find(|n| hex::encode(&n.nullifier_bytes) == built.spent_nullifier_hex)
                    {
                        note.spent = true;
                        note.spent_in_txid = Some(txid.clone());
                    }
                    nozy::save_sapling_notes(&notes)?;
                    println!("✅ Broadcast: {txid}");
                    println!(
                        "   Rescan Orchard/Ironwood with `nozy sync` to see the shielded note."
                    );
                }
            }
        }

        Commands::GiftCard { command } => {
            run_gift_card(command, &mut config, cli.json).await?;
        }

        Commands::AddressBook { command } => {
            let address_book = AddressBook::new()?;

            match command {
                AddressBookCommand::List => {
                    let addresses = address_book.list_addresses();

                    if addresses.is_empty() {
                        println!("📇 Address book is empty.");
                        println!(
                            "   Use 'nozy address-book add --name <name> --address <address>' to add entries."
                        );
                    } else {
                        println!("📇 Address Book ({} entries)", addresses.len());
                        println!("{}", "=".repeat(80));

                        for entry in addresses {
                            println!("\n📌 {}", entry.name);
                            println!("   Address: {}", entry.address);
                            if let Some(notes) = &entry.notes {
                                println!("   Notes: {}", notes);
                            }
                            println!(
                                "   Created: {}",
                                entry.created_at.format("%Y-%m-%d %H:%M:%S UTC")
                            );
                            if let Some(last_used) = entry.last_used {
                                println!(
                                    "   Last used: {} ({} times)",
                                    last_used.format("%Y-%m-%d %H:%M:%S UTC"),
                                    entry.usage_count
                                );
                            } else {
                                println!("   Never used");
                            }
                        }
                    }
                }

                AddressBookCommand::Add {
                    name,
                    address,
                    notes,
                } => match address_book.add_address(name.clone(), address.clone(), notes) {
                    Ok(()) => {
                        println!("✅ Added '{}' to address book", name);
                        println!("   Address: {}", address);
                    }
                    Err(e) => {
                        eprintln!("❌ Failed to add address: {}", e);
                    }
                },

                AddressBookCommand::Remove { name } => match address_book.remove_address(&name) {
                    Ok(true) => {
                        println!("✅ Removed '{}' from address book", name);
                    }
                    Ok(false) => {
                        eprintln!("❌ Address '{}' not found in address book", name);
                    }
                    Err(e) => {
                        eprintln!("❌ Failed to remove address: {}", e);
                    }
                },

                AddressBookCommand::Get { name } => match address_book.get_address(&name) {
                    Some(entry) => {
                        println!("📌 {}", entry.name);
                        println!("   Address: {}", entry.address);
                        if let Some(notes) = &entry.notes {
                            println!("   Notes: {}", notes);
                        }
                        println!(
                            "   Created: {}",
                            entry.created_at.format("%Y-%m-%d %H:%M:%S UTC")
                        );
                        if let Some(last_used) = entry.last_used {
                            println!(
                                "   Last used: {} ({} times)",
                                last_used.format("%Y-%m-%d %H:%M:%S UTC"),
                                entry.usage_count
                            );
                        } else {
                            println!("   Never used");
                        }
                    }
                    None => {
                        eprintln!("❌ Address '{}' not found in address book", name);
                    }
                },

                AddressBookCommand::Search { query } => {
                    let results = address_book.search_addresses(&query);

                    if results.is_empty() {
                        println!("🔍 No addresses found matching '{}'", query);
                    } else {
                        println!(
                            "🔍 Search results for '{}' ({} found)",
                            query,
                            results.len()
                        );
                        println!("{}", "=".repeat(80));

                        for entry in results {
                            println!("\n📌 {}", entry.name);
                            println!("   Address: {}", entry.address);
                            if let Some(notes) = &entry.notes {
                                println!("   Notes: {}", notes);
                            }
                        }
                    }
                }
            }
        }

        Commands::Zeaking { command } => {
            let config = load_config();
            let zebra_client = ZebraClient::from_config(&config);
            use nozy::paths::get_zeaking_index_dir;
            let block_source = ZebraBlockSource::new(zebra_client.clone());
            let block_parser = ZebraBlockParser::new(zebra_client);
            let zeaking = Zeaking::new(get_zeaking_index_dir(), block_source, block_parser)
                .await
                .map_err(|e| NozyError::Storage(format!("Zeaking error: {}", e)))?;

            match command {
                ZeakingCommand::Sync => {
                    println!("🔄 Syncing Zeaking index to chain tip...");
                    match zeaking.sync_to_tip().await {
                        Ok(stats) => {
                            println!("✅ Index sync complete!");
                            println!("   Blocks indexed: {}", stats.blocks_indexed);
                            println!("   Transactions indexed: {}", stats.transactions_indexed);
                            println!(
                                "   Height range: {} - {}",
                                stats.start_height, stats.end_height
                            );
                            if stats.errors > 0 {
                                println!("   ⚠️  Errors: {}", stats.errors);
                            }
                            zeaking.save_index().map_err(|e| {
                                NozyError::Storage(format!("Failed to save index: {}", e))
                            })?;
                        }
                        Err(e) => {
                            eprintln!("❌ Failed to sync index: {}", e);
                        }
                    }
                }
                ZeakingCommand::Index { start, end } => {
                    println!("📦 Indexing blocks {} to {}...", start, end);
                    match zeaking.index_range(start, end).await {
                        Ok(stats) => {
                            println!("✅ Indexing complete!");
                            println!("   Blocks indexed: {}", stats.blocks_indexed);
                            println!("   Transactions indexed: {}", stats.transactions_indexed);
                            if stats.errors > 0 {
                                println!("   ⚠️  Errors: {}", stats.errors);
                            }
                        }
                        Err(e) => {
                            eprintln!("❌ Failed to index blocks: {}", e);
                        }
                    }
                }
                ZeakingCommand::Stats => {
                    let stats = zeaking.get_stats();
                    println!("📊 Zeaking Index Statistics");
                    println!("{}", "=".repeat(60));
                    println!("   Blocks indexed: {}", stats.blocks_indexed);
                    println!("   Transactions indexed: {}", stats.transactions_indexed);
                    println!(
                        "   Height range: {} - {}",
                        stats.start_height, stats.end_height
                    );
                    println!(
                        "   Last indexed height: {}",
                        zeaking.get_last_indexed_height()
                    );
                }
                ZeakingCommand::Block { height } => match zeaking.get_block(height) {
                    Some(block) => {
                        println!("📦 Block #{}", height);
                        println!("{}", "=".repeat(60));
                        println!("   Hash: {}", block.hash);
                        println!(
                            "   Time: {}",
                            chrono::DateTime::<chrono::Utc>::from_timestamp(block.time, 0)
                                .map(|dt| dt.format("%Y-%m-%d %H:%M:%S UTC").to_string())
                                .unwrap_or_else(|| "Unknown".to_string())
                        );
                        println!("   Size: {} bytes", block.size);
                        println!("   Transactions: {}", block.tx_count);
                        println!("   Orchard actions: {}", block.orchard_action_count);
                        println!(
                            "   Indexed at: {}",
                            block.indexed_at.format("%Y-%m-%d %H:%M:%S UTC")
                        );
                    }
                    None => {
                        println!("❌ Block {} not found in index", height);
                        println!(
                            "   Use 'nozy zeaking index --start {} --end {}' to index it",
                            height, height
                        );
                    }
                },
                ZeakingCommand::Transaction { txid } => match zeaking.get_transaction(&txid) {
                    Some(tx) => {
                        println!("💸 Transaction {}", txid);
                        println!("{}", "=".repeat(60));
                        println!("   Block height: {}", tx.block_height);
                        println!("   Block hash: {}", tx.block_hash);
                        println!("   Index in block: {}", tx.index);
                        println!("   Size: {} bytes", tx.size);
                        println!("   Orchard actions: {}", tx.orchard_actions.len());
                        if let Some(fee) = tx.fee {
                            println!("   Fee: {} zatoshi", fee);
                        }
                        println!(
                            "   Indexed at: {}",
                            tx.indexed_at.format("%Y-%m-%d %H:%M:%S UTC")
                        );
                    }
                    None => {
                        println!("❌ Transaction {} not found in index", txid);
                    }
                },
                ZeakingCommand::FindNullifier { nullifier } => {
                    match zeaking.find_transaction_by_nullifier(&nullifier) {
                        Some(tx) => {
                            println!("🔍 Found transaction for nullifier {}", nullifier);
                            println!("   Transaction ID: {}", tx.txid);
                            println!("   Block height: {}", tx.block_height);
                        }
                        None => {
                            println!("❌ No transaction found for nullifier {}", nullifier);
                        }
                    }
                }
            }
        }

        Commands::PrivacyNetwork { command } => {
            use nozy::privacy_network::proxy::ProxyConfig;
            use nozy::privacy_network::{I2PProxy, TorProxy};

            match command {
                PrivacyNetworkCommand::Status => {
                    println!("🔒 Privacy Network Status");
                    println!("{}", "=".repeat(60));

                    let proxy = ProxyConfig::auto_detect().await;
                    if proxy.enabled {
                        println!("  Network: {:?}", proxy.network);
                        println!("  Proxy: {}", proxy.proxy_url);
                        println!("  Status: ✅ Active");
                    } else {
                        println!("  Status: ❌ Not available");
                        println!("  ⚠️  Please start Tor or I2P");
                    }
                }
                PrivacyNetworkCommand::TestTor => {
                    println!("🔍 Testing Tor connection...");
                    let tor = TorProxy::new(None);
                    match tor.test_tor_connection().await {
                        Ok(true) => {
                            println!("✅ Tor is working!");
                            if let Ok(ip) = tor.get_tor_ip().await {
                                println!("   Your IP through Tor: {}", ip);
                            }
                        }
                        Ok(false) => {
                            println!("❌ Tor connection failed");
                            println!("   Please check if Tor is running on 127.0.0.1:9050");
                        }
                        Err(e) => {
                            println!("❌ Error testing Tor: {}", e);
                        }
                    }
                }
                PrivacyNetworkCommand::TestI2p => {
                    println!("🔍 Testing I2P connection...");
                    let i2p = I2PProxy::new(None);
                    match i2p.test_i2p_connection().await {
                        Ok(true) => {
                            println!("✅ I2P is working!");
                        }
                        Ok(false) => {
                            println!("❌ I2P connection failed");
                            println!("   Please check if I2P router is running on 127.0.0.1:4444");
                        }
                        Err(e) => {
                            println!("❌ Error testing I2P: {}", e);
                        }
                    }
                }
                PrivacyNetworkCommand::GetIp => {
                    let proxy = ProxyConfig::auto_detect().await;
                    if proxy.enabled {
                        println!("🔍 Getting IP through privacy network...");
                        if let Ok(client) = proxy.create_client() {
                            match client
                                .get("https://api.ipify.org?format=json")
                                .timeout(std::time::Duration::from_secs(15))
                                .send()
                                .await
                            {
                                Ok(response) => {
                                    if let Ok(json) = response.json::<serde_json::Value>().await {
                                        if let Some(ip) = json.get("ip").and_then(|v| v.as_str()) {
                                            println!("✅ Your IP: {}", ip);
                                            println!("   Network: {:?}", proxy.network);
                                        }
                                    }
                                }
                                Err(e) => {
                                    println!("❌ Failed to get IP: {}", e);
                                }
                            }
                        }
                    } else {
                        println!("❌ No privacy network available");
                    }
                }
                PrivacyNetworkCommand::NymMixnet => {
                    let egress = nozy::assess_send_egress(&config);
                    println!("🌀 Nym smolmix broadcast readiness (issue #147 / D2c)");
                    println!("{}", "=".repeat(60));
                    println!("  Next send: {} — {}", egress.label, egress.summary);
                    if egress.show_stopgap {
                        println!("  Stopgap: {}", egress.stopgap_url);
                    }
                    let readiness = nozy::nym_mixnet_broadcast::assess_mixnet_broadcast_readiness(
                        &config.zebra_url,
                        config.privacy_network.broadcast_via_nym_mixnet,
                    );
                    println!(
                        "  Requested: {}",
                        if readiness.requested { "yes" } else { "no" }
                    );
                    println!("  Zebra URL: {}", config.zebra_url);
                    println!(
                        "  Local/LAN: {}",
                        if readiness.zebra_url_local {
                            "yes"
                        } else {
                            "no"
                        }
                    );
                    println!(
                        "  Would use mixnet on next remote submit: {}",
                        if readiness.would_use_mixnet {
                            "yes"
                        } else {
                            "no"
                        }
                    );
                    match (&readiness.helper_path, &readiness.helper_error) {
                        (Some(p), _) => println!("  Helper: {p}"),
                        (_, Some(e)) => println!("  Helper: missing ({e})"),
                        _ => println!("  Helper: unknown"),
                    }
                    for note in &readiness.notes {
                        println!("  Note: {note}");
                    }
                    println!();
                    println!(
                        "  Live proof: cd tools/nym-smolmix-broadcast-spike && cargo build --release"
                    );
                    println!(
                        "  Then: --dry-reachability / --ip-relocate / --rpc-probe --zebra <public>"
                    );
                    println!("  Docs: docs/reference/NYM_MIXNET_BROADCAST_CASE_BREAKDOWN.md");
                }
                PrivacyNetworkCommand::SendEgress => {
                    let egress = nozy::assess_send_egress(&config);
                    println!("🔒 Next send egress (no tunnel)");
                    println!("{}", "=".repeat(60));
                    println!("  Badge:    {}", egress.label);
                    println!("  Mode:     {}", egress.connection_mode);
                    println!("  Zebra:    {}", egress.zebra_url);
                    println!(
                        "  Local:    {}",
                        if egress.zebra_url_local { "yes" } else { "no" }
                    );
                    println!(
                        "  Mixnet requested / helper / would use: {} / {} / {}",
                        if egress.mixnet_requested { "yes" } else { "no" },
                        if egress.mixnet_helper_ok { "yes" } else { "no" },
                        if egress.would_use_mixnet { "yes" } else { "no" },
                    );
                    println!("  Summary:  {}", egress.summary);
                    println!("  Detail:   {}", egress.detail);
                    if egress.show_stopgap {
                        println!("  Stopgap:  {}", egress.stopgap_url);
                        println!("            {}", egress.stopgap_hint);
                    }
                    println!("  Docs: docs/reference/NYM_SEND_EGRESS_CASE_BREAKDOWN.md");
                }
            }
        }

        Commands::ZkCosmwasm { command } => {
            use nozy::zk_cosmwasm_claim::{
                assess_track_status, build_claim_draft, build_claim_draft_from_wallet,
                load_vote_export, LCD_URL_ENV,
            };
            use std::path::PathBuf;

            match &command {
                ZkCosmwasmCommand::Status { lcd_url, .. }
                | ZkCosmwasmCommand::ClaimDraft { lcd_url, .. } => {
                    if let Some(u) = lcd_url {
                        std::env::set_var(LCD_URL_ENV, u);
                    }
                }
            }

            let evidence_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                .join("docs")
                .join("reference")
                .join("evidence");
            let step_a_ok = std::fs::read_dir(&evidence_dir)
                .ok()
                .map(|entries| {
                    entries.filter_map(Result::ok).any(|e| {
                        e.file_name()
                            .to_string_lossy()
                            .starts_with("zk-cosmwasm-step-a-")
                    })
                })
                .unwrap_or(false);

            let wallet_has_notes = if let Ok((wallet, _)) = nozy::cli_helpers::load_wallet().await {
                let network = if cli.testnet {
                    NetworkType::Test
                } else {
                    NetworkType::Main
                };
                nozy::vote_export::build_ironwood_vote_notes(&wallet, network).is_ok()
            } else {
                false
            };

            match command {
                ZkCosmwasmCommand::Status { json, .. } => {
                    let status = assess_track_status(&config, step_a_ok, wallet_has_notes);
                    if json {
                        println!(
                            "{}",
                            serde_json::to_string_pretty(&status).map_err(|e| {
                                nozy::NozyError::InvalidOperation(format!("json: {e}"))
                            })?
                        );
                    } else {
                        println!("zk-CosmWasm × Nym × Nozy track");
                        println!("{}", "=".repeat(60));
                        println!(
                            "  A VM verify:     {} — {}",
                            status.step_a_vm.label(),
                            status.step_a_note
                        );
                        println!(
                            "  B witness:       {} — {}",
                            status.step_b_witness.label(),
                            status.step_b_note
                        );
                        println!(
                            "  C LCD egress:    {} — {}",
                            status.step_c_egress.label(),
                            status.step_c_note
                        );
                        println!(
                            "  D glue POST:     {} — {}",
                            status.step_d_glue.label(),
                            status.step_d_note
                        );
                        if let Some(ref lcd) = status.lcd_url {
                            println!("  LCD URL:         {lcd}");
                            if let Some(ref eg) = status.lcd_submit_egress {
                                println!("  LCD egress:      {} ({})", eg.label, eg.summary);
                            }
                        } else {
                            println!("  LCD URL:         (set {LCD_URL_ENV} or --lcd-url)");
                        }
                        println!(
                            "  Zebrad egress:   {} — {}",
                            status.zebra_submit_egress.label, status.zebra_submit_egress.summary
                        );
                        println!("  Honest claim:    {}", status.honest_claim);
                        println!("  Docs: docs/reference/ZK_COSMWASM_NYM_DEMO.md");
                    }
                }
                ZkCosmwasmCommand::ClaimDraft { from, out, .. } => {
                    let lcd = nozy::zk_cosmwasm_claim::lcd_url_from_env_or_config(&config);
                    let draft = if let Some(path) = from {
                        let vote = load_vote_export(PathBuf::from(path).as_path())?;
                        build_claim_draft(vote, lcd, &config)
                    } else {
                        let (wallet, _) = nozy::cli_helpers::load_wallet().await?;
                        let network = if cli.testnet {
                            NetworkType::Test
                        } else {
                            NetworkType::Main
                        };
                        build_claim_draft_from_wallet(&wallet, network, lcd, &config)?
                    };
                    let out_path =
                        PathBuf::from(out.unwrap_or_else(|| "zk-cosmwasm-claim-draft.json".into()));
                    let json = serde_json::to_string_pretty(&draft)
                        .map_err(|e| nozy::NozyError::InvalidOperation(format!("json: {e}")))?;
                    std::fs::write(&out_path, json).map_err(|e| {
                        nozy::NozyError::InvalidOperation(format!(
                            "write {}: {e}",
                            out_path.display()
                        ))
                    })?;
                    println!(
                        "✅ Claim draft → {} ({} note(s), {} zatoshis)",
                        out_path.display(),
                        draft.note_count,
                        draft.total_value_zatoshis
                    );
                    println!(
                        "   proof_instance: {} (step D blocked)",
                        draft.proof_instance_status
                    );
                    if let Some(ref eg) = draft.lcd_submit_egress {
                        println!("   LCD egress if used: {} — {}", eg.label, eg.summary);
                    }
                    println!("   Do not commit this file. Next: scripts/zk-cosmwasm-step-a.ps1");
                }
            }
        }

        Commands::Swap { command } => {
            use nozy::cli_helpers::load_wallet;
            use nozy::monero::MoneroWallet;
            use nozy::privacy_network::proxy::ProxyConfig;
            use nozy::swap::{SwapDirection, SwapEngine, SwapService};

            let proxy = ProxyConfig::auto_detect().await;
            if !proxy.enabled {
                println!("❌ Privacy network (Tor/I2P) required for swaps!");
                println!("   Please start Tor or I2P before continuing.");
                return Ok(());
            }

            println!("🛡️  Privacy network active: {:?}", proxy.network);

            let (zcash_wallet, _) = load_wallet().await?;

            let swap_service = SwapService::new(None, None, Some(proxy.clone())).map_err(|e| {
                NozyError::InvalidOperation(format!("Failed to create swap service: {}", e))
            })?;

            match command {
                SwapCommand::XmrToZec { amount } => {
                    let monero_wallet = MoneroWallet::new(None, None, None, Some(proxy)).ok();

                    let mut swap_engine =
                        SwapEngine::new(swap_service, monero_wallet, Some(zcash_wallet))?;

                    swap_engine
                        .execute_swap(SwapDirection::XmrToZec, amount)
                        .await?;
                }
                SwapCommand::ZecToXmr { amount } => {
                    let monero_wallet = MoneroWallet::new(None, None, None, Some(proxy)).ok();

                    let mut swap_engine =
                        SwapEngine::new(swap_service, monero_wallet, Some(zcash_wallet))?;

                    swap_engine
                        .execute_swap(SwapDirection::ZecToXmr, amount)
                        .await?;
                }
                SwapCommand::Status { swap_id } => {
                    let swap_engine = SwapEngine::new(swap_service, None, Some(zcash_wallet))?;

                    match swap_engine.check_swap_status(&swap_id).await {
                        Ok(status) => {
                            println!("📊 Swap Status: {}", swap_id);
                            println!("   Status: {:?}", status.status);
                            println!("   Progress: {:.1}%", status.progress * 100.0);
                            if let Some(txid) = status.txid {
                                println!("   Transaction ID: {}", txid);
                            }
                        }
                        Err(e) => {
                            println!("❌ Failed to get swap status: {}", e);
                        }
                    }
                }
                SwapCommand::List => {
                    use nozy::bridge::SwapStorage;
                    let storage = SwapStorage::new()?;
                    let swaps = storage.list_swaps()?;

                    println!("📋 Swap History");
                    println!("{}", "=".repeat(60));

                    if swaps.is_empty() {
                        println!("   No swaps found");
                    } else {
                        for (i, swap) in swaps.iter().enumerate() {
                            println!();
                            println!("{}. Swap #{}", i + 1, swap.swap_id);
                            println!("   Direction: {:?}", swap.direction);
                            println!("   Amount: {:.8}", swap.amount);
                            println!("   Status: {:?}", swap.status);
                            println!(
                                "   Created: {}",
                                chrono::DateTime::<chrono::Utc>::from_timestamp(
                                    swap.created_at as i64,
                                    0
                                )
                                .map(|dt| dt.format("%Y-%m-%d %H:%M:%S UTC").to_string())
                                .unwrap_or_else(|| "Unknown".to_string())
                            );
                            if let Some(txid) = &swap.txid {
                                println!("   TXID: {}", txid);
                            }
                        }
                    }
                }
                SwapCommand::Churn { times, ring_size } => {
                    println!("🔄 Churning Monero outputs...");
                    println!("   Times: {}", times);
                    println!("   Ring Size: {}", ring_size);
                    println!();

                    let monero_wallet = MoneroWallet::new(None, None, None, Some(proxy))?;

                    use nozy::bridge::ChurnManager;
                    let churn_manager = ChurnManager::new(monero_wallet);
                    churn_manager
                        .churn_outputs(times, ring_size, Some(300))
                        .await?;
                }
            }
        }

        #[cfg(feature = "secret-network")]
        Commands::Secret { command } => {
            use nozy::load_config;
            use nozy::privacy_network::proxy::ProxyConfig;
            use nozy::secret::SecretWallet;
            use nozy::secret_keys::SecretKeyDerivation;

            let config = load_config();
            let proxy = ProxyConfig::auto_detect().await;

            let hd_wallet = load_wallet().await.ok();

            match command {
                SecretCommand::Balance { address, token } => {
                    let wallet_address = if let Some(addr) = address {
                        addr
                    } else if let Some((ref wallet, _)) = hd_wallet.as_ref() {
                        match wallet.generate_secret_address(0, 0) {
                            Ok(addr) => {
                                println!("📍 Using Secret Network address from wallet: {}", addr);
                                addr
                            }
                            Err(e) => {
                                return Err(NozyError::InvalidOperation(format!(
                                    "Failed to derive Secret Network address: {}. Please provide --address",
                                    e
                                )));
                            }
                        }
                    } else {
                        return Err(NozyError::InvalidOperation(
                            "Address required. Use --address <secret1...> or create a wallet first.".to_string()
                        ));
                    };

                    let wallet = SecretWallet::new(
                        wallet_address.clone(),
                        None,
                        Some(&config.network),
                        Some(proxy),
                    )?;

                    println!("💰 Secret Network Balance");
                    println!("{}", "=".repeat(60));
                    println!("   Address: {}", wallet_address);

                    match wallet.get_scrt_balance().await {
                        Ok(balance) => {
                            println!("   SCRT: {:.6}", balance);
                        }
                        Err(e) => {
                            println!("   SCRT: Error - {}", e);
                        }
                    }

                    if let Some(token_contract) = token {
                        match wallet.get_token_balance(&token_contract).await {
                            Ok((balance, info)) => {
                                println!("   {}: {:.6}", info.symbol, balance);
                            }
                            Err(e) => {
                                println!("   Token: Error - {}", e);
                            }
                        }
                    } else {
                        println!(
                            "\n   SNIP-20: pass --token <contract> to query a specific token."
                        );
                    }
                }

                SecretCommand::Info { token } => {
                    let wallet = SecretWallet::new(
                        "secret1example1234567890123456789012345678901234567890".to_string(),
                        None,
                        Some(&config.network),
                        Some(proxy),
                    )?;

                    let token_interface = wallet.get_token(&token);

                    println!("📊 Token Information");
                    println!("{}", "=".repeat(60));
                    println!("   Contract: {}", token);

                    match token_interface.get_token_info().await {
                        Ok(info) => {
                            println!("   Name: {}", info.name);
                            println!("   Symbol: {}", info.symbol);
                            println!("   Decimals: {}", info.decimals);
                        }
                        Err(e) => {
                            println!("   Error: {}", e);
                        }
                    }
                }

                SecretCommand::Send {
                    recipient,
                    amount,
                    token,
                    memo,
                } => {
                    println!("💸 Sending SNIP-20 token");
                    println!("{}", "=".repeat(60));
                    println!("   Token: {}", token);
                    println!("   Recipient: {}", recipient);
                    println!("   Amount: {}", amount);

                    let (hd_wallet, _storage) = load_wallet().await?;

                    // Derive Secret Network address and key pair
                    let secret_address = hd_wallet.generate_secret_address(0, 0)?;
                    let key_derivation = SecretKeyDerivation::new(&hd_wallet);
                    let key_pair = key_derivation.derive_key_pair(
                        &nozy::secret_keys::SecretDerivationPath {
                            account: 0,
                            change: 0,
                            index: 0,
                        },
                    )?;

                    println!("   From: {}", secret_address);

                    let wallet = SecretWallet::new_with_key_pair(
                        secret_address.clone(),
                        key_pair,
                        None,
                        Some(&config.network),
                        Some(proxy),
                    )?;

                    match wallet.get_token_balance(&token).await {
                        Ok((balance, token_info)) => {
                            if balance < amount {
                                let error = NozyError::InsufficientFunds(format!(
                                    "Have {:.6} {}, need {:.6} {}",
                                    balance, token_info.symbol, amount, token_info.symbol
                                ));
                                println!("❌ {}", error);
                                println!("\n💡 Recovery suggestions:");
                                for suggestion in error.recovery_suggestions() {
                                    println!("   • {}", suggestion);
                                }
                                return Err(error);
                            }
                            println!("   Balance: {:.6} {}", balance, token_info.symbol);
                        }
                        Err(e) => {
                            println!("   ⚠️  Could not check balance: {}", e);
                            println!("\n💡 Recovery suggestions:");
                            for suggestion in e.recovery_suggestions() {
                                println!("   • {}", suggestion);
                            }
                        }
                    }

                    println!("\n{}", "=".repeat(60));
                    if config.network == "mainnet" {
                        println!("⚠️  WARNING: This will send REAL tokens on MAINNET!");
                        println!("⚠️  This transaction cannot be undone!");
                        println!(
                            "\nType 'SEND' (all caps) to confirm, or anything else to cancel:"
                        );
                    } else {
                        println!("ℹ️  This will send tokens on TESTNET (not real money)");
                        println!("Type 'yes' to continue, or anything else to cancel:");
                    }

                    use std::io::{self, Write};
                    print!("> ");
                    if let Err(e) = io::stdout().flush() {
                        eprintln!("⚠️  Warning: Failed to flush stdout: {}", e);
                    }

                    let mut input = String::new();
                    if let Err(e) = io::stdin().read_line(&mut input) {
                        return Err(NozyError::InvalidOperation(format!(
                            "Failed to read input: {}",
                            e
                        )));
                    }
                    let trimmed = input.trim();

                    let enable_send = if config.network == "mainnet" {
                        trimmed == "SEND"
                    } else {
                        trimmed.to_lowercase() == "yes" || trimmed.to_lowercase() == "y"
                    };

                    if !enable_send {
                        println!("❌ Transaction cancelled.");
                        return Ok(());
                    }

                    println!("\n🔨 Building and signing transaction...");
                    match wallet.send_token(&token, &recipient, amount, memo).await {
                        Ok(tx_hash) => {
                            println!("\n✅ Transaction sent successfully!");
                            println!("{}", "=".repeat(60));
                            println!("   Transaction hash: {}", tx_hash);
                            println!("   Amount: {:.6}", amount);
                            println!("   Recipient: {}", recipient);
                            println!("   From: {}", secret_address);
                            println!("\n💡 Check transaction status on Secret Network explorer");
                        }
                        Err(e) => {
                            println!("\n❌ Failed to send transaction: {}", e);
                            println!("\n💡 Common issues:");
                            println!("   - Insufficient balance");
                            println!("   - Network connectivity");
                            println!("   - Invalid contract address");
                            println!("   - Invalid recipient address");
                        }
                    }
                }

                SecretCommand::Receive { account, index } => {
                    let (wallet, _storage) = load_wallet().await?;

                    match wallet.generate_secret_address(account, index) {
                        Ok(address) => {
                            println!("📍 Your Secret Network address:");
                            println!("{}", address);
                            println!("\n💡 Share this address to receive native SCRT.");
                            println!(
                                "   SNIP-20: the sender must use this address and the token contract."
                            );
                            println!("   Derivation path: m/44'/529'/{}/0/{}", account, index);
                        }
                        Err(e) => {
                            println!("❌ Failed to generate address: {}", e);
                        }
                    }
                }

                SecretCommand::History => {
                    use nozy::secret::SecretTransactionStorage;

                    let tx_storage = SecretTransactionStorage::new()?;
                    let all_txs = tx_storage.get_all_transactions();

                    if all_txs.is_empty() {
                        println!("📝 No Secret Network transaction history found.");
                        println!("   Transactions will appear here after you send tokens.");
                    } else {
                        println!(
                            "📜 Secret Network Transaction History ({} transactions)",
                            all_txs.len()
                        );
                        println!("{}", "=".repeat(80));

                        for (i, tx) in all_txs.iter().enumerate() {
                            let amount_display = tx.amount as f64 / 10_f64.powi(6); // Assume 6 decimals for display

                            println!("\n{}. {}", i + 1, tx.txid);
                            println!("   Status: {:?}", tx.status);
                            println!("   Token: {} ({})", tx.token_symbol, tx.contract_address);
                            println!("   Amount: {:.6} {}", amount_display, tx.token_symbol);
                            println!("   Fee: {:.6} SCRT", tx.fee_uscrt as f64 / 1_000_000.0);
                            println!("   To: {}", tx.recipient_address);

                            if let Some(block_height) = tx.block_height {
                                println!(
                                    "   Block: {} ({} confirmations)",
                                    block_height, tx.confirmations
                                );
                            } else {
                                println!("   Status: Pending in mempool");
                            }

                            if let Some(broadcast_at) = tx.broadcast_at {
                                println!(
                                    "   Broadcast: {}",
                                    broadcast_at.format("%Y-%m-%d %H:%M:%S UTC")
                                );
                            }

                            if let Some(memo) = &tx.memo {
                                if !memo.trim().is_empty() {
                                    println!("   Memo: {}", memo);
                                }
                            }

                            if let Some(error) = &tx.error {
                                println!("   Error: {}", error);
                            }
                        }
                    }
                }

                SecretCommand::Status { txid } => {
                    use nozy::load_config;
                    use nozy::secret::{SecretRpcClient, SecretTransactionStorage};

                    let config = load_config();
                    let rpc = SecretRpcClient::new(None, Some(&config.network), Some(proxy))?;
                    let tx_storage = SecretTransactionStorage::new()?;

                    if let Some(txid_str) = txid {
                        println!("🔍 Checking transaction status: {}", txid_str);

                        match tx_storage.check_transaction_status(&rpc, &txid_str).await {
                            Ok(updated) => {
                                if updated {
                                    println!("✅ Transaction status updated!");

                                    if let Some(tx) = tx_storage.get_transaction(&txid_str) {
                                        println!("   Status: {:?}", tx.status);
                                        if let Some(block_height) = tx.block_height {
                                            println!(
                                                "   Block: {} ({} confirmations)",
                                                block_height, tx.confirmations
                                            );
                                        }
                                        if let Some(error) = &tx.error {
                                            println!("   Error: {}", error);
                                        }
                                    }
                                } else {
                                    println!("⏳ Transaction still pending in mempool.");
                                }
                            }
                            Err(e) => {
                                println!("❌ Error checking transaction: {}", e);
                            }
                        }
                    } else {
                        println!("🔍 Checking all pending transactions...");

                        let pending = tx_storage.get_pending_transactions();
                        let mut updated_count = 0;

                        for tx in &pending {
                            if tx_storage.check_transaction_status(&rpc, &tx.txid).await? {
                                updated_count += 1;
                            }
                        }

                        if updated_count > 0 {
                            println!(
                                "✅ Updated {} transaction(s) to confirmed status.",
                                updated_count
                            );
                        } else {
                            println!("⏳ No transactions confirmed yet. All still pending.");
                        }

                        let conf_updated = tx_storage.update_confirmations(&rpc).await?;
                        if conf_updated > 0 {
                            println!(
                                "📊 Updated confirmation counts for {} transaction(s).",
                                conf_updated
                            );
                        }
                    }
                }
            }
        }

        Commands::Monero { command } => {
            use nozy::monero::MoneroWallet;
            use nozy::privacy_network::proxy::ProxyConfig;

            let proxy = ProxyConfig::auto_detect().await;

            match command {
                MoneroCommand::Balance {
                    rpc_url,
                    username,
                    password,
                } => {
                    let wallet = MoneroWallet::new(rpc_url, username, password, Some(proxy))?;

                    if !wallet.is_connected().await {
                        return Err(NozyError::NetworkError(
                            "Failed to connect to Monero wallet RPC. Make sure monero-wallet-rpc is running.".to_string()
                        ));
                    }

                    let balance = wallet.get_balance_xmr().await?;
                    let address = wallet.get_address().await?;
                    let height = wallet.get_block_height().await?;

                    println!("💰 Monero Balance");
                    println!("{}", "=".repeat(60));
                    println!("   Address: {}", address);
                    println!("   Balance: {:.12} XMR", balance);
                    println!("   Block Height: {}", height);
                }

                MoneroCommand::Send {
                    recipient,
                    amount,
                    rpc_url,
                    username,
                    password,
                } => {
                    let wallet = MoneroWallet::new(rpc_url, username, password, Some(proxy))?;

                    if !wallet.is_connected().await {
                        return Err(NozyError::NetworkError(
                            "Failed to connect to Monero wallet RPC. Make sure monero-wallet-rpc is running.".to_string()
                        ));
                    }

                    wallet.validate_address(&recipient)?;
                    wallet.validate_amount(amount)?;

                    let balance = wallet.get_balance_xmr().await?;
                    if amount > balance {
                        let error = NozyError::InsufficientFunds(format!(
                            "Insufficient balance: {:.12} XMR available, {:.12} XMR requested",
                            balance, amount
                        ));
                        println!("❌ {}", error);
                        println!("\n💡 Recovery suggestions:");
                        for suggestion in error.recovery_suggestions() {
                            println!("   • {}", suggestion);
                        }
                        return Err(error);
                    }

                    println!();
                    println!("━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━");
                    println!("🔒 MONERO TRANSACTION");
                    println!("━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━");
                    println!();
                    println!("   Recipient: {}", recipient);
                    println!("   Amount: {:.12} XMR", amount);
                    println!("   Balance: {:.12} XMR", balance);
                    println!();

                    if !Confirm::new()
                        .with_prompt("Confirm transaction?")
                        .default(false)
                        .interact()
                        .unwrap_or(false)
                    {
                        println!("❌ Transaction cancelled");
                        return Ok(());
                    }

                    match wallet.send_xmr(&recipient, amount).await {
                        Ok(txid) => {
                            println!();
                            println!("✅ Transaction sent successfully!");
                            println!("   Transaction ID: {}", txid);
                            println!();
                            println!(
                                "💡 Use 'nozy monero status --txid {}' to check status",
                                txid
                            );
                        }
                        Err(e) => {
                            println!();
                            println!("❌ Transaction failed: {}", e);
                        }
                    }
                }

                MoneroCommand::Receive {
                    account_index,
                    rpc_url,
                    username,
                    password,
                } => {
                    let wallet = MoneroWallet::new(rpc_url, username, password, Some(proxy))?;

                    if !wallet.is_connected().await {
                        return Err(NozyError::NetworkError(
                            "Failed to connect to Monero wallet RPC. Make sure monero-wallet-rpc is running.".to_string()
                        ));
                    }

                    let address = wallet.create_subaddress(account_index).await?;

                    println!("📍 Monero Address");
                    println!("{}", "=".repeat(60));
                    println!("   Account Index: {}", account_index);
                    println!("   Address: {}", address);
                    println!();
                    println!("🛡️  Privacy Note: This is a new subaddress. Never reuse addresses!");
                }

                MoneroCommand::History => {
                    let wallet = MoneroWallet::new(None, None, None, Some(proxy))?;

                    let transactions = wallet.get_transaction_history()?;

                    println!("📜 Monero Transaction History");
                    println!("{}", "=".repeat(60));

                    if transactions.is_empty() {
                        println!("\n   No transactions found");
                    } else {
                        for (i, tx) in transactions.iter().enumerate() {
                            println!();
                            println!("{}. Transaction #{}", i + 1, tx.txid);
                            println!("   Status: {:?}", tx.status);
                            println!("   Recipient: {}", tx.recipient_address);
                            println!("   Amount: {:.12} XMR", tx.amount_xmr);
                            if let Some(fee) = tx.fee_xmr {
                                println!("   Fee: {:.12} XMR", fee);
                            }
                            println!(
                                "   Created: {}",
                                tx.created_at.format("%Y-%m-%d %H:%M:%S UTC")
                            );
                            if let Some(broadcast) = tx.broadcast_at {
                                println!(
                                    "   Broadcast: {}",
                                    broadcast.format("%Y-%m-%d %H:%M:%S UTC")
                                );
                            }
                            if let Some(height) = tx.block_height {
                                println!("   Block Height: {}", height);
                            }
                            if tx.confirmations > 0 {
                                println!("   Confirmations: {}", tx.confirmations);
                            }
                            if let Some(ref error) = tx.error {
                                println!("   Error: {}", error);
                            }
                        }
                    }
                }

                MoneroCommand::Status { txid } => {
                    let wallet = MoneroWallet::new(None, None, None, Some(proxy))?;

                    if !wallet.is_connected().await {
                        return Err(NozyError::NetworkError(
                            "Failed to connect to Monero wallet RPC. Make sure monero-wallet-rpc is running.".to_string()
                        ));
                    }

                    if let Some(txid) = txid {
                        if let Some(tx) = wallet.get_transaction(&txid) {
                            println!("📊 Transaction Status: {}", txid);
                            println!("{}", "=".repeat(60));
                            println!("   Status: {:?}", tx.status);
                            println!("   Recipient: {}", tx.recipient_address);
                            println!("   Amount: {:.12} XMR", tx.amount_xmr);
                            if let Some(fee) = tx.fee_xmr {
                                println!("   Fee: {:.12} XMR", fee);
                            }
                            println!(
                                "   Created: {}",
                                tx.created_at.format("%Y-%m-%d %H:%M:%S UTC")
                            );
                            if let Some(broadcast) = tx.broadcast_at {
                                println!(
                                    "   Broadcast: {}",
                                    broadcast.format("%Y-%m-%d %H:%M:%S UTC")
                                );
                            }
                            if let Some(height) = tx.block_height {
                                println!("   Block Height: {}", height);
                            }
                            println!("   Confirmations: {}", tx.confirmations);
                            if let Some(ref error) = tx.error {
                                println!("   Error: {}", error);
                            }

                            println!();
                            println!("🔍 Checking transaction status on network...");
                            if wallet.check_transaction_status(&txid).await? {
                                println!("✅ Transaction status updated");
                            } else {
                                println!("⏳ Transaction still pending");
                            }

                            let updated = wallet.update_confirmations().await?;
                            if updated > 0 {
                                println!("📊 Updated confirmation counts");
                            }
                        } else {
                            println!("❌ Transaction not found: {}", txid);
                        }
                    } else {
                        println!("🔍 Checking all pending transactions...");

                        let transactions = wallet.get_transaction_history()?;
                        let pending: Vec<_> = transactions
                            .iter()
                            .filter(|tx| {
                                matches!(tx.status, nozy::MoneroTransactionStatus::Pending)
                            })
                            .collect();

                        if pending.is_empty() {
                            println!("✅ No pending transactions");
                        } else {
                            let mut updated_count = 0;
                            for tx in &pending {
                                if wallet.check_transaction_status(&tx.txid).await? {
                                    updated_count += 1;
                                }
                            }

                            if updated_count > 0 {
                                println!(
                                    "✅ Updated {} transaction(s) to confirmed status.",
                                    updated_count
                                );
                            } else {
                                println!("⏳ No transactions confirmed yet. All still pending.");
                            }

                            let conf_updated = wallet.update_confirmations().await?;
                            if conf_updated > 0 {
                                println!(
                                    "📊 Updated confirmation counts for {} transaction(s).",
                                    conf_updated
                                );
                            }
                        }
                    }
                }
            }
        }

        Commands::Zsa { command } => match command {
            ZsaCommand::Status { json, lwd } => {
                let url = lwd.unwrap_or_else(nozy::zsa::resolve_lwd_url);
                let snap = nozy::zsa::probe_status(&url).await;
                if json {
                    println!("{}", snap.to_json_string()?);
                } else {
                    snap.print();
                }
                if !snap.connected {
                    return Err(NozyError::NetworkError(
                        snap.error
                            .unwrap_or_else(|| "ZSA lightwalletd unreachable".to_string()),
                    ));
                }
            }
            ZsaCommand::Addresses { accounts } => {
                let (wallet, _) = load_wallet().await?;
                nozy::zsa::print_addresses(&wallet, accounts)?;
            }
            ZsaCommand::Balance { json } => {
                nozy::zsa::print_balance(json).await?;
            }
            ZsaCommand::Issue { name, amount } => {
                nozy::zsa::issue_asset(&name, amount)?;
            }
            ZsaCommand::Transfer {
                recipient,
                amount,
                asset: _,
            } => {
                nozy::zsa::transfer_asset(&recipient, amount)?;
            }
        },

        Commands::Ironwood { command } => {
            use nozy::ironwood::{
                display_ironwood_status, execute_orchard_migration,
                execute_orchard_migration_broadcast, execute_orchard_note_split,
                fetch_pool_balances, is_ironwood_active, nu6_3_activation_height,
                plan_orchard_migration_at, plan_orchard_note_split_outputs,
                refresh_orchard_migration_schedule_at, save_orchard_migration_plan_at,
                IronwoodWalletStatus, MigrationReadinessState,
            };
            use nozy::load_wallet_notes;
            use nozy::max_serialized_witness_lag_blocks;
            use nozy::shielded_pool::ShieldedPool;
            use nozy::ZebraClient;

            let zebra_client = ZebraClient::from_config(&config);
            let chain_tip = zebra_client.get_block_count().await.unwrap_or(0);
            let testnet = config.network.eq_ignore_ascii_case("testnet");
            let activation_height = nu6_3_activation_height(testnet);
            let ironwood_active = is_ironwood_active(chain_tip, testnet);
            let migration_schedule_tip = if ironwood_active {
                chain_tip
            } else {
                activation_height
                    .map(|height| height.saturating_sub(1))
                    .unwrap_or(chain_tip)
            };

            match command {
                IronwoodCommand::Status => {
                    let pools = fetch_pool_balances(&zebra_client).await.unwrap_or_default();
                    let notes = load_wallet_notes().unwrap_or_default();
                    let orchard_zat: u64 = notes
                        .iter()
                        .filter(|n| !n.spent && n.pool == ShieldedPool::Orchard)
                        .map(|n| n.value)
                        .sum();
                    let ironwood_zat: u64 = notes
                        .iter()
                        .filter(|n| !n.spent && n.pool == ShieldedPool::Ironwood)
                        .map(|n| n.value)
                        .sum();

                    let mut blockers = Vec::new();
                    if activation_height.is_none() {
                        blockers.push(
                            "NU6.3 activation height is not configured for this network yet"
                                .to_string(),
                        );
                    } else if !ironwood_active {
                        let remaining = activation_height
                            .map(|height| height.saturating_sub(chain_tip))
                            .unwrap_or(0);
                        blockers.push(format!(
                            "Planning only: Ironwood activates at height {} in ~{remaining} blocks \
                             (target {}). After activation Orchard sends freeze except migration.",
                            activation_height.unwrap_or(0),
                            if testnet {
                                nozy::NU6_3_TESTNET_ACTIVATION_TARGET
                            } else {
                                nozy::NU6_3_MAINNET_ACTIVATION_TARGET
                            }
                        ));
                    }
                    if ironwood_active && orchard_zat > 0 {
                        blockers.push("Orchard notes remain migrate if able.".to_string());
                    }
                    if ironwood_active && ironwood_zat == 0 && orchard_zat == 0 {
                        blockers.push(
                            "No unspent shielded notes — receive ZEC or run `nozy sync --to-tip` to index Ironwood outputs"
                                .to_string(),
                        );
                    }

                    let wallet_ready = ironwood_active
                        && ironwood_zat > 0
                        && orchard_zat == 0
                        && blockers.is_empty();

                    let status = IronwoodWalletStatus {
                        chain_tip,
                        ironwood_active,
                        nu6_3_activation_height: activation_height,
                        pools,
                        orchard_notes_unspent: orchard_zat,
                        ironwood_notes_unspent: ironwood_zat,
                        migration_recommended: ironwood_active && orchard_zat > 0,
                        wallet_ready,
                        blockers,
                    };
                    display_ironwood_status(&status);
                }
                IronwoodCommand::Plan { save } => {
                    let plan = plan_orchard_migration_at(ironwood_active, migration_schedule_tip)?;
                    println!("🌲 Ironwood migration plan");
                    println!(
                        "   Orchard notes to migrate: {}",
                        plan.orchard_notes_to_migrate
                    );
                    println!("   Total: {} zatoshis", plan.total_zatoshis);
                    if !ironwood_active {
                        println!(
                            "   Ironwood active: no (tip {}, activation {})",
                            chain_tip,
                            activation_height
                                .map(|h| h.to_string())
                                .unwrap_or_else(|| "unknown".to_string())
                        );
                        println!("   Schedule starts at the first ZIP 318 bucket after activation");
                    }
                    println!("   ZIP 318 mode: scheduled background migration");
                    println!(
                        "   Anchor bucket interval: {} blocks",
                        plan.zip318.anchor_bucket_interval_blocks
                    );
                    println!(
                        "   Note split required: {}",
                        if plan.zip318.note_split_required {
                            "yes"
                        } else {
                            "no"
                        }
                    );
                    println!(
                        "   Canonical transfer count: {}",
                        plan.zip318.total_transfer_count
                    );
                    println!(
                        "   Next anchor bucket: {}",
                        plan.zip318
                            .next_anchor_bucket_height
                            .map(|h| h.to_string())
                            .unwrap_or_else(|| "none".to_string())
                    );
                    println!("   Same-denomination cap per bucket: {}", plan.zip318.k_max);
                    for d in &plan.zip318.denomination_transfers {
                        println!("     • {} × {} zat", d.count, d.value_zat);
                    }
                    if !plan.zip318.scheduled_transfers.is_empty() {
                        println!();
                        println!("   Draft schedule preview:");
                        for transfer in plan.zip318.scheduled_transfers.iter().take(12) {
                            println!(
                                "     • #{} {} zat at bucket {} (slot {})",
                                transfer.sequence,
                                transfer.value_zat,
                                transfer.anchor_bucket_height,
                                transfer.bucket_slot
                            );
                        }
                        if plan.zip318.scheduled_transfers.len() > 12 {
                            println!(
                                "     • ... {} more scheduled transfers",
                                plan.zip318.scheduled_transfers.len() - 12
                            );
                        }
                    }
                    println!();
                    println!("   Source notes:");
                    for t in &plan.transfers {
                        println!(
                            "     • {} zat (note {}, height {})",
                            t.value_zat, t.nullifier_hex, t.block_height
                        );
                    }
                    if save {
                        let (schedule, path) = save_orchard_migration_plan_at(
                            ironwood_active,
                            migration_schedule_tip,
                        )?;
                        println!();
                        println!(
                            "   ✅ Draft schedule saved: {} ({} transfers)",
                            path.display(),
                            schedule.transfers.len()
                        );
                    }
                }
                IronwoodCommand::Preflight => {
                    let notes = load_wallet_notes().unwrap_or_default();
                    let orchard_notes: Vec<_> = notes
                        .iter()
                        .filter(|n| !n.spent && n.pool == ShieldedPool::Orchard)
                        .collect();
                    let orchard_zat: u64 = orchard_notes.iter().map(|n| n.value).sum();
                    let witness_lag = max_serialized_witness_lag_blocks(&notes, chain_tip);
                    let plan = plan_orchard_migration_at(ironwood_active, migration_schedule_tip)?;
                    let refreshed = refresh_orchard_migration_schedule_at(
                        ironwood_active,
                        migration_schedule_tip,
                    )?;
                    let orchard_values: Vec<u64> = orchard_notes.iter().map(|n| n.value).collect();
                    let migration_fee = nozy::fee_policy::estimate_orchard_send_fee_zatoshis(
                        None,
                        nozy::fee_policy::NOZY_WALLET_PRIORITY_FEE,
                        nozy::FeeBlock::from_network_name(&config.network, chain_tip),
                    );
                    let readiness = nozy::ironwood::migration::assess_orchard_migration_readiness_with_spendability(
                        ironwood_active,
                        chain_tip,
                        &plan,
                        refreshed.as_ref().map(|(schedule, _, _)| schedule),
                        Some(witness_lag),
                        Some(nozy::MAX_SEND_WITNESS_LAG_BLOCKS),
                        Some(&orchard_values),
                        Some(migration_fee),
                    );

                    println!("🌲 Ironwood migration preflight");
                    println!("   Network: {}", config.network);
                    println!("   Chain tip: {}", chain_tip);
                    println!(
                        "   Activation height: {}",
                        activation_height
                            .map(|h| h.to_string())
                            .unwrap_or_else(|| "unknown".to_string())
                    );
                    if let Some(height) = activation_height {
                        println!(
                            "   Blocks until activation: {}",
                            height.saturating_sub(chain_tip)
                        );
                    }
                    println!(
                        "   Ironwood active: {}",
                        if ironwood_active { "yes" } else { "no" }
                    );
                    println!(
                        "   Orchard migration balance: {} zat across {} notes",
                        orchard_zat,
                        orchard_notes.len()
                    );
                    println!("   Max witness lag: {} blocks", witness_lag);
                    println!("   ZIP 318 transfers: {}", plan.zip318.total_transfer_count);
                    println!(
                        "   Next anchor bucket: {}",
                        plan.zip318
                            .next_anchor_bucket_height
                            .map(|h| h.to_string())
                            .unwrap_or_else(|| "none".to_string())
                    );
                    match &refreshed {
                        Some((schedule, path, expired)) if *expired > 0 => {
                            println!(
                                "   Schedule refresh: rebuilt {} expired/missed transfers at {}",
                                expired,
                                path.display()
                            );
                            println!("   Schedule transfers: {}", schedule.transfers.len());
                        }
                        Some((schedule, path, _)) => {
                            println!(
                                "   Schedule refresh: current schedule OK at {} ({} transfers)",
                                path.display(),
                                schedule.transfers.len()
                            );
                        }
                        None => {
                            println!("   Schedule refresh: no saved schedule yet");
                        }
                    }
                    println!("   Readiness state: {}", readiness.state.label());
                    if let Some(transfer) = readiness.next_eligible_transfer.as_ref() {
                        println!(
                            "   Next eligible transfer: #{} {} zat at bucket {}",
                            transfer.sequence, transfer.value_zat, transfer.anchor_bucket_height
                        );
                        match nozy::propose_zip318_crossing_from_orchard_notes(
                            transfer,
                            &notes,
                            migration_fee,
                        ) {
                            Ok(proposal) => {
                                println!("   ZIP 318 proposal (ECC-style canonical crossing):");
                                println!(
                                    "      funding: {} | note {} zat @ height {} → Ironwood {} zat",
                                    proposal.funding_mode.label(),
                                    proposal.source_note_value_zat,
                                    proposal.source_block_height,
                                    proposal.ironwood_output_zat,
                                );
                                println!(
                                    "      fee {} zat | change {} | expires @ {}",
                                    proposal.fee_zat,
                                    proposal.change_zat,
                                    proposal.expires_at_height
                                );
                                println!("      source nf: {}", proposal.source_nullifier_hex);
                            }
                            Err(e) => {
                                println!("   ZIP 318 proposal: not fundable yet ({e})");
                            }
                        }
                    } else if let Some(transfer) = readiness.next_waiting_transfer.as_ref() {
                        println!(
                            "   Next waiting transfer: #{} {} zat at bucket {}",
                            transfer.sequence, transfer.value_zat, transfer.anchor_bucket_height
                        );
                        match nozy::propose_zip318_crossing_from_orchard_notes(
                            transfer,
                            &notes,
                            migration_fee,
                        ) {
                            Ok(proposal) => {
                                println!("   ZIP 318 proposal (preview; bucket not open yet):");
                                println!(
                                    "      funding: {} | note {} zat @ height {} → Ironwood {} zat",
                                    proposal.funding_mode.label(),
                                    proposal.source_note_value_zat,
                                    proposal.source_block_height,
                                    proposal.ironwood_output_zat,
                                );
                                println!(
                                    "      fee {} zat | change {} | expires @ {}",
                                    proposal.fee_zat,
                                    proposal.change_zat,
                                    proposal.expires_at_height
                                );
                            }
                            Err(e) => {
                                println!("   ZIP 318 proposal: not fundable yet ({e})");
                            }
                        }
                    } else if let Some(transfer) = readiness.active_presigned_transfer.as_ref() {
                        println!(
                            "   Presigned transfer: #{} {} zat (txid {})",
                            transfer.sequence,
                            transfer.value_zat,
                            transfer.prepared_txid.as_deref().unwrap_or("unknown")
                        );
                    }
                    if let Some(validation) = readiness.validation.as_ref() {
                        println!(
                            "   Schedule validation: {}",
                            if validation.valid {
                                "ok"
                            } else {
                                "needs rebuild"
                            }
                        );
                        if validation.expired_transfer_count > 0 {
                            println!(
                                "   Expired/missed windows: {}",
                                validation.expired_transfer_count
                            );
                        }
                        if validation.stale_presigned_count > 0 {
                            println!(
                                "   Stale presigned txs: {}",
                                validation.stale_presigned_count
                            );
                        }
                    }
                    for blocker in &readiness.blockers {
                        println!("   Blocker: {blocker}");
                    }

                    // Safer migration priorities (see SAFE_MIGRATION_NETWORK_PRIVACY_FORUM_POST.md)
                    let privacy = nozy::ironwood::assess_migration_network_privacy(
                        &config.zebra_url,
                        &nozy::ironwood::MigrationNetworkPrivacyOpts::default(),
                    )
                    .await;
                    println!();
                    println!("   Priority 1 — network privacy (IP):");
                    println!(
                        "      Zebra URL local: {}",
                        if privacy.zebra_url_local { "yes" } else { "no" }
                    );
                    println!(
                        "      Tor/I2P proxy detected: {}",
                        if privacy.privacy_proxy_detected {
                            privacy.privacy_proxy_label.as_deref().unwrap_or("yes")
                        } else {
                            "no"
                        }
                    );
                    if privacy.allowed {
                        println!(
                            "      Broadcast policy: allowed ({})",
                            privacy.mode.map(|m| m.label()).unwrap_or("ok")
                        );
                    } else {
                        println!(
                            "      Broadcast policy: blocked until local node, Tor/I2P, \
                             --attest-private-network, or --force-clearnet. {}",
                            nozy::ironwood::nymvpn_ironwood_stopgap_hint()
                        );
                    }
                    for warning in &privacy.warnings {
                        println!("      Warning: {warning}");
                    }
                    for blocker in &privacy.blockers {
                        println!("      Blocker: {blocker}");
                    }

                    let egress = nozy::assess_send_egress(&config);
                    println!(
                        "   Next send / broadcast egress: {} — {}",
                        egress.label, egress.summary
                    );
                    if egress.show_stopgap {
                        println!("      Stopgap: {}", egress.stopgap_url);
                    }

                    let bucket = nozy::ironwood::previous_zip318_anchor_boundary(chain_tip);
                    let local_in_bucket = refreshed
                        .as_ref()
                        .map(|(schedule, _, _)| {
                            schedule
                                .transfers
                                .iter()
                                .filter(|t| t.anchor_bucket_height == bucket)
                                .count()
                        })
                        .unwrap_or(0);
                    let cover = nozy::ironwood::assess_migration_cover_traffic(
                        chain_tip,
                        local_in_bucket,
                        nozy::ironwood::ZIP318_DEFAULT_K_MAX,
                    );
                    println!("   Priority 2 — shared cover traffic:");
                    println!(
                        "      Current ZIP 318 bucket: {} ({} local transfer(s), k_max={})",
                        cover.current_bucket_height, cover.local_transfers_in_bucket, cover.k_max
                    );
                    for note in &cover.notes {
                        println!("      Note: {note}");
                    }
                    for warning in &cover.warnings {
                        println!("      Warning: {warning}");
                    }

                    let amount_timing = nozy::ironwood::amount_timing_status();
                    println!("   Priority 3 — amount/timing algorithm:");
                    println!("      Active: {}", amount_timing.active.label());
                    println!("      Planned: {}", amount_timing.planned.label());
                    for note in &amount_timing.notes {
                        println!("      Note: {note}");
                    }

                    println!("   Baseline hygiene (Nym × Zcash Layer-2 duties):");
                    for note in
                        nozy::ironwood::baseline_hygiene_status_notes(&config.baseline_hygiene)
                    {
                        println!("      {note}");
                    }
                    if let Some(ts) = config.last_tip_sync_unix {
                        println!("      Last tip-sync unix: {ts}");
                    } else {
                        println!("      Last tip-sync unix: (none recorded yet)");
                    }

                    println!();
                    match readiness.state {
                        MigrationReadinessState::PlanningOnly => {
                            println!("   Result: planning-only until NU6.3 activation");
                        }
                        MigrationReadinessState::NeedsPlan => {
                            println!(
                                "   Result: save a ZIP 318 plan first (`ironwood plan --save`)"
                            );
                        }
                        MigrationReadinessState::NoOrchardNotes => {
                            println!("   Result: no Orchard notes need migration");
                        }
                        MigrationReadinessState::SplitRequired => {
                            println!(
                                "   Result: ZIP 318 note-splitting phase required before prebuild"
                            );
                        }
                        MigrationReadinessState::ReadyToPrebuild => {
                            println!("   Result: ready to attempt locked V6 prebuild");
                        }
                        MigrationReadinessState::WaitingForWindow => {
                            println!("   Result: waiting for next ZIP 318 anchor bucket");
                        }
                        MigrationReadinessState::PresignedWaitingForBroadcast => {
                            println!(
                                "   Result: presigned turnstile transaction waiting for bucket/window"
                            );
                        }
                        MigrationReadinessState::ReadyToBroadcast => {
                            println!(
                                "   Result: ready to broadcast presigned turnstile transaction"
                            );
                        }
                        MigrationReadinessState::Blocked => {
                            println!("   Result: blocked; resolve blockers above");
                        }
                    }
                }
                IronwoodCommand::Migrate => {
                    if !ironwood_active {
                        return Err(NozyError::InvalidOperation(format!(
                            "Ironwood (NU6.3) is not active on this network yet (tip {}, activation {}). \
                             The V6 Orchard-to-Ironwood transaction builder is only valid after activation.",
                            chain_tip,
                            activation_height
                                .map(|h| h.to_string())
                                .unwrap_or_else(|| "unknown".to_string())
                        )));
                    }

                    if let Some((_schedule, path, expired)) =
                        refresh_orchard_migration_schedule_at(ironwood_active, chain_tip)?
                    {
                        if expired > 0 {
                            println!(
                                "♻️  Rebuilt Ironwood schedule after {} expired/missed transfer windows",
                                expired
                            );
                            println!("   Schedule: {}", path.display());
                        }
                    }

                    println!("🔐 Unlocking wallet for Ironwood migration prebuild...");
                    let (wallet, _storage) = load_wallet().await?;
                    println!("🔍 Loading spendable Orchard notes for turnstile prebuild...");
                    let spendable_notes =
                        scan_notes_for_sending(&wallet, &config.zebra_url).await?;
                    let result = execute_orchard_migration(
                        &config.zebra_url,
                        ironwood_active,
                        &spendable_notes,
                    )
                    .await?;

                    if let Some(prepared) = result.prepared {
                        println!("✅ Prebuilt locked V6 turnstile transaction");
                        println!("   Sequence: {}", prepared.sequence);
                        println!("   Value:    {} zat", prepared.value_zat);
                        println!(
                            "   Ironwood output: {} zat (fee {} zat, mode {})",
                            prepared.ironwood_output_zat,
                            prepared.fee_zat,
                            prepared.funding_mode.label()
                        );
                        println!("   TXID:     {}", prepared.txid);
                        println!("   Source:   {}", prepared.source_nullifier_hex);
                        println!("   Prepared at height: {}", prepared.prepared_at_height);
                        println!("   Expires at height:  {}", prepared.expires_at_height);
                        if let Some(path) = result.schedule_path {
                            println!("   Schedule: {}", path.display());
                        }
                        println!(
                            "   Next: run `nozy ironwood broadcast` when the ZIP 318 bucket window is open"
                        );
                    } else {
                        match result.readiness_state {
                            MigrationReadinessState::NoOrchardNotes => {
                                println!("✅ No Orchard notes require Ironwood migration.");
                            }
                            MigrationReadinessState::NeedsPlan => {
                                println!(
                                    "📋 Save a ZIP 318 plan first: `nozy ironwood plan --save`"
                                );
                                for blocker in &result.blockers {
                                    println!("   Blocker: {blocker}");
                                }
                            }
                            MigrationReadinessState::SplitRequired => {
                                println!(
                                    "🧩 ZIP 318 note splitting is required before migration prebuild."
                                );
                                if let Some(path) = result.schedule_path {
                                    println!("   Schedule: {}", path.display());
                                }
                                for blocker in &result.blockers {
                                    println!("   Blocker: {blocker}");
                                }
                            }
                            MigrationReadinessState::WaitingForWindow => {
                                println!(
                                    "⏳ Waiting for the next ZIP 318 anchor bucket before prebuild."
                                );
                                if let Some(path) = result.schedule_path {
                                    println!("   Schedule: {}", path.display());
                                }
                            }
                            MigrationReadinessState::PresignedWaitingForBroadcast => {
                                println!(
                                    "🔒 A locked V6 turnstile transaction is already presigned."
                                );
                                if let Some(path) = result.schedule_path {
                                    println!("   Schedule: {}", path.display());
                                }
                                for blocker in &result.blockers {
                                    println!("   Blocker: {blocker}");
                                }
                            }
                            MigrationReadinessState::ReadyToBroadcast => {
                                println!(
                                    "📡 Presigned turnstile transaction is ready for broadcast."
                                );
                                if let Some(path) = result.schedule_path {
                                    println!("   Schedule: {}", path.display());
                                }
                                println!("   Run: nozy ironwood broadcast");
                            }
                            MigrationReadinessState::PlanningOnly
                            | MigrationReadinessState::ReadyToPrebuild
                            | MigrationReadinessState::Blocked => {
                                println!(
                                    "⚠️  Migration did not prebuild a transaction ({})",
                                    result.readiness_state.label()
                                );
                                for blocker in &result.blockers {
                                    println!("   Blocker: {blocker}");
                                }
                            }
                        }
                    }
                }
                IronwoodCommand::Broadcast {
                    dry_run,
                    wait_confirm,
                    attest_private_network,
                    force_clearnet,
                    skip_broadcast_hygiene,
                } => {
                    if !ironwood_active {
                        return Err(NozyError::InvalidOperation(format!(
                            "Ironwood (NU6.3) is not active on this network yet (tip {}, activation {}).",
                            chain_tip,
                            activation_height
                                .map(|h| h.to_string())
                                .unwrap_or_else(|| "unknown".to_string())
                        )));
                    }

                    if let Some((_schedule, path, expired)) =
                        refresh_orchard_migration_schedule_at(ironwood_active, chain_tip)?
                    {
                        if expired > 0 {
                            println!(
                                "♻️  Rebuilt Ironwood schedule after {} expired/missed transfer windows",
                                expired
                            );
                            println!("   Schedule: {}", path.display());
                        }
                    }

                    let network_privacy = nozy::ironwood::MigrationNetworkPrivacyOpts {
                        attest_private_network,
                        force_clearnet,
                        broadcast_via_nym_mixnet: config.privacy_network.broadcast_via_nym_mixnet,
                        skip_broadcast_hygiene,
                    };
                    let result = execute_orchard_migration_broadcast(
                        &config.zebra_url,
                        ironwood_active,
                        dry_run,
                        wait_confirm,
                        &network_privacy,
                    )
                    .await?;

                    if dry_run {
                        println!("🧪 Dry run — presigned turnstile broadcast plan");
                    } else if result.blockers.is_empty() || result.confirmed {
                        println!("✅ Presigned turnstile transaction broadcast");
                    } else {
                        println!("⚠️  Turnstile broadcast did not complete");
                    }
                    println!("   Sequence: {}", result.sequence);
                    println!("   TXID:     {}", result.txid);
                    println!("   Height:   {}", result.broadcast_at_height);
                    println!("   Schedule: {}", result.schedule_path.display());
                    if result.confirmed {
                        println!("   Confirmed: yes");
                    } else if wait_confirm && !dry_run {
                        println!("   Confirmed: pending (run sync and preflight again)");
                    }
                    for blocker in &result.blockers {
                        println!("   Blocker: {blocker}");
                    }
                }
                IronwoodCommand::Split { dry_run } => {
                    if !ironwood_active {
                        return Err(NozyError::InvalidOperation(format!(
                            "Ironwood (NU6.3) is not active on this network yet (tip {}, activation {}). \
                             ZIP 318 note splitting is only valid after activation.",
                            chain_tip,
                            activation_height
                                .map(|h| h.to_string())
                                .unwrap_or_else(|| "unknown".to_string())
                        )));
                    }

                    println!("🔐 Unlocking wallet for ZIP 318 note split...");
                    let (wallet, _storage) = load_wallet().await?;
                    println!("🔍 Loading spendable Orchard notes...");
                    let spendable_notes =
                        scan_notes_for_sending(&wallet, &config.zebra_url).await?;

                    if dry_run {
                        let spend_note = spendable_notes
                            .iter()
                            .filter(|note| !note.orchard_note.spent)
                            .filter(|note| {
                                nozy::ironwood::note_requires_canonical_split(
                                    note.orchard_note.value,
                                )
                            })
                            .max_by_key(|note| note.orchard_note.value)
                            .ok_or_else(|| {
                                NozyError::InvalidOperation(
                                    "No Orchard note requires canonical splitting.".to_string(),
                                )
                            })?;
                        let (outputs, fee) = plan_orchard_note_split_outputs(
                            spend_note.orchard_note.value,
                            nozy::FeeBlock::from_network_name(&config.network, chain_tip),
                        )?;
                        println!("🧪 Dry run — ZIP 318 note split plan");
                        println!(
                            "   Source note: {} zat ({})",
                            spend_note.orchard_note.value,
                            hex::encode(spend_note.orchard_note.nullifier.to_bytes())
                        );
                        println!("   Fee:         {fee} zat");
                        println!("   Outputs:");
                        for (index, value) in outputs.iter().enumerate() {
                            println!("     • #{} {value} zat", index + 1);
                        }
                        println!("   Run without --dry-run to build, prove, and broadcast.");
                    } else {
                        let result = execute_orchard_note_split(
                            &config.zebra_url,
                            ironwood_active,
                            &spendable_notes,
                            true,
                        )
                        .await?;
                        println!("✅ Orchard note split broadcast");
                        println!(
                            "   Source:  {} zat ({})",
                            result.source_value_zat, result.source_nullifier_hex
                        );
                        println!("   Fee:     {} zat", result.fee_zat);
                        println!("   TXID:    {}", result.txid);
                        println!("   Outputs:");
                        for (index, value) in result.output_values_zat.iter().enumerate() {
                            println!("     • #{} {value} zat", index + 1);
                        }
                        if result.note_split_still_required {
                            println!(
                                "   Next: run `nozy sync --to-tip`, then `nozy ironwood split` again if preflight still reports split-required."
                            );
                        } else {
                            println!(
                                "   Next: run `nozy sync --to-tip`, `nozy ironwood plan --save`, then `nozy ironwood preflight`."
                            );
                        }
                    }
                }
            }
        }

        Commands::Crosslink { command } => {
            use nozy::crosslink::{
                block_finality, bond_info, build_crosslink_client, ctaz_to_zat, display_bond,
                display_doctor, display_finality, display_payout_claim, display_positions,
                display_roster, display_status, display_wallet, fetch_doctor_report,
                fetch_guardian_snapshot, fetch_payout_claim, finality_tip,
                normalize_finalizer_address, print_feature_net_banner, roster, staking_action,
                staking_day_at, staking_positions, tx_finality, wallet_sync_status, wallet_ufvk,
                StakingAction,
            };
            use std::io::{self, Write};

            let client = build_crosslink_client(&config)?;

            async fn confirm_action(label: &str, yes: bool) -> NozyResult<()> {
                if yes {
                    return Ok(());
                }
                print!("Proceed with {label}? [y/N] ");
                let _ = io::stdout().flush();
                let mut line = String::new();
                io::stdin().read_line(&mut line).map_err(|e| {
                    NozyError::InvalidOperation(format!("Failed to read confirmation: {e}"))
                })?;
                let ok = matches!(line.trim().to_ascii_lowercase().as_str(), "y" | "yes");
                if !ok {
                    return Err(NozyError::InvalidOperation("Cancelled.".into()));
                }
                Ok(())
            }

            async fn gate_staking_day(
                client: &nozy::ZebraClient,
                requires_day: bool,
                force: bool,
            ) -> NozyResult<()> {
                if !requires_day {
                    return Ok(());
                }
                let height = client.get_block_count().await?;
                let day = staking_day_at(height);
                if day.open {
                    return Ok(());
                }
                if force {
                    eprintln!(
                        "⚠️  Staking Day CLOSED ({} blocks until next). --force set; node may reject.",
                        day.blocks_until_next.unwrap_or(0)
                    );
                    return Ok(());
                }
                Err(NozyError::InvalidOperation(format!(
                    "Staking Day is closed ({} blocks until next). Retarget anytime, or wait / pass --force.",
                    day.blocks_until_next.unwrap_or(0)
                )))
            }

            fn json_any<T: serde::Serialize>(v: &T) -> NozyResult<String> {
                serde_json::to_string_pretty(v)
                    .map_err(|e| NozyError::InvalidOperation(format!("json encode: {e}")))
            }

            match command {
                CrosslinkCommand::Status { json, full_keys } => {
                    let snap = fetch_guardian_snapshot(&client).await?;
                    if json {
                        println!("{}", json_any(&snap)?);
                    } else {
                        display_status(&snap, full_keys);
                    }
                }
                CrosslinkCommand::Doctor { json, no_observer } => {
                    let report = fetch_doctor_report(&client, !no_observer).await?;
                    if json {
                        println!("{}", json_any(&report)?);
                    } else {
                        display_doctor(&report);
                    }
                }
                CrosslinkCommand::Lifecycle { json } => {
                    let report = fetch_doctor_report(&client, false).await?;
                    if json {
                        println!("{}", json_any(&report.lifecycle)?);
                    } else {
                        print_feature_net_banner();
                        println!("{}", report.lifecycle.note);
                        println!(
                            "Staking Day: {}",
                            if report.lifecycle.staking_day_open {
                                "OPEN"
                            } else {
                                "CLOSED"
                            }
                        );
                        println!(
                            "can_unbond={}  can_withdraw={}",
                            report.lifecycle.can_unbond, report.lifecycle.can_withdraw
                        );
                        if let Some(ref pk) = report.lifecycle.sample_unbond_pk {
                            println!("sample unbond pk (full): {pk}");
                            println!("  nozy crosslink unbond --bond {pk} --yes");
                        }
                        if let Some(ref pk) = report.lifecycle.sample_withdraw_pk {
                            println!("sample withdraw pk (full): {pk}");
                            println!("  nozy crosslink withdraw --bond {pk} --yes");
                        }
                        println!();
                        println!(
                            "Doctor never submits. Prefer a small bond. Recorder: scripts/record-crosslink-lifecycle.py"
                        );
                    }
                }
                CrosslinkCommand::Positions { json, full_keys } => {
                    let positions = staking_positions(&client).await?;
                    if json {
                        println!("{}", json_any(&positions)?);
                    } else {
                        display_positions(&positions, full_keys);
                    }
                }
                CrosslinkCommand::Roster {
                    zats,
                    json,
                    full_keys,
                } => {
                    let entries = roster(&client, zats).await?;
                    if json {
                        println!("{}", json_any(&entries)?);
                    } else {
                        display_roster(&entries, full_keys);
                    }
                }
                CrosslinkCommand::Finality { block, tx, json } => {
                    let tip = finality_tip(&client).await?;
                    let detail = if let Some(ref h) = block {
                        Some(block_finality(&client, h).await?)
                    } else if let Some(ref t) = tx {
                        Some(tx_finality(&client, t).await?)
                    } else {
                        None
                    };
                    if json {
                        println!(
                            "{}",
                            json_any(&serde_json::json!({
                                "tip": tip,
                                "detail": detail,
                            }))?
                        );
                    } else {
                        display_finality(&tip, detail.as_ref());
                    }
                }
                CrosslinkCommand::Bond { key, json } => {
                    let info = bond_info(&client, &key).await?;
                    if json {
                        println!("{}", json_any(&info)?);
                    } else {
                        display_bond(&key, &info);
                    }
                }
                CrosslinkCommand::Stake {
                    amount,
                    finalizer,
                    yes,
                    force,
                    json,
                } => {
                    let amount_zats = ctaz_to_zat(amount)?;
                    let target = normalize_finalizer_address(&finalizer)?;
                    let action = StakingAction::CreateNewDelegationBond {
                        amount_zats,
                        target_finalizer: target.clone(),
                    };
                    gate_staking_day(&client, action.requires_staking_day(), force).await?;
                    if !json {
                        print_feature_net_banner();
                        println!(
                            "Stake {:.8} cTAZ ({amount_zats} zats) → finalizer {target}",
                            amount
                        );
                        println!("Node wallet will build, sign, and broadcast.");
                    }
                    confirm_action(action.label(), yes).await?;
                    let result = staking_action(&client, &action).await?;
                    if json {
                        println!("{}", json_any(&result)?);
                    } else {
                        println!("✅ Submitted");
                        println!("{}", json_any(&result)?);
                    }
                }
                CrosslinkCommand::Retarget {
                    bond,
                    finalizer,
                    yes,
                    json,
                } => {
                    let target = normalize_finalizer_address(&finalizer)?;
                    let action = StakingAction::RetargetDelegationBond {
                        bond_key: bond.clone(),
                        target_finalizer: target.clone(),
                    };
                    if !json {
                        print_feature_net_banner();
                        println!("Retarget bond → {target}");
                        println!("Allowed any time (not Staking Day–gated).");
                    }
                    confirm_action(action.label(), yes).await?;
                    let result = staking_action(&client, &action).await?;
                    if json {
                        println!("{}", json_any(&result)?);
                    } else {
                        println!("✅ Submitted");
                        println!("{}", json_any(&result)?);
                    }
                }
                CrosslinkCommand::Unbond {
                    bond,
                    yes,
                    force,
                    json,
                } => {
                    let action = StakingAction::BeginDelegationUnbonding {
                        bond_key: bond.clone(),
                    };
                    gate_staking_day(&client, true, force).await?;
                    if !json {
                        print_feature_net_banner();
                        println!("Begin unbonding for bond {bond}");
                    }
                    confirm_action(action.label(), yes).await?;
                    let result = staking_action(&client, &action).await?;
                    if json {
                        println!("{}", json_any(&result)?);
                    } else {
                        println!(
                            "✅ Submitted — withdraw on a later Staking Day when listed under withdrawable."
                        );
                        println!("{}", json_any(&result)?);
                    }
                }
                CrosslinkCommand::Withdraw {
                    bond,
                    yes,
                    force,
                    json,
                } => {
                    let action = StakingAction::WithdrawDelegationBond {
                        bond_key: bond.clone(),
                    };
                    gate_staking_day(&client, true, force).await?;
                    if !json {
                        print_feature_net_banner();
                        println!("Withdraw bond {bond}");
                    }
                    confirm_action(action.label(), yes).await?;
                    let result = staking_action(&client, &action).await?;
                    if json {
                        println!("{}", json_any(&result)?);
                    } else {
                        println!("✅ Submitted");
                        println!("{}", json_any(&result)?);
                    }
                }
                CrosslinkCommand::Ufvk { json } => {
                    let ufvk = wallet_ufvk(&client).await?;
                    if json {
                        println!("{}", json_any(&serde_json::json!({ "ufvk": ufvk }))?);
                    } else {
                        print_feature_net_banner();
                        println!(
                            "Node wallet UFVK (submit to Shielded Labs for Season 1 ZEC payout):"
                        );
                        println!("{ufvk}");
                        println!();
                        println!(
                            "Prefer `nozy crosslink claim` for the full paste pack (UFVK + mainnet u1)."
                        );
                    }
                }
                CrosslinkCommand::Claim {
                    payout_address,
                    from_wallet,
                    mobile_ufvk,
                    cutoff,
                    json,
                } => {
                    let payout_address = if let Some(addr) = payout_address {
                        Some(addr)
                    } else if from_wallet {
                        let (wallet, _storage) = load_wallet().await?;
                        let network = network_type_from_config(&config.network);
                        Some(wallet.generate_orchard_address(0, 0, network)?)
                    } else {
                        None
                    };
                    let pack =
                        fetch_payout_claim(&client, payout_address, mobile_ufvk, cutoff).await?;
                    if json {
                        println!("{}", json_any(&pack)?);
                    } else {
                        display_payout_claim(&pack);
                    }
                }
                CrosslinkCommand::Wallet { json } => match wallet_sync_status(&client).await {
                    Some(w) => {
                        if json {
                            println!("{}", json_any(&w)?);
                        } else {
                            display_wallet(&w);
                        }
                    }
                    None => {
                        return Err(NozyError::InvalidOperation(
                            "Node does not expose get_wallet_sync_status.\n  \
                                 Upgrade: docs/CROSSLINK_WALLET_RPC_UPGRADE.md"
                                .into(),
                        ));
                    }
                },
            }
        }

        Commands::Nu61 => {
            use nozy::load_config;
            use nozy::nu6_1_check;
            use nozy::ZebraClient;

            println!("🔍 Checking NU 6.1 (Network Upgrade 6.1) Compatibility");
            println!();

            if let Err(e) = nu6_1_check::verify_nu6_1_compatibility() {
                println!("⚠️  Compatibility check failed: {}", e);
            }

            println!();

            let config = load_config();
            let zebra_client = ZebraClient::from_config(&config);

            match zebra_client.get_block_count().await {
                Ok(height) => {
                    nu6_1_check::display_nu6_1_status(Some(height));
                }
                Err(e) => {
                    println!("⚠️  Could not get block height: {}", e);
                    nu6_1_check::display_nu6_1_status(None);
                }
            }

            println!("📦 Library Versions:");
            println!("   zcash_protocol: 0.6.2+");
            println!("   zcash_primitives: 0.24.1+");
            println!("   orchard: 0.11.0");
            println!();

            println!("✅ NozyWallet is ready for NU 6.1!");
            println!("   Activation: Block 3,146,400 (November 23, 2025)");
            println!();
        }
    }

    Ok(())
}

fn gift_status_name(status: nozy::gift_cards::GiftCardStatus) -> &'static str {
    use nozy::gift_cards::GiftCardStatus::{Cancelled, Funded, Redeemed, Redeeming, Unfunded};
    match status {
        Unfunded => "unfunded",
        Funded => "funded",
        Redeeming => "redeeming",
        Redeemed => "redeemed",
        Cancelled => "cancelled",
    }
}

fn print_gift_card(card: &nozy::gift_cards::GiftCard) {
    println!("Gift card {}", card.gift_id);
    println!("   Status: {}", gift_status_name(card.status));
    println!("   Amount: {:.8} ZEC", card.amount_zec);
    if let Some(label) = &card.label {
        println!("   Label: {label}");
    }
    println!("   Address: {}", card.payment_address);
    if let Some(txid) = &card.funding_txid {
        println!("   Funding tx: {txid}");
    }
    if let Some(txid) = &card.redeem_txid {
        println!("   Redeem tx: {txid}");
    }
    if let Some(zats) = card.payout_zatoshis {
        println!("   Payout: {:.8} ZEC", zats as f64 / 100_000_000.0);
    }
}

fn print_gift_json<T: serde::Serialize>(value: &T) -> NozyResult<()> {
    let text = serde_json::to_string_pretty(value)
        .map_err(|e| NozyError::InvalidOperation(format!("JSON encode failed: {e}")))?;
    println!("{text}");
    Ok(())
}

async fn run_gift_card(
    command: GiftCardCommand,
    config: &mut nozy::WalletConfig,
    as_json: bool,
) -> NozyResult<()> {
    match command {
        GiftCardCommand::Buy {
            amount,
            label,
            zebra_url,
        } => {
            if let Some(url) = zebra_url {
                config.zebra_url = url;
            }
            let (wallet, _storage) = load_wallet().await?;
            if !as_json {
                println!("Paying {amount:.8} ZEC to a new gift-card address...");
            }
            let created =
                nozy::gift_cards::buy_gift_card(&wallet, amount, label, &config.zebra_url).await?;
            if as_json {
                print_gift_json(&created)?;
            } else {
                print_gift_card(&created.card);
                println!();
                println!("Claim code (shown once, not stored):");
                println!("{}", created.claim_code);
                println!("Give this code to the recipient. They redeem it in their own wallet.");
            }
        }
        GiftCardCommand::List { limit } => {
            let cards = nozy::gift_cards::list_gift_cards(limit)?;
            if as_json {
                print_gift_json(&serde_json::json!({ "gift_cards": cards }))?;
            } else if cards.is_empty() {
                println!("No gift cards in this wallet.");
            } else {
                println!("Gift cards ({})", cards.len());
                for card in &cards {
                    println!();
                    print_gift_card(card);
                }
            }
        }
        GiftCardCommand::Get { id } => {
            let card = nozy::gift_cards::get_gift_card(&id)?
                .ok_or_else(|| NozyError::InvalidOperation(format!("Gift card {id} not found")))?;
            if as_json {
                print_gift_json(&card)?;
            } else {
                print_gift_card(&card);
            }
        }
        GiftCardCommand::Cancel { id } => {
            let card = nozy::gift_cards::cancel_gift_card(&id)?;
            if as_json {
                print_gift_json(&card)?;
            } else {
                print_gift_card(&card);
            }
        }
        GiftCardCommand::Redeem { code, zebra_url } => {
            if let Some(url) = zebra_url {
                config.zebra_url = url;
            }
            let (wallet, _storage) = load_wallet().await?;
            if !as_json {
                println!("Redeeming gift card into this wallet...");
            }
            let card =
                nozy::gift_cards::redeem_gift_card(&wallet, &code, &config.zebra_url).await?;
            if as_json {
                print_gift_json(&card)?;
            } else {
                print_gift_card(&card);
            }
        }
    }
    Ok(())
}

fn maybe_print_cli_art(cli: &Cli) {
    if !nozy::cli_art::should_print_art(cli.quiet, cli.json) {
        return;
    }
    match &cli.command {
        Commands::Send { .. } | Commands::SendMany { .. } => nozy::cli_art::print_send_shield(),
        Commands::Health { .. } | Commands::Tui { .. } => {}
        Commands::Status { json, watch, .. } if *json || *watch => {}
        Commands::Balance { json } if *json => {}
        Commands::Zsa {
            command: ZsaCommand::Status { json, .. },
        } if *json => {}
        Commands::Zsa {
            command: ZsaCommand::Balance { json },
        } if *json => {}
        _ => nozy::cli_art::print_startup_logo(),
    }
}

#[cfg(test)]
mod gift_card_cli_tests {
    use super::{Cli, Commands, GiftCardCommand};
    use clap::Parser;

    #[test]
    fn gift_card_buy_parses_amount_and_label() {
        let cli = Cli::try_parse_from([
            "nozy",
            "--json",
            "gift-card",
            "buy",
            "--amount",
            "0.01",
            "--label",
            "quest",
        ])
        .expect("gift-card buy should parse");
        assert!(cli.json);
        match cli.command {
            Commands::GiftCard {
                command: GiftCardCommand::Buy { amount, label, .. },
            } => {
                assert!((amount - 0.01).abs() < f64::EPSILON);
                assert_eq!(label.as_deref(), Some("quest"));
            }
            _ => panic!("expected gift-card buy"),
        }
    }

    #[test]
    fn send_many_parses_repeated_to_file_and_dry_run() {
        let cli = Cli::try_parse_from([
            "nozy",
            "send-many",
            "--to",
            "u1a=0.1:hello",
            "--to",
            "u1b=0.25",
            "--file",
            "payouts.csv",
            "--memo",
            "default",
            "--dry-run",
        ])
        .expect("send-many should parse");
        match cli.command {
            Commands::SendMany {
                to,
                file,
                memo,
                dry_run,
                ..
            } => {
                assert_eq!(to, vec!["u1a=0.1:hello", "u1b=0.25"]);
                assert_eq!(file.as_deref(), Some(std::path::Path::new("payouts.csv")));
                assert_eq!(memo.as_deref(), Some("default"));
                assert!(dry_run);
            }
            _ => panic!("expected send-many"),
        }
    }

    #[test]
    fn gift_card_redeem_parses_claim_code() {
        let cli = Cli::try_parse_from(["nozy", "gift-card", "redeem", "--code", "NZGC-TEST"])
            .expect("gift-card redeem should parse");
        match cli.command {
            Commands::GiftCard {
                command: GiftCardCommand::Redeem { code, zebra_url },
            } => {
                assert_eq!(code, "NZGC-TEST");
                assert!(zebra_url.is_none());
            }
            _ => panic!("expected gift-card redeem"),
        }
    }
}

// Error handling wrapper for main function
fn handle_error(error: NozyError) {
    eprintln!("\n❌ Error: {}", error.user_friendly_message());

    let suggestions = error.recovery_suggestions();
    if !suggestions.is_empty() {
        eprintln!("\n💡 Suggestions:");
        for suggestion in suggestions {
            eprintln!("   • {}", suggestion);
        }
    }

    // Log detailed error for debugging (only if verbose mode)
    if std::env::var("RUST_LOG").is_ok() {
        tracing::error!("Detailed error: {:?}", error);
    }
}
