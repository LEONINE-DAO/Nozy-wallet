export interface ApiResponse<T> {
  data: T;
  status: number;
}

export interface WalletExistsResponse {
  exists: boolean;
  has_password: boolean;
}

export interface CreateWalletRequest {
  password?: string;
  name?: string;
}

export interface WalletProfileInfo {
  id: string;
  name: string;
  created_at: number;
  has_wallet: boolean;
  is_active: boolean;
  network: string;
  zebra_url: string;
}

export interface NetworkWalletStatusResponse {
  network: string;
  zebra_url: string;
  active_profile: WalletProfileInfo | null;
  profiles: WalletProfileInfo[];
  suggested_testnet_profile_id: string | null;
  testnet_ready: boolean;
}

export interface ConfigureNetworkWalletRequest {
  network: "mainnet" | "testnet";
  profile_id?: string | null;
  zebra_url?: string | null;
}

export interface DesktopTestnetWalletRequest {
  name?: string;
  password?: string;
  mnemonic?: string;
  rpc_url?: string;
}

export interface DesktopTestnetWalletResponse {
  profile: WalletProfileInfo;
  address: string;
  mnemonic: string | null;
}

export interface RestoreWalletRequest {
  mnemonic: string;
  password?: string;
  name?: string;
  /** Settings → add another wallet (do not overwrite the active profile). */
  new_profile?: boolean;
}

export interface UnlockWalletRequest {
  password?: string;
}

export interface ChangePasswordRequest {
  current_password: string;
  new_password: string;
}

export interface GenerateAddressResponse {
  address: string;
}

export interface BalanceResponse {
  balance: number;
  verified_balance: number;
  confirmed_zec?: number;
  pending_zec?: number;
  available_zec?: number;
  unspent_note_count?: number;
  orchard_zec?: number;
  ironwood_zec?: number;
  sapling_zec?: number;
  ironwood_max_note_zec?: number;
  ironwood_max_note_zatoshis?: number;
}

export interface SyncStatusResponse {
  zebra_tip: number | null;
  last_scan_height: number | null;
  scan_gap_blocks: number | null;
  witness_lag_blocks: number;
  witness_notes_missing?: number;
  witness_fresh_for_send: boolean;
  max_send_witness_lag_blocks: number;
  lightwalletd_url: string;
  lwd_tip: number | null;
  lwd_error: string | null;
  compact_max_height: number | null;
  compact_db_exists: boolean;
    message: string;
}

export interface OrchardPoolStatsResponse {
  chain_value_zec: number;
  chain_value_zat: number;
  monitored: boolean;
  block_height: number;
}

export interface IronwoodSaferMigrationStatus {
  network_privacy_allowed: boolean;
  network_privacy_mode: string | null;
  zebra_url_local: boolean;
  privacy_proxy_detected: boolean;
  privacy_proxy_label: string | null;
  user_attested: boolean;
  force_clearnet: boolean;
  network_privacy_blockers: string[];
  network_privacy_warnings: string[];
  cover_bucket_height: number;
  cover_local_transfers: number;
  cover_k_max: number;
  cover_thin: boolean;
  cover_warnings: string[];
  cover_notes: string[];
  amount_timing_active: string;
  amount_timing_planned: string;
  amount_timing_notes: string[];
  baseline_hygiene_notes: string[];
}

export interface IronwoodStatusRequest {
  attest_private_network?: boolean;
  force_clearnet?: boolean;
}

export interface IronwoodDesktopStatusResponse {
  network: string;
  chain_tip: number | null;
  activation_height: number | null;
  activation_target_date: string;
  ironwood_active: boolean;
  ironwood_rpc_detected: boolean;
  orchard_chain_value_zec: number | null;
  ironwood_chain_value_zec: number | null;
  orchard_wallet_zat: number;
  ironwood_wallet_zat: number;
  ironwood_note_count?: number;
  ironwood_max_note_zat?: number;
  ironwood_max_send_zat?: number;
  ironwood_send_enabled: boolean;
  wallet_ready: boolean;
  migration_recommended: boolean;
  migration_note_count: number;
  migration_zat: number;
  zip318_transfer_count: number;
  zip318_note_split_required: boolean;
  next_anchor_bucket_height: number | null;
  migration_enabled: boolean;
  readiness_state: string;
  ready_to_prebuild: boolean;
  ready_to_broadcast: boolean;
  blockers: string[];
  activation_notice: string;
  migration_privacy_warnings: string[];
  orchard_funds_at_risk: boolean;
  safer_migration: IronwoodSaferMigrationStatus;
  send_egress?: SendEgressSnapshot;
}

export interface IronwoodPlanSaveResponse {
  orchard_notes_to_migrate: number;
  total_zatoshis: number;
  transfer_count: number;
  note_split_required: boolean;
  next_anchor_bucket_height: number | null;
  schedule_path: string;
  ironwood_active: boolean;
  message: string;
}

export interface IronwoodMigrateRequest {
  password?: string;
}

export interface IronwoodMigrateResponse {
  readiness_state: string;
  orchard_notes_to_migrate: number;
  total_zatoshis: number;
  total_transfer_count: number;
  schedule_path: string | null;
  prepared_txid: string | null;
  prepared_sequence: number | null;
  prepared_value_zat: number | null;
  prepared_at_height: number | null;
  expires_at_height: number | null;
  blockers: string[];
  message: string;
}

export interface IronwoodBroadcastRequest {
  password?: string;
  attest_private_network?: boolean;
  force_clearnet?: boolean;
  dry_run?: boolean;
  wait_confirm?: boolean;
}

export interface IronwoodBroadcastResponse {
  readiness_state: string;
  sequence: number;
  txid: string;
  broadcast_at_height: number;
  schedule_path: string;
  confirmed: boolean;
  blockers: string[];
  message: string;
}

export interface IronwoodSplitRequest {
  password?: string;
  dry_run?: boolean;
}

export interface IronwoodSplitResponse {
  dry_run: boolean;
  source_value_zat: number;
  source_nullifier_hex: string;
  fee_zat: number;
  output_values_zat: number[];
  txid: string | null;
  note_split_still_required: boolean;
  message: string;
}

/** Quiet Sapling legacy status (no marketing). */
export interface SaplingStatusResponse {
  unspent_notes: number;
  with_rseed: number;
  ready_to_shield: number;
  unspent_zatoshis: number;
  unspent_zec: number;
  fee_zatoshis: number;
  fee_zec: number;
  has_legacy_balance: boolean;
  message: string;
}

/** Throwaway Bonsai tutest1 on the public testnet. Not the wallet seed. */
export interface BonsaiDeskStatus {
  enabled: boolean;
  address: string;
  txid: string;
  confirmed_zatoshis: number;
  pending_zatoshis: number;
  confirmations: number;
  spendable: boolean;
  message: string;
}

export interface BonsaiFaucetResponse {
  address: string;
  txid: string;
  value_zatoshis: number;
  message: string;
}

export interface BonsaiSpendResponse {
  txid: string;
  recipient: string;
  paid_zatoshis: number;
  fee_zatoshis: number;
  message: string;
}

/** NU8 testnet faucet coin on this wallet's transparent address. Hidden on mainnet. */
export interface TestnetTransparentStatus {
  enabled: boolean;
  address: string;
  confirmed_zatoshis: number;
  pending_zatoshis: number;
  confirmations: number;
  spendable: boolean;
  message: string;
}

export interface TestnetFaucetResponse {
  address: string;
  txid: string;
  value_zatoshis: number;
  message: string;
}

export interface TestnetShieldResponse {
  txid: string;
  transparent_address: string;
  recipient: string;
  fee_zatoshis: number;
  shielded_value_zatoshis: number;
  expiry_height: number;
  message: string;
}

export interface SaplingScanRequest {
  password?: string;
  start_floor?: number;
  full?: boolean;
}

export interface SaplingScanResponse {
  blocks_scanned: number;
  outputs_seen: number;
  notes_discovered: number;
  notes_marked_spent: number;
  range_start: number;
  range_end: number;
  unspent_zatoshis: number;
  unspent_notes: number;
  message: string;
}

export interface SaplingShieldRequest {
  password?: string;
  dry_run?: boolean;
  no_broadcast?: boolean;
}

export interface SaplingShieldResponse {
  dry_run: boolean;
  broadcast: boolean;
  txid: string | null;
  shielded_value_zatoshis: number | null;
  fee_zatoshis: number;
  expiry_height: number | null;
  candidate_notes: number;
  candidate_zatoshis: number;
  message: string;
}

export interface SyncWalletResponse {
  success: boolean;
  balance_zec: number;
  notes_found: number;
  message: string;
  last_scan_height?: number;
  chain_tip?: number;
  already_synced: boolean;
}

export interface SendTransactionRequest {
  recipient: string;
  /** Legacy ZEC float — backend rejects inexact conversions. Prefer amount_zatoshis. */
  amount?: number;
  /** Exact integer zatoshis (preferred). */
  amount_zatoshis?: number;
  memo?: string;
  password?: string;
  /** `true` pays 10× the standard fee for faster inclusion. `false` pays the standard fee. */
  priority?: boolean;
}

export interface ConfigResponse {
  zebra_url: string;
  theme: string;
}

export type SendEgressKind =
  | "local"
  | "trusted"
  | "mixnet"
  | "tor"
  | "i2p"
  | "direct_remote"
  | "blocked";

export interface SendEgressSnapshot {
  kind: SendEgressKind;
  label: string;
  connection_mode: string;
  zebra_url: string;
  zebra_url_local: boolean;
  mixnet_requested: boolean;
  mixnet_helper_ok: boolean;
  would_use_mixnet: boolean;
  show_stopgap: boolean;
  stopgap_url: string;
  stopgap_hint: string;
  summary: string;
  detail: string;
}

export interface NymDvpnSyncStatus {
  requested: boolean;
  lwd_url: string;
  lwd_url_local: boolean;
  would_use_dvpn: boolean;
  helper_ok: boolean;
  helper_path: string | null;
  helper_error: string | null;
  mnemonic_env_ok: boolean;
  notes: string[];
}

export interface NymDvpnSyncProbeResult {
  ok: boolean;
  exit_code: number | null;
  helper_path: string;
  lwd_url: string;
  blocks: number;
  stdout_tail: string;
  stderr_tail: string;
  timed_out: boolean;
}

export interface SetZebraUrlRequest {
  url: string;
}

export interface SetThemeRequest {
  theme: string;
}

export interface ProvingStatusResponse {
  downloaded: boolean;
  progress: number;
}

export interface VerifyPasswordRequest {
  password: string;
}

export interface SignMessageRequest {
  message: string;
  password: string;
}

export interface SignMessageResponse {
  signature: string;
  scheme?: string;
}

export interface VoteStatusResponse {
  helper_version: string;
  env: string;
  data_dir: string;
  sdk_enabled: boolean;
  static_source: string;
  snapshot_utc: string;
  vote_start_utc: string;
  vote_end_utc: string;
  phase: string;
  phase_message: string;
  forum_url: string;
  notes_exported: boolean;
  notes_count: number | null;
  hotkey_ready: boolean;
  signing_request_present: boolean;
  sig_present: boolean;
}

export interface VoteActiveOption {
  /** May be omitted as 0 in Valar protobuf JSON; treat missing as 0. */
  index?: number;
  label: string;
  description?: string | null;
}

export interface VoteActiveProposal {
  id: number;
  title: string;
  description?: string | null;
  options: VoteActiveOption[];
  zip_number?: string | null;
}

export interface VoteActiveRound {
  vote_round_id: string;
  snapshot_height: number;
  snapshot_blockhash?: string | null;
  vote_end_time: number;
  nullifier_imt_root: string;
  nc_root: string;
  status: number;
  ea_pk: string;
  title?: string | null;
  description?: string | null;
  proposals: VoteActiveProposal[];
}

export interface VoteExportNotesResponse {
  notes_path: string;
  note_count: number;
  total_value_zat: number;
  message: string;
}

export interface VotePrepareResult {
  round_id: string;
  message: string;
  stdout: string;
}

export interface VoteDelegatePrepareResult {
  message: string;
  stdout: string;
}

export interface VoteSignResponse {
  round_id: string;
  sig_path: string;
  message: string;
}

export interface VoteDelegateFinishResult {
  tx_hash: string;
  confirmed: boolean;
  stdout: string;
}

export interface VoteCastResult {
  proposal_count: number;
  stdout: string;
}

export interface AddressBookEntry {
  name: string;
  address: string;
  created_at: string;
  last_used?: string | null;
  usage_count: number;
  notes?: string | null;
}

export interface AddAddressBookRequest {
  name: string;
  address: string;
  notes?: string | null;
}

export interface BackupPathRequest {
  backup_path: string;
  password?: string;
}

export interface BackupActionResponse {
  success: boolean;
  path: string;
  message: string;
}

export interface CosignPreparedSend {
  recipient: string;
  amount_zatoshis: number;
  fee_zatoshis: number;
  summary: string;
  action_count: number;
  pczt_hex: string;
  created_at: string;
}

export interface PrepareCosignRequest {
  recipient: string;
  /** Legacy ZEC float — backend rejects inexact conversions. Prefer amount_zatoshis. */
  amount?: number;
  /** Exact integer zatoshis (preferred). */
  amount_zatoshis?: number;
  memo?: string;
  password?: string;
}

export interface PrepareCosignResponse {
  request: CosignPreparedSend;
  ur_frames: string[];
}

export interface SignCosignRequest {
  pczt_hex: string;
  password?: string;
}

export interface CompleteCosignSendRequest {
  pczt_hex: string;
  recipient: string;
  /** Legacy ZEC float — backend rejects inexact conversions. Prefer amount_zatoshis. */
  amount?: number;
  /** Exact integer zatoshis (preferred). */
  amount_zatoshis?: number;
  memo?: string;
  password?: string;
}

export interface KeystonePrepareSendRequest {
  recipient: string;
  /** Legacy ZEC float — backend rejects inexact conversions. Prefer amount_zatoshis. */
  amount?: number;
  /** Exact integer zatoshis (preferred). */
  amount_zatoshis?: number;
  memo?: string;
  priority?: boolean;
  password?: string;
  zebra_url?: string;
}

export interface KeystoneStatusResponse {
  enabled: boolean;
  device_label: string | null;
  has_ufvk: boolean;
  pending_send: boolean;
  network: string;
}

export interface KeystonePrepareResponse {
  success: boolean;
  summary?: string;
  action_count?: number;
  pczt_hex?: string;
  ur_frames?: string[];
  ur_type?: string;
  message?: string;
}

/** Crosslink Season 1 Protocol Guardian (feature-net cTAZ). */
export interface CrosslinkStakingDay {
  height: number;
  offset: number;
  cycle: number;
  window: number;
  open: boolean;
  blocks_remaining_in_window: number | null;
  blocks_until_next: number | null;
}

export interface CrosslinkBondPosition {
  pk: string;
  create_height: number | null;
  initial_val: number;
  latest_val: number;
  finalizer: string | null;
}

export interface CrosslinkStakingPositions {
  active: Record<string, CrosslinkBondPosition[]>;
  withdrawable: CrosslinkBondPosition[];
}

export interface CrosslinkFinalizedTip {
  height: number | null;
  hash: string | null;
}

export type CrosslinkNextAction =
  | { wait_for_staking_day: { blocks: number } }
  | { withdraw_ready: { count: number } }
  | "unbond_to_exit"
  | "stake_or_guardian"
  | "retarget_if_needed";

export interface CrosslinkWalletSyncStatus {
  sync_height: number;
  tip_height: number;
  user_shielded_spendable_zats: number;
  user_shielded_pending_zats: number;
  user_unshielded_zats: number;
  staked_zats: number;
  withdrawable_zats: number;
}

export interface CrosslinkGuardianSnapshot {
  rpc_url: string;
  height: number;
  staking_day: CrosslinkStakingDay;
  tfl_activated: boolean | null;
  finalized_tip: CrosslinkFinalizedTip | null;
  positions: CrosslinkStakingPositions;
  finalizer_count: number | null;
  pos_height: number | null;
  next_action: CrosslinkNextAction;
  privacy_notes: string[];
  wallet: CrosslinkWalletSyncStatus | null;
}

export interface CrosslinkRosterEntry {
  finalizer: string;
  /** v15 stake target. Missing while the node leaves `finalizer_address` empty. */
  address?: string | null;
  stake_zat: number;
  share: number;
}

export interface CrosslinkActionResponse {
  action: string;
  result: unknown;
}

export interface CrosslinkPayoutClaimPack {
  feature_net_ufvk: string;
  ufvk_fingerprint: string;
  mainnet_orchard: string | null;
  mobile_ufvk: string | null;
  height: number;
  cutoff_height: number | null;
  earned_zat: number;
  bonded_zat: number;
  active_bonds: number;
  complete: boolean;
  notes: string[];
  paste_body: string;
}

export interface CrosslinkDoctorReport {
  ok: boolean;
  rpc_url: string;
  height: number;
  tfl_activated: boolean | null;
  tfl_lag: number | null;
  recency_finalizers: number | null;
  pos_height: number | null;
  staking_day_open: boolean;
  active_bonds: number;
  withdrawable_bonds: number;
  earned_zat: number;
  bonded_zat: number;
  ufvk_fingerprint: string | null;
  wallet_synced: boolean | null;
  next_action: CrosslinkGuardianSnapshot["next_action"];
  checks: Array<{ id: string; level: string; detail: string }>;
  observer: Array<{
    finalizer: string;
    grade: string | null;
    score: number | null;
    live: boolean | null;
    standing: string;
    needs_retarget: boolean;
  }> | null;
  lifecycle: {
    staking_day_open: boolean;
    can_unbond: boolean;
    can_withdraw: boolean;
    sample_unbond_pk: string | null;
    sample_withdraw_pk: string | null;
    note: string;
  };
  notes: string[];
  paste_body: string;
}

