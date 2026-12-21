const STORAGE_KEY = "nozy_web_api_base";
const STORAGE_CODE = "nozy_web_wallet_code";
const DEFAULT_API = "http://127.0.0.1:3000";

export function isLocalCompanionUrl(url: string): boolean {
  try {
    const parsed = new URL(url);
    if (parsed.protocol !== "http:") return false;
    return parsed.hostname === "127.0.0.1" || parsed.hostname === "localhost";
  } catch {
    return false;
  }
}

export function getApiBase(): string {
  const stored = localStorage.getItem(STORAGE_KEY)?.replace(/\/$/, "");
  if (stored && isLocalCompanionUrl(stored)) return stored;
  return DEFAULT_API;
}

export function setApiBase(url: string) {
  const trimmed = url.trim().replace(/\/$/, "");
  if (!isLocalCompanionUrl(trimmed)) {
    throw new Error(
      "This page talks only to the Nozy companion on this computer (http://127.0.0.1:3000).",
    );
  }
  localStorage.setItem(STORAGE_KEY, trimmed);
}

export function getWalletCode(): string {
  return localStorage.getItem(STORAGE_CODE) ?? "";
}

export function setWalletCode(code: string) {
  const trimmed = code.trim();
  if (trimmed) localStorage.setItem(STORAGE_CODE, trimmed);
  else localStorage.removeItem(STORAGE_CODE);
}

export function needsRegisterCode(err: unknown): boolean {
  const raw = err instanceof Error ? err.message : String(err ?? "");
  return /api key|x-api-key|authorization:\s*bearer/i.test(raw);
}

export function merchantMessage(err: unknown, fallback: string): string {
  const raw = err instanceof Error ? err.message : fallback;
  if (needsRegisterCode(err)) {
    return "This register needs its wallet code. Paste it once, then open your wallet.";
  }
  if (/failed to fetch|networkerror|load failed/i.test(raw)) {
    return "Can't reach your wallet on this computer. Open Nozy, then try again.";
  }
  if (/switch to business/i.test(raw)) {
    return "Unlock the business wallet before taking a payment.";
  }
  return raw || fallback;
}

async function request<T>(path: string, init?: RequestInit): Promise<T> {
  const code = getWalletCode();
  const res = await fetch(`${getApiBase()}${path}`, {
    ...init,
    headers: {
      "Content-Type": "application/json",
      ...(code ? { "X-API-Key": code } : {}),
      ...(init?.headers ?? {}),
    },
  });
  if (!res.ok) {
    let msg = res.statusText;
    try {
      const j = await res.json();
      msg = j.error || j.message || msg;
    } catch {
      /* ignore */
    }
    throw new Error(msg);
  }
  if (res.status === 204) return undefined as T;
  return res.json() as Promise<T>;
}

export type Profile = {
  role: string;
  orchard_account: number;
  business_display_name?: string;
  linked_zns_name?: string;
  linked_zns_display?: string;
  receive_address?: string;
  business_address?: string;
  personal_address?: string;
  network: string;
};

export type Health = {
  status: string;
  service?: string;
  version?: string;
  nozy_wallet?: string;
};

export type WalletExists = {
  exists: boolean;
  has_password: boolean;
};

export type WalletStatus = {
  balance_zec: number;
  available_zec: number;
  confirmed_zec: number;
  pending_zec: number;
  unspent_note_count: number;
  last_sync_height?: number | null;
  current_block_height?: number | null;
  blocks_behind?: number | null;
  witness_lag_blocks: number;
  witness_fresh_for_send: boolean;
  ready_for_send: boolean;
};

export type SyncResult = {
  success: boolean;
  balance_zec: number;
  notes_found: number;
  last_scan_height: number;
  chain_tip: number;
  already_synced: boolean;
  message: string;
};

export type SendResult = {
  success: boolean;
  txid?: string | null;
  message: string;
};

export type FeeEstimate = {
  fee_zatoshis: number;
  fee_zec: number;
  standard_fee_zatoshis: number;
  inclusion_fee_zatoshis: number;
  priority: boolean;
};

export type HistoryTx = {
  txid: string;
  transaction_type?: string;
  type?: string;
  status?: string;
  amount_zatoshis?: number;
  amount_zec?: number;
  fee_zec?: number;
  recipient?: string | null;
  recipient_address?: string | null;
  block_height?: number | null;
  confirmations?: number | null;
  created_at?: string | null;
  memo?: string | null;
};

export type ZnsResolve = {
  name: string;
  found: boolean;
  registration?: {
    name: string;
    address: string;
  };
};

export const api = {
  health: () => request<Health>("/health"),
  walletExists: () => request<WalletExists>("/api/wallet/exists"),
  unlock: (password: string) =>
    request<string>("/api/wallet/unlock", {
      method: "POST",
      body: JSON.stringify({ password }),
    }),
  getProfile: () => request<Profile>("/api/profile"),
  loadProfile: (password: string) =>
    request<Profile>("/api/profile", {
      method: "POST",
      body: JSON.stringify({ password }),
    }),
  updateProfile: (body: {
    password?: string;
    role?: string;
    business_display_name?: string;
  }) =>
    request<Profile>("/api/profile", {
      method: "POST",
      body: JSON.stringify(body),
    }),
  linkZns: (body: { name: string; password?: string }) =>
    request<{
      linked: boolean;
      name: string;
      display: string;
      address: string;
      business_address: string;
    }>("/api/zns/link", { method: "POST", body: JSON.stringify(body) }),
  unlinkZns: () =>
    request<{ linked: boolean }>("/api/zns/link", { method: "DELETE" }),
  resolveZns: (name: string, network?: string) =>
    request<ZnsResolve>("/api/zns/resolve", {
      method: "POST",
      body: JSON.stringify({ name, network }),
    }),
  getBalance: () =>
    request<{
      balance_zec: number;
      available_zec?: number;
      confirmed_zec?: number;
      pending_zec?: number;
    }>("/api/balance"),
  getStatus: () => request<WalletStatus>("/api/wallet/status"),
  sync: (password?: string) =>
    request<SyncResult>("/api/sync", {
      method: "POST",
      body: JSON.stringify({ password: password ?? null }),
    }),
  estimateFee: (memo?: string, priority = false) => {
    const params = new URLSearchParams();
    params.set("priority", priority ? "true" : "false");
    if (memo?.trim()) params.set("memo", memo.trim());
    return request<FeeEstimate>(`/api/transaction/fee-estimate?${params.toString()}`);
  },
  send: (body: {
    password: string;
    recipient: string;
    amount_zatoshis: number;
    memo?: string;
    priority?: boolean;
  }) =>
    request<SendResult>("/api/transaction/send", {
      method: "POST",
      body: JSON.stringify({
        password: body.password,
        recipient: body.recipient,
        amount_zatoshis: body.amount_zatoshis,
        memo: body.memo,
        priority: body.priority ?? false,
      }),
    }),
  history: () =>
    request<{ transactions: HistoryTx[]; total: number }>("/api/transaction/history"),
  createInvoice: (body: {
    amount_zec: number;
    product_name?: string;
    memo?: string;
    password?: string;
  }) =>
    request<MerchantInvoice>("/api/business/invoices", {
      method: "POST",
      body: JSON.stringify(body),
    }),
  listInvoices: (limit = 20) =>
    request<{ invoices: MerchantInvoice[] }>(`/api/business/invoices?limit=${limit}`),
  getInvoice: (id: string) =>
    request<MerchantInvoice>(`/api/business/invoices/${encodeURIComponent(id)}`),
  cancelInvoice: (id: string) =>
    request<MerchantInvoice>(`/api/business/invoices/${encodeURIComponent(id)}/cancel`, {
      method: "POST",
      body: JSON.stringify({}),
    }),
  exportBusinessViewingKey: (password: string) =>
    request<{
      ufvk: string;
      payment_address: string;
      orchard_account: number;
      network: string;
    }>("/api/business/viewing-key", {
      method: "POST",
      body: JSON.stringify({ password }),
    }),
  createGiftCard: (body: { amount_zec: number; label?: string; password?: string }) =>
    request<GiftCardCreated>("/api/gift-cards", {
      method: "POST",
      body: JSON.stringify(body),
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
      body: JSON.stringify(body),
    }),
};

export type GiftCardStatus = "unfunded" | "funded" | "redeeming" | "redeemed" | "cancelled";

export type GiftCard = {
  gift_id: string;
  status: GiftCardStatus;
  payment_address: string;
  amount_zatoshis: number;
  amount_zec: number;
  label?: string;
  created_at: string;
  zcash_uri: string;
  funding_txid?: string;
  redeem_txid?: string;
  recipient?: string;
  payout_zatoshis?: number;
};

export type GiftCardCreated = GiftCard & { claim_code: string };

export type InvoiceStatus = "open" | "detected" | "confirmed" | "expired" | "cancelled";

export type MerchantInvoice = {
  invoice_id: string;
  status: InvoiceStatus;
  payment_address: string;
  amount_zatoshis: number;
  amount_zec: number;
  product_name?: string;
  memo?: string;
  created_at: string;
  expires_at: string;
  zcash_uri: string;
  detected_txid?: string;
  confirmed_txid?: string;
};
