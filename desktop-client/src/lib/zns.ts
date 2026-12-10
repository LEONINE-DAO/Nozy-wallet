/**
 * Zcash Name Service (ZNS) — shared across desktop, extension, and mobile.
 *
 * Keep this file in sync with:
 * - browser-extension/wasm-core/popup/src/lib/zns.ts
 * - nozy-mobile/src/lib/zns.ts
 * - src/zns.rs (normalize / likely-name / classify rules)
 *
 * Docs: https://www.zcashnames.com/docs/zns-developer-guide
 * Optional `.zcash` / `.zec` suffixes are accepted but never required.
 */

export type ZnsNetwork = "mainnet" | "testnet";

export type ZnsRegistration = {
  name: string;
  address: string;
  txid?: string;
  height?: number;
  nonce?: number;
  last_action?: string;
};

const MAINNET_URL = "https://light.zcash.me/zns-mainnet-test";
const TESTNET_URL = "https://light.zcash.me/zns-testnet";

const UA_MIN_LEN = 78;
const UA_MAX_LEN = 256;
const OPTIONAL_SUFFIX_RE = /\.(zcash|zec)$/i;
/** Lowercase letters, digits, hyphens; 1–63 chars (ZNS name rules). */
const NAME_RE = /^[a-z0-9](?:[a-z0-9-]{0,61}[a-z0-9])?$/;

/** Address-like prefixes that must not be treated as ZNS names (matches `nozy::zns`). */
const NON_NAME_PREFIXES = [
  "u1",
  "utest1",
  "uregtest1",
  "zu1",
  "zutest1",
  "zuregtest1",
  "tu1",
  "tutest1",
  "turegtest1",
  "t1",
  "t2",
  "tm",
  "zs1",
  "ztestsapling",
  "zregtestsapling"
] as const;

const MAINNET_UNIFIED_PREFIXES = ["u1", "zu1", "tu1"] as const;
const TESTNET_UNIFIED_PREFIXES = [
  "utest1",
  "zutest1",
  "tutest1",
  "uregtest1",
  "zuregtest1",
  "turegtest1"
] as const;

function hasPrefix(value: string, prefixes: readonly string[]): boolean {
  return prefixes.some((prefix) => value.startsWith(prefix));
}

export function isMainnetUnifiedAddress(value: string): boolean {
  return hasPrefix(normalizeUnifiedAddress(value), MAINNET_UNIFIED_PREFIXES);
}

export function isTestnetUnifiedAddress(value: string): boolean {
  return hasPrefix(normalizeUnifiedAddress(value), TESTNET_UNIFIED_PREFIXES);
}

export function znsIndexerUrl(network: ZnsNetwork = "mainnet"): string {
  return network === "testnet" ? TESTNET_URL : MAINNET_URL;
}

export function normalizeUnifiedAddress(value: string): string {
  return value.replace(/\s+/g, "");
}

export function isUnifiedZcashAddress(value: string): boolean {
  const normalized = normalizeUnifiedAddress(value);
  if (!isMainnetUnifiedAddress(normalized) && !isTestnetUnifiedAddress(normalized)) return false;
  return normalized.length >= UA_MIN_LEN && normalized.length <= UA_MAX_LEN;
}

/**
 * Normalize a typed recipient that may be a ZNS name.
 * Strips optional `.zcash` / `.zec` so `alice`, `alice.zcash`, and `alice.zec` are equivalent.
 */
export function normalizeZnsNameInput(raw: string): string {
  let s = raw.trim().toLowerCase();
  if (OPTIONAL_SUFFIX_RE.test(s)) {
    s = s.replace(OPTIONAL_SUFFIX_RE, "");
  }
  return s;
}

function looksLikeNonNameAddress(compact: string): boolean {
  return NON_NAME_PREFIXES.some((p) => compact.startsWith(p));
}

export function isLikelyZnsName(raw: string): boolean {
  const trimmed = raw.trim();
  if (!trimmed) return false;
  if (isUnifiedZcashAddress(trimmed)) return false;
  const compact = normalizeUnifiedAddress(trimmed);
  if (looksLikeNonNameAddress(compact)) return false;
  return NAME_RE.test(normalizeZnsNameInput(trimmed));
}

/** Sync shape of the recipient field (before any ZNS network lookup). */
export type RecipientInputKind =
  | { kind: "empty" }
  | { kind: "valid_address"; address: string }
  | { kind: "likely_name"; name: string; display: string }
  | { kind: "invalid"; message: string };

/**
 * Classify what the user typed so send UIs can show Valid / Valid ZNS / Invalid
 * without waiting for Review. ZNS registration is checked asynchronously.
 */
export function classifyRecipientInput(
  raw: string,
  network?: ZnsNetwork | null
): RecipientInputKind {
  const trimmed = raw.trim();
  if (!trimmed) return { kind: "empty" };

  if (isUnifiedZcashAddress(trimmed)) {
    const address = normalizeUnifiedAddress(trimmed);
    if (network === "testnet" && !isTestnetUnifiedAddress(address)) {
      return {
        kind: "invalid",
        message:
          "Invalid for this wallet: testnet recipients must use zutest1… or utest1… addresses."
      };
    }
    if (network === "mainnet" && !isMainnetUnifiedAddress(address)) {
      return {
        kind: "invalid",
        message:
          "Invalid for this wallet: mainnet recipients must use zu1… or u1… addresses."
      };
    }
    return { kind: "valid_address", address };
  }

  const compact = normalizeUnifiedAddress(trimmed);
  if (
    compact.startsWith("zs1") ||
    compact.startsWith("ztestsapling") ||
    compact.startsWith("zregtestsapling")
  ) {
    return {
      kind: "invalid",
      message:
        "Sapling addresses cannot receive. NU8 makes Sapling withdrawal-only. Use a unified address (zu1… / zutest1…, or an existing u1… / utest1…) with an Orchard receiver."
    };
  }
  if (hasPrefix(compact, MAINNET_UNIFIED_PREFIXES) || hasPrefix(compact, TESTNET_UNIFIED_PREFIXES)) {
    return {
      kind: "invalid",
      message:
        "Incomplete or invalid unified address. Paste the full u1… / utest1… address."
    };
  }
  if (looksLikeNonNameAddress(compact)) {
    return {
      kind: "invalid",
      message:
        "Invalid recipient. Use a shielded unified address (u1…) or a Zcash name (e.g. nozywallet.zec)."
    };
  }

  if (isLikelyZnsName(trimmed)) {
    const name = normalizeZnsNameInput(trimmed);
    return { kind: "likely_name", name, display: trimmed };
  }

  return {
    kind: "invalid",
    message:
      "Invalid recipient. Use a unified address (u1…) or a Zcash name (e.g. nozywallet.zec)."
  };
}

/** Shared status copy for all wallet send screens. */
export function formatValidAddressLabel(): string {
  return "Valid address";
}

export function formatValidZnsLabel(name: string, address: string): string {
  const short = address.length > 16 ? `${address.slice(0, 16)}…` : address;
  return `Valid ZNS · ${name} → ${short}`;
}

export function formatCheckingZnsLabel(): string {
  return "Checking Zcash name…";
}

export function formatUnresolvedZnsLabel(name: string): string {
  return `Invalid · No Zcash name registered for “${name}”.`;
}

export function formatInvalidRecipientLabel(message: string): string {
  return message.startsWith("Invalid") ? message : `Invalid · ${message}`;
}

export type ResolveRecipientResult =
  | { kind: "address"; address: string }
  | { kind: "name"; name: string; registration: ZnsRegistration }
  | { kind: "unresolved"; name: string }
  | { kind: "invalid"; message: string };

type ResolveViaCompanion = (
  name: string,
  network?: ZnsNetwork
) => Promise<ZnsRegistration | null>;

type JsonRpcResponse = {
  jsonrpc?: string;
  id?: number | string;
  result?: ZnsRegistration | null;
  error?: { code?: number; message?: string };
};

export async function resolveZnsName(
  rawName: string,
  network: ZnsNetwork = "mainnet",
  options?: { signal?: AbortSignal; url?: string }
): Promise<ZnsRegistration | null> {
  const name = normalizeZnsNameInput(rawName);
  if (!NAME_RE.test(name)) {
    throw new Error("Invalid Zcash name.");
  }
  const url = options?.url ?? znsIndexerUrl(network);
  const res = await fetch(url, {
    method: "POST",
    headers: { "content-type": "application/json" },
    body: JSON.stringify({
      jsonrpc: "2.0",
      id: 1,
      method: "resolve",
      params: [name]
    }),
    signal: options?.signal
  });
  if (!res.ok) {
    throw new Error(`ZNS indexer HTTP ${res.status}`);
  }
  const data = (await res.json()) as JsonRpcResponse;
  if (data.error?.message) {
    throw new Error(data.error.message);
  }
  const reg = data.result;
  if (!reg || typeof reg !== "object" || typeof reg.address !== "string") {
    return null;
  }
  return {
    name: typeof reg.name === "string" ? reg.name : name,
    address: reg.address,
    txid: typeof reg.txid === "string" ? reg.txid : undefined,
    height: typeof reg.height === "number" ? reg.height : undefined,
    nonce: typeof reg.nonce === "number" ? reg.nonce : undefined,
    last_action: typeof reg.last_action === "string" ? reg.last_action : undefined
  };
}

export type ResolveSendRecipientOptions = {
  /** Extension / mobile: companion (or indexer fallback) lookup. */
  resolveName?: ResolveViaCompanion;
  signal?: AbortSignal;
  url?: string;
};

/**
 * Resolve a send-form recipient. Unified addresses pass through; ZNS names are looked up.
 * Desktop may omit `resolveName` (direct indexer). Extension/mobile pass companion resolve.
 */
export async function resolveSendRecipient(
  raw: string,
  networkOrResolver?: ZnsNetwork | ResolveViaCompanion,
  maybeNetworkOrOptions?: ZnsNetwork | ResolveSendRecipientOptions,
  maybeOptions?: ResolveSendRecipientOptions
): Promise<ResolveRecipientResult> {
  // Support both desktop `(raw, network, options?)` and mobile/extension `(raw, resolveName, network?)`.
  let network: ZnsNetwork = "mainnet";
  let options: ResolveSendRecipientOptions = {};

  if (typeof networkOrResolver === "function") {
    options = { resolveName: networkOrResolver };
    if (typeof maybeNetworkOrOptions === "string") {
      network = maybeNetworkOrOptions;
    } else if (maybeNetworkOrOptions && typeof maybeNetworkOrOptions === "object") {
      options = { ...options, ...maybeNetworkOrOptions };
    }
    if (maybeOptions) options = { ...options, ...maybeOptions };
  } else {
    if (typeof networkOrResolver === "string") network = networkOrResolver;
    if (maybeNetworkOrOptions && typeof maybeNetworkOrOptions === "object") {
      options = maybeNetworkOrOptions;
    }
  }

  const trimmed = raw.trim();
  if (!trimmed) {
    return { kind: "invalid", message: "Enter a recipient address or Zcash name." };
  }
  if (isUnifiedZcashAddress(trimmed)) {
    return { kind: "address", address: normalizeUnifiedAddress(trimmed) };
  }
  const compact = normalizeUnifiedAddress(trimmed);
  if (hasPrefix(compact, MAINNET_UNIFIED_PREFIXES) || hasPrefix(compact, TESTNET_UNIFIED_PREFIXES)) {
    return {
      kind: "invalid",
      message:
        "Incomplete or invalid unified address. Paste the full u1… / utest1… address."
    };
  }
  if (!isLikelyZnsName(trimmed)) {
    return {
      kind: "invalid",
      message:
        "Invalid recipient. Use a unified address (u1…) or a Zcash name (e.g. nozywallet.zec)."
    };
  }
  const name = normalizeZnsNameInput(trimmed);
  const registration = options.resolveName
    ? await options.resolveName(name, network)
    : await resolveZnsName(name, network, {
        signal: options.signal,
        url: options.url
      });
  if (!registration) {
    return { kind: "unresolved", name };
  }
  return { kind: "name", name: registration.name || name, registration };
}
