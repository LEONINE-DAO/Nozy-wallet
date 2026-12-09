/**
 * HTTP client for the Nozy desktop companion (`nozywallet-api` / api-server on localhost).
 * Same LWD operations as Tauri and `zeaking::lwd`; MV3 service worker must not run gRPC/SQLite itself.
 */

const DEFAULT_COMPANION_BASE = "http://127.0.0.1:3000";
export const COMPANION_API_KEY_STORAGE = "nozy_companion_api_key_v1";

export function normalizeCompanionBase(url) {
  const s = String(url ?? "").trim().replace(/\/+$/, "");
  return s || DEFAULT_COMPANION_BASE;
}

export async function getCompanionApiKey() {
  return new Promise((resolve) => {
    try {
      chrome.storage.local.get([COMPANION_API_KEY_STORAGE], (v) => {
        const key = v?.[COMPANION_API_KEY_STORAGE];
        resolve(typeof key === "string" ? key.trim() : "");
      });
    } catch (_) {
      resolve("");
    }
  });
}

export async function setCompanionApiKey(key) {
  const value = String(key ?? "").trim();
  return new Promise((resolve, reject) => {
    chrome.storage.local.set({ [COMPANION_API_KEY_STORAGE]: value }, () => {
      if (chrome.runtime.lastError) reject(chrome.runtime.lastError);
      else resolve();
    });
  });
}

async function companionHeaders(extra = {}) {
  const headers = { ...extra };
  const key = await getCompanionApiKey();
  if (key) headers["X-API-Key"] = key;
  return headers;
}

async function companionFetch(baseUrl, path, init = {}) {
  const base = normalizeCompanionBase(baseUrl);
  const headers = await companionHeaders(init.headers || {});
  return fetch(`${base}${path}`, { ...init, headers });
}

async function readErrorBody(r) {
  try {
    const t = await r.text();
    return t || `HTTP ${r.status}`;
  } catch (_) {
    return `HTTP ${r.status}`;
  }
}

/**
 * Desktop / CLI receive UA (account 0) from the companion wallet.dat.
 * Used to confirm an extension restore matches this PC's Nozy wallet.
 * @param {string} [baseUrl]
 * @param {string} [password]
 * @returns {Promise<{ address: string }>}
 */
export async function companionGenerateAddress(baseUrl, password) {
  const r = await companionFetch(baseUrl, "/api/address/generate", {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify({ password: password || null, account: 0 })
  });
  if (!r.ok) throw new Error(await readErrorBody(r));
  return r.json();
}

/**
 * Read Nozy Desktop / api-server config (zebra_url for RPC autoconnect).
 * @param {string} [baseUrl]
 * @returns {Promise<{ zebra_url?: string } | null>}
 */
export async function companionGetConfig(baseUrl) {
  const base = normalizeCompanionBase(baseUrl);
  try {
    const r = await companionFetch(base, "/api/config", { method: "GET" });
    if (!r.ok) return null;
    const body = await r.json();
    return body && typeof body === "object" ? body : null;
  } catch (_) {
    return null;
  }
}

/**
 * @param {string} [baseUrl]
 * @returns {Promise<{ companionReachable: boolean, healthStatus: number, lwdChainTip: object | null }>}
 */
export async function companionStatus(baseUrl) {
  const base = normalizeCompanionBase(baseUrl);
  let healthStatus = 0;
  let companionReachable = false;
  try {
    const health = await companionFetch(base, "/health", { method: "GET" });
    healthStatus = health.status;
    companionReachable = health.ok;
  } catch (_) {
    companionReachable = false;
  }
  let lwdChainTip = null;
  if (companionReachable) {
    try {
      const r = await companionFetch(base, "/api/lwd/chain-tip");
      if (r.ok) lwdChainTip = await r.json();
    } catch (_) {
      /* ignore */
    }
  }
  return { companionReachable, healthStatus, lwdChainTip };
}

/**
 * @param {string} [baseUrl]
 * @param {string} [lightwalletdUrl]
 */
export async function companionLwdInfo(baseUrl, lightwalletdUrl) {
  const q =
    lightwalletdUrl && String(lightwalletdUrl).trim()
      ? `?lightwalletd_url=${encodeURIComponent(String(lightwalletdUrl).trim())}`
      : "";
  const r = await companionFetch(baseUrl, `/api/lwd/info${q}`);
  if (!r.ok) throw new Error(await readErrorBody(r));
  return r.json();
}

/**
 * @param {string} [baseUrl]
 * @param {string} [lightwalletdUrl]
 */
export async function companionLwdChainTip(baseUrl, lightwalletdUrl) {
  const q =
    lightwalletdUrl && String(lightwalletdUrl).trim()
      ? `?lightwalletd_url=${encodeURIComponent(String(lightwalletdUrl).trim())}`
      : "";
  const r = await companionFetch(baseUrl, `/api/lwd/chain-tip${q}`);
  if (!r.ok) throw new Error(await readErrorBody(r));
  return r.json();
}

/**
 * Triggers compact sync on the companion machine (desktop SQLite path).
 * @param {string} [baseUrl]
 * @param {{ start: number, end?: number, lightwalletd_url?: string, db_path?: string, resume?: boolean }} body
 */
export async function companionLwdSyncCompact(baseUrl, body) {
  const r = await companionFetch(baseUrl, "/api/lwd/sync/compact", {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify({
      start: body.start,
      end: body.end,
      lightwalletd_url: body.lightwalletd_url,
      db_path: body.db_path,
      resume: body.resume
    })
  });
  if (!r.ok) throw new Error(await readErrorBody(r));
  return r.json();
}

/**
 * Sync compact blocks from next missing height through chain tip (companion desktop DB).
 * @param {string} [baseUrl]
 * @param {{ lightwalletd_url?: string, db_path?: string, start_floor?: number, persist_progress_every?: number }} body
 */
export async function companionLwdSyncCompactToTip(baseUrl, body) {
  const r = await companionFetch(baseUrl, "/api/lwd/sync/compact-to-tip", {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify({
      lightwalletd_url: body.lightwalletd_url,
      db_path: body.db_path,
      start_floor: body.start_floor,
      persist_progress_every: body.persist_progress_every
    })
  });
  if (!r.ok) throw new Error(await readErrorBody(r));
  return r.json();
}

/**
 * Refresh pending pilot txs (mark expired, release notes on companion wallet).
 * @param {string} [baseUrl]
 */
export async function companionCheckConfirmations(baseUrl) {
  const r = await companionFetch(baseUrl, "/api/transaction/check-confirmations", {
    method: "POST"
  });
  if (!r.ok) throw new Error(await readErrorBody(r));
  return r.json();
}

/**
 * Rebuild an expired transaction at priority fee via companion api-server.
 * @param {string} [baseUrl]
 * @param {{ original_txid: string, password?: string, zebra_url?: string }} body
 */
export async function companionSpeedUpTransaction(baseUrl, body) {
  const r = await companionFetch(baseUrl, "/api/transaction/speed-up", {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify({
      original_txid: body.original_txid,
      password: body.password ?? "",
      zebra_url: body.zebra_url
    })
  });
  if (!r.ok) throw new Error(await readErrorBody(r));
  return r.json();
}

/**
 * Quiet Sapling legacy status from companion wallet notes.
 * @param {string} [baseUrl]
 */
export async function companionSaplingStatus(baseUrl) {
  const r = await companionFetch(baseUrl, "/api/sapling/status");
  if (!r.ok) throw new Error(await readErrorBody(r));
  return r.json();
}

/**
 * Scan companion LWD compact cache for Sapling notes.
 * @param {string} [baseUrl]
 * @param {{ password?: string, start_floor?: number, full?: boolean }} [body]
 */
export async function companionSaplingScan(baseUrl, body = {}) {
  const r = await companionFetch(baseUrl, "/api/sapling/scan", {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify({
      password: body.password ?? null,
      start_floor: body.start_floor ?? null,
      full: body.full ?? false
    })
  });
  if (!r.ok) throw new Error(await readErrorBody(r));
  return r.json();
}

/**
 * Move companion legacy Sapling notes into Orchard/Ironwood.
 * @param {string} [baseUrl]
 * @param {{ password?: string, dry_run?: boolean, no_broadcast?: boolean }} [body]
 */
export async function companionSaplingShield(baseUrl, body = {}) {
  const r = await companionFetch(baseUrl, "/api/sapling/shield", {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify({
      password: body.password ?? null,
      dry_run: body.dry_run ?? false,
      no_broadcast: body.no_broadcast ?? false
    })
  });
  if (!r.ok) throw new Error(await readErrorBody(r));
  return r.json();
}

const ZNS_MAINNET_URL = "https://light.zcash.me/zns-mainnet-test";
const ZNS_TESTNET_URL = "https://light.zcash.me/zns-testnet";

function normalizeZnsNameForIndexer(raw) {
  let s = String(raw ?? "")
    .trim()
    .toLowerCase();
  if (s.endsWith(".zcash")) s = s.slice(0, -".zcash".length);
  else if (s.endsWith(".zec")) s = s.slice(0, -".zec".length);
  return s;
}

/**
 * Public ZNS indexer resolve (same endpoint desktop uses). Used when the local
 * companion API is offline so the extension Send field still shows Valid/Invalid.
 * @param {string} name
 * @param {string} [network]
 */
async function resolveZnsNameViaIndexer(name, network = "mainnet") {
  const normalized = normalizeZnsNameForIndexer(name);
  if (!normalized) {
    return { name: "", found: false, registration: null };
  }
  const url = String(network).toLowerCase() === "testnet" ? ZNS_TESTNET_URL : ZNS_MAINNET_URL;
  const res = await fetch(url, {
    method: "POST",
    headers: { "content-type": "application/json" },
    body: JSON.stringify({
      jsonrpc: "2.0",
      id: 1,
      method: "resolve",
      params: [normalized]
    })
  });
  if (!res.ok) {
    throw new Error(`ZNS indexer HTTP ${res.status}`);
  }
  const data = await res.json();
  if (data?.error?.message) {
    throw new Error(String(data.error.message));
  }
  const reg = data?.result;
  if (!reg || typeof reg !== "object" || typeof reg.address !== "string") {
    return { name: normalized, found: false, registration: null };
  }
  return {
    name: typeof reg.name === "string" ? reg.name : normalized,
    found: true,
    registration: {
      name: typeof reg.name === "string" ? reg.name : normalized,
      address: reg.address,
      txid: typeof reg.txid === "string" ? reg.txid : undefined,
      height: typeof reg.height === "number" ? reg.height : undefined,
      nonce: typeof reg.nonce === "number" ? reg.nonce : undefined,
      last_action: typeof reg.last_action === "string" ? reg.last_action : undefined
    }
  };
}

function isCompanionNetworkError(err) {
  const msg = String(err?.message ?? err ?? "");
  return (
    msg === "Failed to fetch" ||
    /NetworkError|network failed|Load failed|ECONNREFUSED|ERR_CONNECTION/i.test(msg)
  );
}

/** Companion is up but the saved extension key does not match this process. */
function isCompanionAuthError(err) {
  const msg = String(err?.message ?? err ?? "");
  return /Invalid API key|API key required/i.test(msg);
}

/**
 * Resolve a Zcash name via companion `/api/zns/resolve`.
 * Falls back to the public ZNS indexer when the companion is unreachable or rejects the saved API key.
 * @param {string} [baseUrl]
 * @param {{ name: string, network?: string }} body
 */
export async function companionZnsResolve(baseUrl, body) {
  const network = body.network ?? "mainnet";
  try {
    const r = await companionFetch(baseUrl, "/api/zns/resolve", {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({
        name: body.name,
        network
      })
    });
    if (!r.ok) throw new Error(await readErrorBody(r));
    return r.json();
  } catch (e) {
    const authRejected = isCompanionAuthError(e);
    if (!isCompanionNetworkError(e) && !authRejected) throw e;
    try {
      const resolved = await resolveZnsNameViaIndexer(body.name, network);
      return resolved;
    } catch (e2) {
      throw new Error(
        `Could not resolve Zcash name (companion offline at ${normalizeCompanionBase(baseUrl)} and indexer unreachable). ${String(e2?.message ?? e2)}`
      );
    }
  }
}

/** @param {string} [baseUrl] @param {string} [env] */
export async function companionVoteStatus(baseUrl, env = "prod") {
  const q = new URLSearchParams({ env });
  const r = await companionFetch(baseUrl, `/api/vote/status?${q}`);
  if (!r.ok) throw new Error(await readErrorBody(r));
  return r.json();
}

/** @param {string} [baseUrl] @param {string} [env] */
export async function companionVoteActive(baseUrl, env = "prod") {
  const q = new URLSearchParams({ env });
  const r = await companionFetch(baseUrl, `/api/vote/active?${q}`);
  if (!r.ok) throw new Error(await readErrorBody(r));
  return r.json();
}

/** @param {string} [baseUrl] @param {{ password?: string, env?: string }} [body] */
export async function companionVoteExportNotes(baseUrl, body = {}) {
  const r = await companionFetch(baseUrl, "/api/vote/export-notes", {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify({
      password: body.password ?? "",
      env: body.env ?? "prod"
    })
  });
  if (!r.ok) throw new Error(await readErrorBody(r));
  return r.json();
}

/** @param {string} [baseUrl] @param {{ notes_json: string }} body */
export async function companionVoteImportNotes(baseUrl, body) {
  const r = await companionFetch(baseUrl, "/api/vote/import-notes", {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify({ notes_json: body.notes_json ?? "" })
  });
  if (!r.ok) throw new Error(await readErrorBody(r));
  return r.json();
}

/** @param {string} [baseUrl] */
export async function companionVoteSigningRequest(baseUrl) {
  const r = await companionFetch(baseUrl, "/api/vote/signing-request");
  if (!r.ok) throw new Error(await readErrorBody(r));
  return r.json();
}

/** @param {string} [baseUrl] @param {{ sig_json: string, env?: string }} body */
export async function companionVoteSubmitDelegationSig(baseUrl, body) {
  const r = await companionFetch(baseUrl, "/api/vote/submit-delegation-sig", {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify({
      sig_json: body.sig_json ?? "",
      env: body.env ?? "prod"
    })
  });
  if (!r.ok) throw new Error(await readErrorBody(r));
  return r.json();
}

/** @param {string} [baseUrl] @param {{ env?: string }} [body] */
export async function companionVotePrepare(baseUrl, body = {}) {
  const r = await companionFetch(baseUrl, "/api/vote/prepare", {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify({ env: body.env ?? "prod" })
  });
  if (!r.ok) throw new Error(await readErrorBody(r));
  return r.json();
}

/** @param {string} [baseUrl] @param {{ env?: string }} [body] */
export async function companionVoteDelegate(baseUrl, body = {}) {
  const r = await companionFetch(baseUrl, "/api/vote/delegate", {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify({ env: body.env ?? "prod" })
  });
  if (!r.ok) throw new Error(await readErrorBody(r));
  return r.json();
}

/** @param {string} [baseUrl] @param {{ password?: string, env?: string }} [body] */
export async function companionVoteSignDelegation(baseUrl, body = {}) {
  const r = await companionFetch(baseUrl, "/api/vote/sign-delegation", {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify({
      password: body.password ?? "",
      env: body.env ?? "prod"
    })
  });
  if (!r.ok) throw new Error(await readErrorBody(r));
  return r.json();
}

/** @param {string} [baseUrl] @param {{ env?: string, wait?: boolean }} [body] */
export async function companionVoteDelegateFinish(baseUrl, body = {}) {
  const r = await companionFetch(baseUrl, "/api/vote/delegate-finish", {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify({
      env: body.env ?? "prod",
      wait: body.wait !== false
    })
  });
  if (!r.ok) throw new Error(await readErrorBody(r));
  return r.json();
}

/**
 * @param {string} [baseUrl]
 * @param {{ env?: string, choices: Record<string, number>, delegation_tx?: string, single_share?: boolean, wait?: boolean }} body
 */
export async function companionVoteCast(baseUrl, body) {
  const r = await companionFetch(baseUrl, "/api/vote/cast", {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify({
      env: body.env ?? "prod",
      choices: body.choices ?? {},
      delegation_tx: body.delegation_tx ?? null,
      single_share: body.single_share === true,
      wait: body.wait !== false
    })
  });
  if (!r.ok) throw new Error(await readErrorBody(r));
  return r.json();
}

/** @param {string} [baseUrl] */
export async function companionCrosslinkStatus(baseUrl) {
  const r = await companionFetch(baseUrl, "/api/crosslink/status");
  if (!r.ok) throw new Error(await readErrorBody(r));
  return r.json();
}

/** @param {string} [baseUrl] */
export async function companionCrosslinkPositions(baseUrl) {
  const r = await companionFetch(baseUrl, "/api/crosslink/positions");
  if (!r.ok) throw new Error(await readErrorBody(r));
  return r.json();
}

/** @param {string} [baseUrl] @param {boolean} [zats] */
export async function companionCrosslinkRoster(baseUrl, zats = false) {
  const q = new URLSearchParams();
  if (zats) q.set("zats", "true");
  const r = await companionFetch(baseUrl, `/api/crosslink/roster?${q}`);
  if (!r.ok) throw new Error(await readErrorBody(r));
  return r.json();
}

/**
 * @param {string} [baseUrl]
 * @param {{ amount_ctaz: number, finalizer: string, force?: boolean }} body
 */
export async function companionCrosslinkStake(baseUrl, body) {
  const r = await companionFetch(baseUrl, "/api/crosslink/stake", {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify({
      amount_ctaz: body.amount_ctaz,
      finalizer: body.finalizer,
      force: body.force === true
    })
  });
  if (!r.ok) throw new Error(await readErrorBody(r));
  return r.json();
}

/**
 * @param {string} [baseUrl]
 * @param {{ bond: string, finalizer: string }} body
 */
export async function companionCrosslinkRetarget(baseUrl, body) {
  const r = await companionFetch(baseUrl, "/api/crosslink/retarget", {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify({
      bond: body.bond,
      finalizer: body.finalizer
    })
  });
  if (!r.ok) throw new Error(await readErrorBody(r));
  return r.json();
}

/**
 * @param {string} [baseUrl]
 * @param {{ bond: string, force?: boolean }} body
 */
export async function companionCrosslinkUnbond(baseUrl, body) {
  const r = await companionFetch(baseUrl, "/api/crosslink/unbond", {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify({
      bond: body.bond,
      force: body.force === true
    })
  });
  if (!r.ok) throw new Error(await readErrorBody(r));
  return r.json();
}

/**
 * @param {string} [baseUrl]
 * @param {{ bond: string, force?: boolean }} body
 */
export async function companionCrosslinkWithdraw(baseUrl, body) {
  const r = await companionFetch(baseUrl, "/api/crosslink/withdraw", {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify({
      bond: body.bond,
      force: body.force === true
    })
  });
  if (!r.ok) throw new Error(await readErrorBody(r));
  return r.json();
}

/** @param {string} [baseUrl] */
export async function companionCrosslinkWalletStatus(baseUrl) {
  const r = await companionFetch(baseUrl, "/api/crosslink/wallet-status");
  if (!r.ok) throw new Error(await readErrorBody(r));
  return r.json();
}

/** @param {string} [baseUrl] */
export async function companionCrosslinkWalletUfvk(baseUrl) {
  const r = await companionFetch(baseUrl, "/api/crosslink/wallet-ufvk");
  if (!r.ok) throw new Error(await readErrorBody(r));
  return r.json();
}

/**
 * @param {string} [baseUrl]
 * @param {{ payout_address?: string, mobile_ufvk?: string, cutoff_height?: number }} [body]
 */
export async function companionCrosslinkPayoutClaim(baseUrl, body) {
  const r = await companionFetch(baseUrl, "/api/crosslink/payout-claim", {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify({
      payout_address: body?.payout_address || undefined,
      mobile_ufvk: body?.mobile_ufvk || undefined,
      cutoff_height: body?.cutoff_height ?? undefined
    })
  });
  if (!r.ok) throw new Error(await readErrorBody(r));
  return r.json();
}

/**
 * @param {string} [baseUrl]
 * @param {{ observer?: boolean }} [opts]
 */
export async function companionCrosslinkDoctor(baseUrl, opts) {
  const observer = opts?.observer === false ? "false" : "true";
  const r = await companionFetch(baseUrl, `/api/crosslink/doctor?observer=${observer}`);
  if (!r.ok) throw new Error(await readErrorBody(r));
  return r.json();
}

/**
 * Broadcast raw tx hex through companion `ZebraClient` (Nym mixnet / Tor / local — same as desktop).
 * @param {string} [baseUrl]
 * @param {{ raw_transaction_hex: string, zebra_url?: string }} body
 */
export async function companionBroadcastRaw(baseUrl, body) {
  const r = await companionFetch(baseUrl, "/api/transaction/broadcast", {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify({
      raw_transaction_hex: body.raw_transaction_hex,
      zebra_url: body.zebra_url || undefined
    })
  });
  if (!r.ok) throw new Error(await readErrorBody(r));
  return r.json();
}

/** @param {string} [baseUrl] */
export async function companionSendEgress(baseUrl) {
  const r = await companionFetch(baseUrl, "/api/privacy/send-egress");
  if (!r.ok) throw new Error(await readErrorBody(r));
  return r.json();
}

/** @param {string} [baseUrl] */
export async function companionPrivacyNetwork(baseUrl) {
  const r = await companionFetch(baseUrl, "/api/config/privacy-network");
  if (!r.ok) throw new Error(await readErrorBody(r));
  return r.json();
}

/**
 * @param {string} [baseUrl]
 * @param {Record<string, boolean | string | null | undefined>} patch
 */
export async function companionSetPrivacyNetwork(baseUrl, patch) {
  const r = await companionFetch(baseUrl, "/api/config/privacy-network", {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify(patch ?? {})
  });
  if (!r.ok) throw new Error(await readErrorBody(r));
  return r.json();
}

/** @param {string} [baseUrl] */
export async function companionNymMixnet(baseUrl) {
  const r = await companionFetch(baseUrl, "/api/privacy/nym-mixnet");
  if (!r.ok) throw new Error(await readErrorBody(r));
  return r.json();
}

/**
 * @param {string} [baseUrl]
 * @param {string} [lightwalletdUrl]
 */
export async function companionNymDvpn(baseUrl, lightwalletdUrl) {
  const q =
    lightwalletdUrl && String(lightwalletdUrl).trim()
      ? `?lightwalletd_url=${encodeURIComponent(String(lightwalletdUrl).trim())}`
      : "";
  const r = await companionFetch(baseUrl, `/api/privacy/nym-dvpn${q}`);
  if (!r.ok) throw new Error(await readErrorBody(r));
  return r.json();
}

/**
 * @param {string} [baseUrl]
 * @param {boolean} enabled
 */
export async function companionSetNymDvpn(baseUrl, enabled) {
  const r = await companionFetch(baseUrl, "/api/privacy/nym-dvpn", {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify({ enabled: Boolean(enabled) })
  });
  if (!r.ok) throw new Error(await readErrorBody(r));
  return r.json();
}

/** @param {string} [baseUrl] */
export async function companionNymVpnApp(baseUrl) {
  const r = await companionFetch(baseUrl, "/api/privacy/nym-vpn-app");
  if (!r.ok) throw new Error(await readErrorBody(r));
  return r.json();
}

/**
 * @param {string} [baseUrl]
 * @param {{ lightwalletd_url?: string, blocks?: number }} [body]
 */
export async function companionNymDvpnProbe(baseUrl, body) {
  const r = await companionFetch(baseUrl, "/api/privacy/nym-dvpn/probe", {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify({
      lightwalletd_url: body?.lightwalletd_url,
      blocks: body?.blocks
    })
  });
  if (!r.ok) throw new Error(await readErrorBody(r));
  return r.json();
}

/**
 * Operator probe for Joaco lwd-mixnet-proxy dialling half on loopback.
 * Health hits :9070 directly; GetLightdInfo goes through companion → :9068.
 * @param {string} [baseUrl]
 * @param {{ grpc_url?: string, metrics_url?: string }} [opts]
 */
export async function probeLwdMixnetProxy(baseUrl, opts) {
  const grpc =
    (opts?.grpc_url && String(opts.grpc_url).trim()) || "http://127.0.0.1:9068";
  const metricsBase = (
    (opts?.metrics_url && String(opts.metrics_url).trim()) ||
    "http://127.0.0.1:9070"
  ).replace(/\/$/, "");

  let health = null;
  let health_error = null;
  try {
    const r = await fetch(`${metricsBase}/health`, {
      method: "GET",
      signal: AbortSignal.timeout(4000)
    });
    const text = await r.text();
    if (!r.ok) {
      health_error = `HTTP ${r.status}: ${text.slice(0, 200)}`;
    } else {
      try {
        health = JSON.parse(text);
      } catch {
        health = { raw: text };
      }
    }
  } catch (e) {
    health_error = e instanceof Error ? e.message : String(e);
  }

  let lightd = null;
  let lightd_error = null;
  try {
    lightd = await companionLwdInfo(baseUrl, grpc);
  } catch (e) {
    lightd_error = e instanceof Error ? e.message : String(e);
  }

  return {
    grpc_url: grpc,
    metrics_url: metricsBase,
    health,
    health_error,
    lightd,
    lightd_error,
    ok: !health_error && !lightd_error
  };
}
