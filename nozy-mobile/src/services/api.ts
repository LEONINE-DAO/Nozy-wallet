import Constants from "expo-constants";
import { defaultSelfHostedApiUrl, isRetiredNozyHostedApiUrl } from "../lib/connectionPresets";
import type {
  AddressBookEntry,
  AddressResponse,
  ApiError,
  BalanceResponse,
  CheckConfirmationsResponse,
  ConfigResponse,
  CreateWalletResponse,
  FeeEstimateResponse,
  IronwoodBroadcastResponse,
  IronwoodMigrateResponse,
  IronwoodPlanSaveResponse,
  IronwoodSplitResponse,
  IronwoodStatusResponse,
  KeystonePrepareResponse,
  KeystoneStatusResponse,
  NetworkWalletStatusResponse,
  PrivacyNetworkResponse,
  ProvingStatusResponse,
  SaplingScanResponse,
  SaplingShieldResponse,
  SaplingStatusResponse,
  SendTransactionResponse,
  SpeedUpTransactionResponse,
  SyncResponse,
  TestnetWalletResponse,
  TransactionHistoryResponse,
  WalletInfo,
  WalletStatusResponse,
  CrosslinkActionResponse,
  CrosslinkDoctorReport,
  CrosslinkGuardianSnapshot,
  CrosslinkPayoutClaimPack,
  CrosslinkRosterEntry,
  GiftCard,
  GiftCardCreated,
} from "../types";

function defaultApiUrl(): string {
  const fromConfig = Constants.expoConfig?.extra?.defaultApiUrl as
    | string
    | undefined;
  if (fromConfig && !isRetiredNozyHostedApiUrl(fromConfig)) return fromConfig;
  return defaultSelfHostedApiUrl();
}

let apiBaseUrl = defaultApiUrl();
let apiKey: string | null = null;

export function getApiBaseUrl(): string {
  return apiBaseUrl;
}

export function setApiBaseUrl(url: string): void {
  apiBaseUrl = url.replace(/\/$/, "");
}

export function getApiKey(): string | null {
  return apiKey;
}

export function setApiKey(key: string | null): void {
  const trimmed = key?.trim();
  apiKey = trimmed ? trimmed : null;
}

async function request<T>(
  path: string,
  options: RequestInit & { timeoutMs?: number } = {},
): Promise<T> {
  const { timeoutMs = 30_000, ...fetchOptions } = options;
  const headers: Record<string, string> = {
    "Content-Type": "application/json",
    ...(fetchOptions.headers as Record<string, string> | undefined),
  };
  if (apiKey) {
    headers["X-API-Key"] = apiKey;
  }

  const controller = new AbortController();
  const timer = setTimeout(() => controller.abort(), timeoutMs);

  let response: Response;
  try {
    response = await fetch(`${apiBaseUrl}${path}`, {
      ...fetchOptions,
      headers,
      signal: controller.signal,
    });
  } catch (e) {
    const aborted =
      (e instanceof Error && e.name === "AbortError") ||
      (typeof e === "object" &&
        e !== null &&
        "name" in e &&
        (e as { name: string }).name === "AbortError");
    if (aborted) {
      throw new Error(
        `Request timed out after ${Math.round(timeoutMs / 1000)}s. Check API URL and that nozywallet-api is reachable.`,
      );
    }
    const detail = e instanceof Error ? e.message : "Network request failed";
    const usingHttp = apiBaseUrl.startsWith("http://");
    const usingLoopback =
      apiBaseUrl.includes("localhost") ||
      apiBaseUrl.includes("127.0.0.1") ||
      apiBaseUrl.includes("10.0.2.2");
    const hint = usingLoopback
      ? " That URL is nozywallet-api on your PC. On-device Nozy (Home, Receive, Sync, Vote) does not need it. If you do run the API: emulator http://10.0.2.2:3000, real phone your PC LAN IP — never 10.0.2.2 on a physical device."
      : usingHttp
        ? " Check that nozywallet-api is running and the API URL in Settings is your PC LAN IP or HTTPS."
        : " Check that nozywallet-api is running and the API URL in Settings is correct.";
    throw new Error(`${detail}.${hint}`);
  } finally {
    clearTimeout(timer);
  }

  const body = await response.json().catch(() => ({}));

  if (!response.ok) {
    const err = body as ApiError & { message?: string };
    const msg =
      err.error ?? err.message ?? `Request failed (${response.status})`;
    if (
      typeof msg === "string" &&
      msg.toLowerCase().includes("witness does not match")
    ) {
      throw new Error(
        `${msg} Tip: on Dashboard tap Sync to tip (or ask the API to rescan from your oldest unspent note height).`,
      );
    }
    throw new Error(msg);
  }

  return body as T;
}

export const api = {
  health: () => request<{ status: string }>("/health"),

  walletExists: () => request<WalletInfo>("/api/wallet/exists"),

  walletStatus: () => request<WalletStatusResponse>("/api/wallet/status"),

  createWallet: (password: string) =>
    request<CreateWalletResponse>("/api/wallet/create", {
      method: "POST",
      body: JSON.stringify({ password }),
    }),

  restoreWallet: (
    mnemonic: string,
    password: string,
    opts?: { confirmOverwrite?: boolean },
  ) =>
    request<{ success: boolean }>("/api/wallet/restore", {
      method: "POST",
      body: JSON.stringify({
        mnemonic,
        password,
        confirm_overwrite: opts?.confirmOverwrite === true,
      }),
    }),

  unlockWallet: (password: string) =>
    request<{ success: boolean }>("/api/wallet/unlock", {
      method: "POST",
      body: JSON.stringify({ password }),
    }),

  generateAddress: (password?: string) =>
    request<AddressResponse>("/api/address/generate", {
      method: "POST",
      body: JSON.stringify({ password: password ?? null }),
    }),

  getBalance: () => request<BalanceResponse>("/api/balance"),

  syncWallet: (password?: string, zebraUrl?: string) =>
    request<SyncResponse>("/api/sync", {
      method: "POST",
      // Full tip sync can take several minutes on a cold wallet.
      timeoutMs: 10 * 60 * 1000,
      body: JSON.stringify({
        password: password ?? null,
        zebra_url: zebraUrl ?? null,
      }),
    }),

  estimateFee: (opts?: { priority?: boolean; memo?: string }) => {
    const params = new URLSearchParams();
    if (opts?.priority === false) params.set("priority", "false");
    if (opts?.priority === true) params.set("priority", "true");
    if (opts?.memo) params.set("memo", opts.memo);
    const query = params.toString();
    return request<FeeEstimateResponse>(
      `/api/transaction/fee-estimate${query ? `?${query}` : ""}`,
    );
  },

  checkTransactionConfirmations: () =>
    request<CheckConfirmationsResponse>("/api/transaction/check-confirmations", {
      method: "POST",
      body: JSON.stringify({}),
    }),

  speedUpTransaction: (params: {
    originalTxid: string;
    password?: string;
    zebraUrl?: string;
  }) =>
    request<SpeedUpTransactionResponse>("/api/transaction/speed-up", {
      method: "POST",
      body: JSON.stringify({
        original_txid: params.originalTxid,
        password: params.password ?? null,
        zebra_url: params.zebraUrl ?? null,
      }),
    }),

  sendTransaction: (params: {
    recipient: string;
    amount: number;
    memo?: string;
    priority?: boolean;
    password?: string;
    zebraUrl?: string;
  }) =>
    request<SendTransactionResponse>("/api/transaction/send", {
      method: "POST",
      body: JSON.stringify({
        recipient: params.recipient,
        amount: params.amount,
        memo: params.memo ?? null,
        priority: params.priority ?? true,
        zebra_url: params.zebraUrl ?? null,
        password: params.password ?? null,
      }),
    }),

  /** Resolve a Zcash name via companion proxy (POST /api/zns/resolve). */
  resolveZnsName: (params: { name: string; network?: "mainnet" | "testnet" }) =>
    request<{
      name: string;
      found: boolean;
      registration?: {
        name: string;
        address: string;
        txid?: string;
        height?: number;
        nonce?: number;
        last_action?: string;
      };
    }>("/api/zns/resolve", {
      method: "POST",
      body: JSON.stringify({
        name: params.name,
        network: params.network ?? "mainnet",
      }),
    }),

  getProfile: (password?: string) => {
    const q = password ? `?password=${encodeURIComponent(password)}` : "";
    return request<{
      role: string;
      orchard_account: number;
      business_display_name?: string;
      linked_zns_name?: string;
      linked_zns_display?: string;
      receive_address?: string;
      business_address?: string;
      personal_address?: string;
      network: string;
    }>(`/api/profile${q}`);
  },

  updateProfile: (params: {
    password?: string;
    role?: "personal" | "business";
    business_display_name?: string;
  }) =>
    request<{
      role: string;
      orchard_account: number;
      business_display_name?: string;
      linked_zns_name?: string;
      linked_zns_display?: string;
      receive_address?: string;
      business_address?: string;
      personal_address?: string;
      network: string;
    }>("/api/profile", {
      method: "POST",
      body: JSON.stringify(params),
    }),

  getZnsLink: () =>
    request<{ linked: boolean; name: string | null; display: string | null }>("/api/zns/link"),

  linkZnsName: (params: {
    name: string;
    password?: string;
    expect_address?: string;
  }) =>
    request<{
      linked: boolean;
      name: string;
      display: string;
      address: string;
      business_address: string;
    }>("/api/zns/link", {
      method: "POST",
      body: JSON.stringify(params),
    }),

  unlinkZnsName: () =>
    request<{ linked: boolean; name: null }>("/api/zns/link", { method: "DELETE" }),

  getTransactionHistory: () =>
    request<TransactionHistoryResponse>("/api/transaction/history"),

  getTransaction: (txid: string) =>
    request<Record<string, unknown>>(`/api/transaction/${encodeURIComponent(txid)}`),

  getConfig: () => request<ConfigResponse>("/api/config"),

  setZebraUrl: (url: string) =>
    request<{ success: boolean }>("/api/config/zebra-url", {
      method: "POST",
      body: JSON.stringify({ url }),
    }),

  setTheme: (theme: "dark" | "light") =>
    request<{ success: boolean }>("/api/config/theme", {
      method: "POST",
      body: JSON.stringify({ theme }),
    }),

  testZebra: (zebraUrl?: string) =>
    request<{ ok: boolean; message: string; block_height?: number }>(
      "/api/config/test-zebra",
      {
        method: "POST",
        body: JSON.stringify({ zebra_url: zebraUrl ?? null }),
      },
    ),

  listAddressBook: () => request<AddressBookEntry[]>("/api/address-book"),

  addAddressBookEntry: (name: string, address: string, notes?: string) =>
    request<{ success: boolean; message: string }>("/api/address-book", {
      method: "POST",
      body: JSON.stringify({ name, address, notes: notes ?? null }),
    }),

  removeAddressBookEntry: (name: string) =>
    request<{ success: boolean }>(`/api/address-book/${encodeURIComponent(name)}`, {
      method: "DELETE",
    }),

  keystoneStatus: () => request<KeystoneStatusResponse>("/api/keystone/status"),

  keystoneEnable: (enabled: boolean, deviceLabel?: string) =>
    request<{ success: boolean; enabled: boolean }>("/api/keystone/enable", {
      method: "POST",
      body: JSON.stringify({
        enabled,
        device_label: deviceLabel ?? null,
      }),
    }),

  keystoneExportUfvk: (password?: string) =>
    request<{ success: boolean; ufvk: string }>("/api/keystone/export-ufvk", {
      method: "POST",
      body: JSON.stringify({ password: password ?? null }),
    }),

  keystonePrepareSend: (params: {
    recipient: string;
    amount: number;
    memo?: string;
    priority?: boolean;
    password?: string;
    zebraUrl?: string;
  }) =>
    request<KeystonePrepareResponse>("/api/keystone/prepare-send", {
      method: "POST",
      body: JSON.stringify({
        recipient: params.recipient,
        amount: params.amount,
        memo: params.memo ?? null,
        priority: params.priority ?? true,
        password: params.password ?? null,
        zebra_url: params.zebraUrl ?? null,
      }),
    }),

  keystoneCompleteSend: (params: {
    pcztHex?: string;
    urFrames?: string[];
    broadcast?: boolean;
    zebraUrl?: string;
  }) =>
    request<{ success: boolean; txid?: string; broadcast?: boolean }>(
      "/api/keystone/complete-send",
      {
        method: "POST",
        body: JSON.stringify({
          pczt_hex: params.pcztHex ?? null,
          ur_frames: params.urFrames ?? null,
          broadcast: params.broadcast ?? true,
          zebra_url: params.zebraUrl ?? null,
        }),
      },
    ),

  getWalletProfiles: () =>
    request<NetworkWalletStatusResponse>("/api/wallet/profiles"),

  switchWalletProfile: (profileId: string) =>
    request<{ success: boolean }>("/api/wallet/profiles/switch", {
      method: "POST",
      body: JSON.stringify({ profile_id: profileId }),
    }),

  configureNetworkWallet: (params: {
    network: "mainnet" | "testnet";
    profileId?: string;
    zebraUrl?: string;
  }) =>
    request<NetworkWalletStatusResponse>("/api/wallet/profiles/configure-network", {
      method: "POST",
      body: JSON.stringify({
        network: params.network,
        profile_id: params.profileId ?? null,
        zebra_url: params.zebraUrl ?? null,
      }),
    }),

  createOrRestoreTestnetWallet: (params: {
    name?: string;
    password?: string;
    mnemonic?: string;
    rpcUrl?: string;
  }) =>
    request<TestnetWalletResponse>("/api/wallet/profiles/testnet", {
      method: "POST",
      body: JSON.stringify({
        name: params.name ?? null,
        password: params.password ?? null,
        mnemonic: params.mnemonic ?? null,
        rpc_url: params.rpcUrl ?? null,
      }),
    }),

  changePassword: (currentPassword: string, newPassword: string) =>
    request<{ success: boolean; message: string }>("/api/wallet/change-password", {
      method: "POST",
      body: JSON.stringify({
        current_password: currentPassword,
        new_password: newPassword,
      }),
    }),

  revealMnemonic: (password?: string) =>
    request<{ value: string }>("/api/wallet/reveal-mnemonic", {
      method: "POST",
      body: JSON.stringify({ password: password ?? null }),
    }),

  revealPrivateKey: (password?: string) =>
    request<{ value: string }>("/api/wallet/reveal-private-key", {
      method: "POST",
      body: JSON.stringify({ password: password ?? null }),
    }),

  getPrivacyNetwork: () =>
    request<PrivacyNetworkResponse>("/api/config/privacy-network"),

  updatePrivacyNetwork: (params: {
    broadcastViaNymMixnet?: boolean;
    attestPrivateNetwork?: boolean;
    forceClearnet?: boolean;
    requirePrivacyNetwork?: boolean;
  }) =>
    request<PrivacyNetworkResponse>("/api/config/privacy-network", {
      method: "POST",
      body: JSON.stringify({
        broadcast_via_nym_mixnet: params.broadcastViaNymMixnet ?? null,
        attest_private_network: params.attestPrivateNetwork ?? null,
        force_clearnet: params.forceClearnet ?? null,
        require_privacy_network: params.requirePrivacyNetwork ?? null,
      }),
    }),

  getIronwoodStatus: () =>
    request<IronwoodStatusResponse>("/api/ironwood/status"),

  ironwoodPlan: () =>
    request<IronwoodPlanSaveResponse>("/api/ironwood/plan", {
      method: "POST",
      body: JSON.stringify({}),
    }),

  ironwoodSplit: (params?: { password?: string; dryRun?: boolean }) =>
    request<IronwoodSplitResponse>("/api/ironwood/split", {
      method: "POST",
      body: JSON.stringify({
        password: params?.password ?? null,
        dry_run: params?.dryRun ?? false,
      }),
    }),

  ironwoodMigrate: (password?: string) =>
    request<IronwoodMigrateResponse>("/api/ironwood/migrate", {
      method: "POST",
      body: JSON.stringify({ password: password ?? null }),
    }),

  ironwoodBroadcast: (params?: {
    password?: string;
    attestPrivateNetwork?: boolean;
    forceClearnet?: boolean;
    dryRun?: boolean;
    waitConfirm?: boolean;
  }) =>
    request<IronwoodBroadcastResponse>("/api/ironwood/broadcast", {
      method: "POST",
      body: JSON.stringify({
        password: params?.password ?? null,
        attest_private_network: params?.attestPrivateNetwork ?? null,
        force_clearnet: params?.forceClearnet ?? null,
        dry_run: params?.dryRun ?? false,
        wait_confirm: params?.waitConfirm ?? false,
      }),
    }),

  getSaplingStatus: () => request<SaplingStatusResponse>("/api/sapling/status"),

  scanSapling: (params?: { password?: string; startFloor?: number; full?: boolean }) =>
    request<SaplingScanResponse>("/api/sapling/scan", {
      method: "POST",
      body: JSON.stringify({
        password: params?.password ?? null,
        start_floor: params?.startFloor ?? null,
        full: params?.full ?? false,
      }),
    }),

  shieldSapling: (params?: {
    password?: string;
    dryRun?: boolean;
    noBroadcast?: boolean;
  }) =>
    request<SaplingShieldResponse>("/api/sapling/shield", {
      method: "POST",
      body: JSON.stringify({
        password: params?.password ?? null,
        dry_run: params?.dryRun ?? false,
        no_broadcast: params?.noBroadcast ?? false,
      }),
    }),

  provingStatus: () => request<ProvingStatusResponse>("/api/proving/status"),

  downloadProvingParameters: () =>
    request<string>("/api/proving/download", {
      method: "POST",
      body: JSON.stringify({}),
    }),

  crosslinkStatus: () =>
    request<CrosslinkGuardianSnapshot>("/api/crosslink/status"),

  crosslinkRoster: (zats = false) =>
    request<CrosslinkRosterEntry[]>(
      `/api/crosslink/roster?zats=${zats ? "true" : "false"}`,
    ),

  crosslinkStake: (body: {
    amount_ctaz: number;
    finalizer: string;
    force?: boolean;
  }) =>
    request<CrosslinkActionResponse>("/api/crosslink/stake", {
      method: "POST",
      body: JSON.stringify({
        amount_ctaz: body.amount_ctaz,
        finalizer: body.finalizer,
        force: body.force ?? false,
      }),
    }),

  crosslinkRetarget: (body: { bond: string; finalizer: string }) =>
    request<CrosslinkActionResponse>("/api/crosslink/retarget", {
      method: "POST",
      body: JSON.stringify(body),
    }),

  crosslinkUnbond: (body: { bond: string; force?: boolean }) =>
    request<CrosslinkActionResponse>("/api/crosslink/unbond", {
      method: "POST",
      body: JSON.stringify({ bond: body.bond, force: body.force ?? false }),
    }),

  crosslinkWithdraw: (body: { bond: string; force?: boolean }) =>
    request<CrosslinkActionResponse>("/api/crosslink/withdraw", {
      method: "POST",
      body: JSON.stringify({ bond: body.bond, force: body.force ?? false }),
    }),

  crosslinkPayoutClaim: (body?: {
    payout_address?: string;
    mobile_ufvk?: string;
    cutoff_height?: number;
  }) =>
    request<CrosslinkPayoutClaimPack>("/api/crosslink/payout-claim", {
      method: "POST",
      body: JSON.stringify({
        payout_address: body?.payout_address || undefined,
        mobile_ufvk: body?.mobile_ufvk || undefined,
        cutoff_height: body?.cutoff_height ?? undefined,
      }),
    }),

  crosslinkDoctor: (observer = true) =>
    request<CrosslinkDoctorReport>(
      `/api/crosslink/doctor?observer=${observer ? "true" : "false"}`,
    ),

  createGiftCard: (body: {
    amount_zec: number;
    label?: string;
    password?: string;
  }) =>
    request<GiftCardCreated>("/api/gift-cards", {
      method: "POST",
      timeoutMs: 10 * 60 * 1000,
      body: JSON.stringify({
        amount_zec: body.amount_zec,
        label: body.label ?? null,
        password: body.password ?? null,
      }),
    }),

  listGiftCards: (limit = 20) =>
    request<{ gift_cards: GiftCard[] }>(`/api/gift-cards?limit=${limit}`),

  cancelGiftCard: (id: string) =>
    request<GiftCard>(`/api/gift-cards/${encodeURIComponent(id)}/cancel`, {
      method: "POST",
      body: JSON.stringify({}),
    }),

  redeemGiftCard: (body: { claim_code: string; password?: string }) =>
    request<GiftCard>("/api/gift-cards/redeem", {
      method: "POST",
      timeoutMs: 10 * 60 * 1000,
      body: JSON.stringify({
        claim_code: body.claim_code,
        password: body.password ?? null,
      }),
    }),
};
