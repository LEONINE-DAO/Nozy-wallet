// ============================================================
// WASM-safe modules (available on all targets)
// ============================================================
pub mod address_network;
pub mod error;
pub mod fee_policy;
#[cfg(feature = "native")]
pub mod frost_spend;
pub mod groth16_prover_simple;
pub mod hd_wallet;
pub mod input_validation;
pub mod key_management;
pub mod nu8;
pub mod privacy;
pub mod safe_display;
#[cfg(feature = "native")]
pub mod secret_keys;
pub mod signed_message;
pub mod traits;
pub mod transactions;
pub mod version_info;

// ============================================================
// Native-only modules (filesystem, networking, CLI, threading)
// ============================================================
#[cfg(feature = "native")]
pub mod address_book;
#[cfg(feature = "native")]
pub mod benchmarks;
#[cfg(feature = "native")]
pub mod block_parser;
#[cfg(feature = "native")]
pub mod bridge;
#[cfg(feature = "native")]
pub mod cache;
#[cfg(feature = "native")]
pub mod cli_art;
#[cfg(feature = "native")]
pub mod cli_helpers;
#[cfg(feature = "native")]
pub mod config;
#[cfg(feature = "native")]
pub mod crosslink;
#[cfg(feature = "native")]
pub mod deposit_addresses;
#[cfg(feature = "native")]
pub mod gift_cards;
#[cfg(feature = "native")]
pub mod grpc_client;
#[cfg(feature = "native")]
pub mod ironwood;
#[cfg(feature = "native")]
pub mod ironwood_tree_codec;
#[cfg(feature = "native")]
pub mod ironwood_tx;
#[cfg(feature = "native")]
pub mod ironwood_witness;
#[cfg(feature = "native")]
pub mod keystone;
#[cfg(feature = "native")]
pub mod lite_ops;
#[cfg(feature = "native")]
pub mod lite_tui;
#[cfg(feature = "native")]
pub mod local_analytics;
#[cfg(feature = "native")]
pub mod lwd_gift;
#[cfg(feature = "native")]
pub mod merchant_invoices;
#[cfg(feature = "native")]
pub mod monero;
#[cfg(feature = "native")]
pub mod monero_zk_verifier;
#[cfg(feature = "native")]
pub mod note_index;
#[cfg(feature = "native")]
pub mod note_sync;
#[cfg(feature = "native")]
pub mod notes;
#[cfg(feature = "native")]
pub mod notes_vault;
#[cfg(feature = "native")]
pub mod nu6_1_check;
#[cfg(feature = "native")]
pub mod nym_dvpn_sync;
#[cfg(feature = "native")]
pub mod nym_mixnet_broadcast;
#[cfg(feature = "native")]
pub mod nym_vpn_app;
#[cfg(feature = "native")]
pub mod orchard_chain_tree;
#[cfg(feature = "native")]
pub mod orchard_compact_scan;
#[cfg(feature = "native")]
pub mod orchard_tree_codec;
#[cfg(feature = "native")]
pub mod orchard_tx;
#[cfg(feature = "native")]
pub mod orchard_witness;
#[cfg(feature = "native")]
pub mod paths;
#[cfg(any(feature = "native", feature = "signer"))]
pub mod pczt_airgap;
#[cfg(feature = "native")]
pub mod pilot_metrics;
#[cfg(feature = "native")]
pub mod privacy_network;
#[cfg(feature = "native")]
pub mod privacy_ui;
#[cfg(feature = "native")]
pub mod progress;
#[cfg(feature = "native")]
pub mod proving;
pub mod received_memo;
#[cfg(feature = "native")]
pub mod rpc_test;
#[cfg(any(feature = "native", feature = "signer"))]
pub mod sapling_keys;
#[cfg(feature = "native")]
pub mod sapling_scan;
#[cfg(feature = "native")]
pub mod sapling_tree_codec;
#[cfg(feature = "native")]
pub mod sapling_tx;
#[cfg(feature = "native")]
pub mod sapling_witness;
#[cfg(feature = "native")]
pub mod scan_log;
#[cfg(feature = "secret-network")]
pub mod secret;
#[cfg(feature = "native")]
pub mod send_egress;
#[cfg(feature = "native")]
pub mod send_readiness;
pub mod shielded_pool;
#[cfg(feature = "native")]
pub mod storage;
#[cfg(feature = "native")]
pub mod swap;
#[cfg(feature = "native")]
pub mod sync_status;
#[cfg(test)]
pub mod tests;
#[cfg(feature = "native")]
pub mod transaction_builder;
#[cfg(feature = "native")]
pub mod transaction_history;
#[cfg(feature = "native")]
pub mod transaction_tracker;
#[cfg(feature = "native")]
pub mod transparent_to_shielded;
#[cfg(feature = "native")]
pub mod tx_lifecycle;
#[cfg(feature = "native")]
pub mod vote_export;
pub mod vote_sign;
#[cfg(feature = "native")]
pub mod wallet_profiles;
#[cfg(feature = "native")]
pub mod wallet_sync;
#[cfg(feature = "native")]
pub mod zeaking_adapter;
#[cfg(feature = "native")]
pub mod zebra_integration;
#[cfg(feature = "native")]
pub mod zebra_tree_rpc;
#[cfg(feature = "native")]
pub mod zip321;
#[cfg(feature = "native")]
pub mod zk_cosmwasm_claim;
#[cfg(feature = "native")]
pub mod zns;
#[cfg(feature = "native")]
pub mod zsa;

// ============================================================
// WASM-safe re-exports
// ============================================================
pub use error::{NozyError, NozyResult};
pub use fee_policy::{
    estimate_orchard_batch_fee_zatoshis, estimate_orchard_send_fee_zatoshis, fee_zatoshis,
    is_expiry_consensus_error, pilot_expiry_height, pilot_transaction_expired, FeeBlock,
    OrchardSendFeeShape, PilotSendOptions, NOZY_WALLET_PRIORITY_FEE, PILOT_EXPIRY_DELTA_BLOCKS,
    PILOT_EXPIRY_MAX_REBUILD_ATTEMPTS, PRIORITY_MULTIPLIER, ZIP2009_MAINNET_ACTIVATION_HEIGHT,
    ZIP2009_MARGINAL_FEE_ZATOSHIS,
};
pub use hd_wallet::HDWallet;
pub use transactions::{SignedTransaction, TransactionBuilder, TransactionDetails};
pub use version_info::{RELEASE_CODENAME, RELEASE_VERSION, VERSION_DISPLAY};

// ============================================================
// Native-only re-exports
// ============================================================
#[cfg(feature = "native")]
pub use address_book::{AddressBook, AddressEntry};
#[cfg(feature = "native")]
pub use block_parser::BlockParser;
#[cfg(feature = "native")]
pub use bridge::{
    AddressTracker, ChurnManager, ChurnRecommendation, PrivacyCheckResult, PrivacyValidator,
    StoredSwap, SwapStorage,
};
#[cfg(feature = "native")]
pub use cli_helpers::{
    build_and_broadcast_batch_transaction, cached_unspent_balance_zatoshis,
    estimate_transaction_fee, estimate_transaction_fee_for_send, format_insufficient_funds_message,
    is_insufficient_funds_error, is_zebra_unavailable_error, parse_batch_payment_file,
    parse_batch_payment_spec, scan_notes_for_sending, wallet_balance_snapshot,
    zebra_connect_api_code, BatchPaymentInput, WalletBalanceSnapshot,
};
#[cfg(feature = "native")]
pub use config::{
    load_config, save_config, update_last_scan_height, update_last_tip_sync_unix, WalletConfig,
    WalletRole,
};
#[cfg(feature = "native")]
pub use config::{BackendKind, Protocol};
#[cfg(feature = "native")]
pub use ironwood::{
    amount_timing_status, assess_migration_cover_traffic, assess_migration_network_privacy,
    assess_orchard_migration_readiness, baseline_hygiene_status_notes, build_schedule_from_plan,
    display_ironwood_status, execute_orchard_migration, execute_orchard_migration_broadcast,
    execute_orchard_note_split, fetch_pool_balances, flatten_canonical_denomination_zatoshis,
    ironwood_migration_schedule_path, ironwood_user_notices, is_ironwood_active,
    load_orchard_migration_schedule, note_requires_canonical_split, nu6_3_activation_height,
    orchard_only_send_blocker, plan_orchard_migration, plan_orchard_migration_at,
    plan_orchard_note_split_outputs, presigned_transfer_broadcastable,
    previous_zip318_anchor_boundary, propose_zip318_crossing,
    propose_zip318_crossing_from_orchard_notes, refresh_orchard_migration_schedule_at,
    require_migration_network_privacy, safer_migration_status_snapshot,
    save_orchard_migration_plan_at, save_orchard_migration_schedule,
    select_canonical_zip318_funding, select_zooko_round_amount, selected_amount_timing_algorithm,
    validate_orchard_migration_schedule, zebra_client_for_migration_broadcast,
    AmountTimingAlgorithm, BaselineHygieneConfig, IronwoodUserNotices, IronwoodWalletStatus,
    MigrationBroadcastResult, MigrationExecutionResult, MigrationNetworkPrivacyOpts,
    MigrationPlanSummary, MigrationReadinessReport, MigrationReadinessState, MigrationSchedule,
    MigrationScheduleValidation, MigrationScheduledTransfer, MigrationTransferStatus,
    OrchardNoteSplitResult, PreparedMigrationTransaction, SaferMigrationStatusSnapshot,
    Zip318CrossingProposal, Zip318FundingMode, IRONWOOD_ACTIVATION_FREEZE_NOTICE,
    IRONWOOD_MIGRATION_PRIVACY_WARNINGS, MIGRATION_SCHEDULE_VERSION,
    NU6_3_MAINNET_ACTIVATION_HEIGHT, NU6_3_MAINNET_ACTIVATION_TARGET,
    NU6_3_MAINNET_DEPLOYMENT_TARGET, NU6_3_TESTNET_ACTIVATION_TARGET,
    NU6_3_TESTNET_DEPLOYMENT_TARGET, ORCHARD_ONLY_SENDS_DISABLED_AFTER_IRONWOOD,
    ZIP318_DEFAULT_K_MAX, ZIP318_TRANSFER_EXPIRY_BLOCKS, ZOOKO_RESIDUAL_ABANDON_ZAT,
};
#[cfg(feature = "native")]
pub use ironwood_tx::{
    build_batch_ironwood_spend, build_single_ironwood_spend,
    rebuild_ironwood_witnesses_from_discovery, refresh_ironwood_cached_witnesses_to_tip,
    select_single_ironwood_spend_note, warm_ironwood_proving_key, IronwoodWitnessProvider,
    ZebraJsonRpcIronwoodWitnessProvider,
};
#[cfg(feature = "native")]
pub use keystone::{
    build_keystone_send_pczt, clear_pending_send, decode_pczt_ur_frames, encode_pczt_ur_frames,
    export_ufvk_from_wallet, extract_signed_tx_from_pczt_bytes, load_pending_send,
    orchard_spending_key_from_wallet, prepared_send_from_build, redact_pczt_for_signer,
    save_pending_send, sign_pczt_orchard_spends, unwrap_pczt_cbor, validate_ufvk, wrap_pczt_cbor,
    KeystoneExtractedTx, KeystonePcztBuild, KeystonePreparedSend, KeystoneWalletConfig,
    DEFAULT_UR_FRAGMENT_SIZE, UR_TYPE_ZCASH_PCZT,
};
#[cfg(feature = "native")]
pub use lite_ops::{
    balance_to_json, gather_health_report, print_health_human, sync_to_json, LiteBalanceJson,
    LiteHealthReport, LiteSyncJson, DEFAULT_MAX_SCAN_GAP,
};
#[cfg(feature = "native")]
pub use lite_tui::run_status_tui;
#[cfg(feature = "native")]
pub use monero::{
    MoneroRpcClient, MoneroTransactionRecord, MoneroTransactionStatus, MoneroTransactionStorage,
    MoneroWallet,
};
#[cfg(feature = "native")]
pub use monero_zk_verifier::{MoneroZkVerifier, VerificationLevel, VerificationResult};
#[cfg(feature = "native")]
pub use note_index::NoteIndex;
#[cfg(feature = "native")]
pub use note_sync::{NoteSyncManager, SyncResult};
#[cfg(feature = "native")]
pub use notes::{
    load_spendable_notes_from_wallet, load_wallet_notes, mark_wallet_notes_spent_by_nullifier_hex,
    mark_wallet_notes_spent_from_spendables, merge_scanned_notes,
    missing_scanned_nullifiers_after_merge, note_cache_integrity,
    reconcile_wallet_spends_from_local_state, release_wallet_notes_by_nullifier_hex,
    save_wallet_notes, wallet_unspent_balance_zatoshis, NoteCacheIntegrity, NoteScanResult,
    NoteScanner, OrchardNote, SerializableOrchardNote, SpendableNote,
};
#[cfg(feature = "native")]
pub use orchard_compact_scan::{
    scan_orchard_wallet_from_compact_store, OrchardCompactScanProgress, OrchardCompactScanStats,
};
#[cfg(feature = "native")]
pub use orchard_tx::{
    resolve_covering_batch_send, select_single_spend_note, warm_orchard_proving_key,
    OrchardBuiltSpend, OrchardTransactionBuilder, OrchardWitnessProvider, PaymentOutput,
    ZebraJsonRpcOrchardWitnessProvider,
};
#[cfg(feature = "native")]
pub use paths::{
    get_wallet_base_dir, get_wallet_config_dir, get_wallet_config_path, get_wallet_data_dir,
    get_wallet_data_path, resolve_allowlisted_user_path, resolve_wallet_scoped_db_path,
    with_wallet_data_dir,
};
#[cfg(feature = "native")]
pub use rpc_test::RpcTester;
#[cfg(feature = "native")]
pub use sapling_keys::{
    derive_sapling_account_keys, derive_sapling_extsk, encode_sapling_payment_address,
    SaplingAccountKeys, NOZY_ZIP32_COIN_TYPE,
};
#[cfg(feature = "native")]
pub use sapling_scan::{
    load_sapling_notes, load_sapling_scan_progress, reconstruct_sapling_note,
    sapling_note_has_rseed, sapling_unspent_balance_zatoshis, save_sapling_notes,
    scan_sapling_wallet_from_compact_store, SaplingScanProgress, SaplingScanStats,
    SerializableSaplingNote, SAPLING_NOTES_FILE,
};
#[cfg(feature = "native")]
pub use sapling_tx::{
    build_sapling_shield_to_self, current_sapling_shield_fee_zatoshis,
    refresh_sapling_witnesses_from_compact_store, sapling_note_ready_to_shield,
    sapling_shield_fee_zatoshis, SaplingShieldBuilt,
};
#[cfg(feature = "secret-network")]
pub use secret::{
    SecretRpcClient, SecretTransactionRecord, SecretTransactionStatus, SecretTransactionStorage,
    SecretWallet, Snip20Token,
};
#[cfg(feature = "native")]
pub use secret_keys::{
    SecretDerivationPath, SecretKeyDerivation, SecretKeyPair, SECRET_ADDRESS_PREFIX,
    SECRET_COIN_TYPE,
};
#[cfg(feature = "native")]
pub use send_egress::{assess_send_egress, SendEgressSnapshot};
#[cfg(feature = "native")]
pub use send_readiness::{
    ensure_cached_witness_fresh_for_send, ensure_witness_fresh_for_send,
    is_witness_stale_for_send_error, max_serialized_witness_lag_blocks, max_witness_lag_blocks,
    orchard_witness_lag_blocks, witness_lag_from_stored_tip, MAX_SEND_WITNESS_LAG_BLOCKS,
    WITNESS_CATCHUP_PARALLEL_BLOCKS,
};
#[cfg(feature = "native")]
pub use shielded_pool::ShieldedPool;
#[cfg(feature = "native")]
pub use storage::{WalletData, WalletStorage};
#[cfg(feature = "native")]
pub use swap::{SwapDirection, SwapEngine, SwapRequest, SwapResponse, SwapService, SwapStatus};
#[cfg(feature = "native")]
pub use sync_status::{gather_sync_status, print_sync_status, resolve_lightwalletd_url};
#[cfg(feature = "native")]
pub use transaction_builder::ZcashTransactionBuilder;
#[cfg(feature = "native")]
pub use transaction_history::{
    collect_wallet_transaction_views, enrich_block_times_for_views, transaction_view_for_txid,
    transaction_view_to_history_json, SentTransactionRecord, TransactionStatus, TransactionType,
    TransactionView,
};
#[cfg(feature = "native")]
pub use transparent_to_shielded::{
    nu8_faucet_address_allowed, request_nu8_faucet, shield_testnet_transparent_balance,
    Nu8FaucetGrant,
};
#[cfg(feature = "native")]
pub use tx_lifecycle::{expire_stale_pending_transactions, speed_up_transaction};
#[cfg(feature = "native")]
pub use vote_export::{
    build_ironwood_vote_notes, build_ironwood_vote_notes_at_snapshot, export_ironwood_vote_notes,
    export_ironwood_vote_notes_at_snapshot, NU7_SNAPSHOT_HEIGHT_MAINNET,
};
#[cfg(feature = "native")]
pub use vote_sign::sign_delegation_request;
pub use vote_sign::sign_delegation_request_json;
#[cfg(feature = "native")]
pub use wallet_profiles::{
    active_profile_id, active_wallet_exists, apply_profile_connection_to_config,
    configure_profile_network, create_new_profile, default_network_for_profile_name,
    default_zebra_url_for_network, delete_wallet_profile, list_wallet_profiles,
    migrate_orphaned_sent_transactions, profile_connection_settings, profile_has_wallet,
    prune_profiles_without_wallet, save_profile_connection_settings, set_active_wallet_profile,
    snapshot_active_profile_from_config, touch_active_profile_scan_height,
    ProfileConnectionSettings, WalletProfile,
};
#[cfg(feature = "native")]
pub use wallet_sync::{
    resolve_scan_range, sync_wallet_notes, ScanRange, WalletSyncError, WalletSyncOptions,
    WalletSyncPhase, WalletSyncResult, DEFAULT_INCREMENTAL_BATCH, MAINNET_DEFAULT_SCAN_START,
};
#[cfg(feature = "native")]
pub use zeaking::{IndexStats, IndexedBlock, IndexedTransaction, Zeaking};
#[cfg(feature = "native")]
pub use zeaking_adapter::{ZebraBlockParser, ZebraBlockSource};
#[cfg(feature = "native")]
pub use zebra_integration::{
    OrchardPoolStats, ShieldedPoolStats, ZebraClient, ZebraConnectionMode,
};
