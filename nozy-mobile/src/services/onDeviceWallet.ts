import AsyncStorage from "@react-native-async-storage/async-storage";
import { deleteSecret, getSecret, setSecret } from "../lib/secretStorage";
import {
  generateMnemonic,
  orchardUnifiedAddress,
  orchardBackfillMemos,
  orchardSendPayment,
  orchardScan,
  orchardStatus,
  lwdGetInfo,
  lwdSyncCompactToTip,
  readSyncProgress,
  saplingScan,
  saplingStatus,
  validateMnemonic,
  walletPaths,
  type SyncProgressNative,
  type UnifiedAddressNative,
} from "nozy-wallet";
import {
  ONDEVICE_COMPACT_DB_KEY,
  ONDEVICE_DATA_DIR_KEY,
  ONDEVICE_LWD_URL_KEY,
  ONDEVICE_MNEMONIC_KEY,
  ONDEVICE_PASSWORD_KEY,
  ONDEVICE_WALLET_KIND_KEY,
} from "../components/settings/OnDeviceWalletSettings";
import { defaultHostedLwdUrl, syncServerBlockReason } from "../lib/connectionPresets";
import {
  NU5_ORCHARD_MAINNET,
  parseRestoreHeight,
} from "../lib/zcashHeights";
import {
  clearOnDeviceForceRescan,
  consumeOnDeviceForceRescan,
  loadOnDeviceBirthday,
  loadOnDevicePaths,
  markOnDeviceForceRescan,
  persistOnDeviceBirthday,
  resolveLiveOnDeviceDirs,
} from "./onDeviceSapling";
import { ensureOnDeviceAccounts, getActiveOnDeviceAccountIndex, listOnDeviceAccounts } from "./onDeviceAccounts";

const RECEIVE_ADDRESS_CACHE_KEY = "nozy.ondevice.receiveUa";

function nativeErrorText(e: unknown): string {
  const parts: string[] = [];
  const visit = (err: unknown, depth: number) => {
    if (err == null || depth > 6) return;
    if (typeof err === "string") {
      if (err.trim()) parts.push(err.trim());
      return;
    }
    if (err instanceof Error) {
      if (err.message.trim()) parts.push(err.message.trim());
      visit((err as Error & { cause?: unknown }).cause, depth + 1);
      return;
    }
    if (typeof err === "object") {
      const o = err as { message?: unknown; cause?: unknown };
      if (typeof o.message === "string" && o.message.trim()) {
        parts.push(o.message.trim());
      }
      visit(o.cause, depth + 1);
    }
  };
  visit(e, 0);
  return parts.filter((p) => p && p !== "[object Object]").join(" — ") || String(e);
}

async function rememberReceiveAddress(mnemonic: string): Promise<void> {
  const account = await getActiveOnDeviceAccountIndex();
  const ua = await orchardUnifiedAddress(mnemonic, account);
  const address = (ua.address ?? "").trim();
  if (!address) return;
  await AsyncStorage.setItem(
    RECEIVE_ADDRESS_CACHE_KEY,
    JSON.stringify({ account, address }),
  );
}

export async function warmReceiveAddressCache(): Promise<void> {
  const mnemonic = await getSecret(ONDEVICE_MNEMONIC_KEY);
  if (!mnemonic?.trim()) return;
  const account = await getActiveOnDeviceAccountIndex();
  const cached = await readCachedReceiveAddress(account);
  if (cached) return;
  await rememberReceiveAddress(mnemonic.trim());
}

export async function readCachedReceiveAddress(
  account: number,
): Promise<string | null> {
  const raw = await AsyncStorage.getItem(RECEIVE_ADDRESS_CACHE_KEY);
  if (!raw) return null;
  try {
    const parsed = JSON.parse(raw) as { account?: number; address?: string };
    if (parsed.account !== account) return null;
    const address = (parsed.address ?? "").trim();
    return address || null;
  } catch {
    return null;
  }
}

export type OnDeviceWalletMeta = {
  exists: boolean;
  hasPassword: boolean;
};

async function applyDefaultPaths(): Promise<{
  walletDataDir: string;
  compactDbPath: string;
}> {
  const nativePaths = walletPaths();
  const [storedDir, storedDb, storedLwd] = await Promise.all([
    AsyncStorage.getItem(ONDEVICE_DATA_DIR_KEY),
    AsyncStorage.getItem(ONDEVICE_COMPACT_DB_KEY),
    AsyncStorage.getItem(ONDEVICE_LWD_URL_KEY),
  ]);
  const { walletDataDir, compactDbPath } = resolveLiveOnDeviceDirs(
    storedDir,
    storedDb,
    nativePaths,
  );
  await AsyncStorage.multiSet([
    [ONDEVICE_DATA_DIR_KEY, walletDataDir],
    [ONDEVICE_COMPACT_DB_KEY, compactDbPath],
    [
      ONDEVICE_LWD_URL_KEY,
      !storedLwd?.trim() || syncServerBlockReason(storedLwd)
        ? defaultHostedLwdUrl()
        : storedLwd.trim(),
    ],
  ]);
  return { walletDataDir, compactDbPath };
}

export async function onDeviceWalletMeta(): Promise<OnDeviceWalletMeta> {
  const [mnemonic, password] = await Promise.all([
    getSecret(ONDEVICE_MNEMONIC_KEY),
    getSecret(ONDEVICE_PASSWORD_KEY),
  ]);
  return {
    exists: Boolean(mnemonic?.trim()),
    hasPassword: Boolean(password),
  };
}

async function birthdayForNewWallet(lwdUrl: string): Promise<number> {
  try {
    const info = await lwdGetInfo(lwdUrl);
    const h = Number(info.block_height) || Number(info.estimated_height) || 0;
    if (h > 0) return Math.floor(h);
  } catch {
    // LWD unreachable at create — still do not scan from height 1.
  }
  return NU5_ORCHARD_MAINNET;
}

export async function persistOnDeviceWallet(params: {
  mnemonic: string;
  password: string;
  birthday: number;
  kind: "create" | "restore";
}): Promise<void> {
  await validateMnemonic(params.mnemonic.trim());
  await applyDefaultPaths();
  await setSecret(ONDEVICE_MNEMONIC_KEY, params.mnemonic.trim());
  await persistOnDeviceBirthday(params.birthday);
  await AsyncStorage.setItem(ONDEVICE_WALLET_KIND_KEY, params.kind);
  if (params.kind === "restore") {
    await markOnDeviceForceRescan();
  }
  if (params.password) {
    await setSecret(ONDEVICE_PASSWORD_KEY, params.password);
  } else {
    await deleteSecret(ONDEVICE_PASSWORD_KEY);
  }
  await ensureOnDeviceAccounts();
}

export async function createOnDeviceWallet(password: string): Promise<string> {
  const mnemonic = await generateMnemonic();
  const lwdStored = await AsyncStorage.getItem(ONDEVICE_LWD_URL_KEY);
  const lwd =
    !lwdStored?.trim() || syncServerBlockReason(lwdStored)
      ? defaultHostedLwdUrl()
      : lwdStored.trim();
  const birthday = await birthdayForNewWallet(lwd);
  await persistOnDeviceWallet({ mnemonic, password, birthday, kind: "create" });
  return mnemonic;
}

export async function restoreOnDeviceWallet(
  mnemonic: string,
  password: string,
  restoreHeight?: string | number | null,
): Promise<void> {
  await persistOnDeviceWallet({
    mnemonic: mnemonic.trim(),
    password,
    birthday: parseRestoreHeight(restoreHeight),
    kind: "restore",
  });
}

export async function unlockOnDeviceWallet(password: string): Promise<void> {
  const [mnemonic, stored] = await Promise.all([
    getSecret(ONDEVICE_MNEMONIC_KEY),
    getSecret(ONDEVICE_PASSWORD_KEY),
  ]);
  if (!mnemonic?.trim()) {
    throw new Error("No wallet on this phone. Create or restore one first.");
  }
  if (stored && stored !== password) {
    throw new Error("Wrong password.");
  }
  if (!stored && password.trim()) {
    throw new Error("This wallet has no password. Leave the field empty.");
  }
  await validateMnemonic(mnemonic.trim());
}

export async function onDeviceSpendableZec(): Promise<number> {
  const snap = await onDeviceShieldedSnapshot();
  return snap.unspentZec;
}

export async function onDeviceSendPayment(params: {
  recipient: string;
  amountZec: number;
  memo?: string;
  /** `true` pays 10× for inclusion. `false` pays the standard fee. */
  priority?: boolean;
  /** Zebra `getstandardfee` marginal fee, zatoshis per logical action. */
  marginalFeeZats?: number | null;
}): Promise<string> {
  const paths = await loadOnDevicePaths();
  if (!paths?.mnemonic || !paths.walletDataDir) {
    throw new Error("No wallet on this phone. Create or restore one first.");
  }
  const lightwalletdUrl = paths.lightwalletdUrl.trim() || defaultHostedLwdUrl();
  return orchardSendPayment({
    mnemonic: paths.mnemonic,
    walletDataDir: paths.walletDataDir,
    lightwalletdUrl,
    recipient: params.recipient,
    amountZec: params.amountZec,
    memo: params.memo,
    priority: params.priority !== false,
    marginalFeeZats: params.marginalFeeZats ?? undefined,
  });
}

export type OnDeviceShieldedSnapshot = {
  unspentZec: number;
  orchardZec: number;
  ironwoodZec: number;
  notes: {
    txid: string;
    block_height: number;
    value_zec: number;
    spent: boolean;
    pool: string;
    memo: string | null;
  }[];
};

export async function onDeviceShieldedSnapshot(): Promise<OnDeviceShieldedSnapshot> {
  const empty: OnDeviceShieldedSnapshot = {
    unspentZec: 0,
    orchardZec: 0,
    ironwoodZec: 0,
    notes: [],
  };
  const paths = await loadOnDevicePaths();
  if (!paths) return empty;
  try {
    const status = await orchardStatus(paths.walletDataDir);
    let orchardZec = 0;
    let ironwoodZec = 0;
    for (const note of status.notes) {
      if (note.spent) continue;
      if (note.pool === "ironwood") ironwoodZec += note.value_zec;
      else orchardZec += note.value_zec;
    }
    return {
      unspentZec: status.unspent_zec,
      orchardZec,
      ironwoodZec,
      notes: status.notes.map((note) => ({
        ...note,
        memo: note.memo?.trim() ? note.memo : null,
      })),
    };
  } catch {
    try {
      const status = await saplingStatus(paths.walletDataDir);
      return { ...empty, unspentZec: Number(status.unspent_zec) || 0 };
    } catch {
      return empty;
    }
  }
}

/** Recover ZIP-302 memos for notes that were found in compact blocks. */
export async function onDeviceRefreshNoteMemos(
  paths?: Awaited<ReturnType<typeof loadOnDevicePaths>>,
): Promise<void> {
  const resolved = paths ?? (await loadOnDevicePaths());
  if (!resolved?.mnemonic || !resolved.walletDataDir) return;
  const lwd = resolved.lightwalletdUrl.trim() || defaultHostedLwdUrl();
  try {
    await orchardBackfillMemos({
      mnemonic: resolved.mnemonic,
      walletDataDir: resolved.walletDataDir,
      lightwalletdUrl: lwd,
    });
  } catch {
    // History still lists the notes when lightwalletd cannot return the raw tx.
  }
}

export async function onDeviceReceiveAddress(): Promise<UnifiedAddressNative> {
  const paths = await loadOnDevicePaths();
  if (!paths) {
    throw new Error("No on-device wallet. Create or restore first.");
  }
  const account = await getActiveOnDeviceAccountIndex();
  return orchardUnifiedAddress(paths.mnemonic, account);
}

export async function onDeviceCompactSync(
  onProgress?: (progress: SyncProgressNative) => void,
): Promise<{
  chainTip: number;
  unspentZec: number;
  orchardZec: number;
  ironwoodZec: number;
}> {
  const paths = await loadOnDevicePaths();
  if (!paths) {
    throw new Error("No on-device wallet. Create or restore first.");
  }
  const lwd = paths.lightwalletdUrl.trim() || defaultHostedLwdUrl();
  const startFloor = await loadOnDeviceBirthday();
  const full = await consumeOnDeviceForceRescan();
  const reportProgress = () => {
    if (!onProgress) return;
    void readSyncProgress(paths.walletDataDir)
      .then((progress) => {
        if (progress) onProgress(progress);
      })
      .catch(() => {});
  };
  reportProgress();
  const progressTimer = onProgress == null ? null : setInterval(reportProgress, 1000);
  let chainTip: number;
  try {
  try {
    chainTip = await lwdSyncCompactToTip({
      lightwalletdUrl: lwd,
      compactDbPath: paths.compactDbPath,
      startFloor,
    });
  } catch (e) {
    const msg = nativeErrorText(e);
    const ahead = /end (\d+) < start (\d+)/i.exec(msg);
    if (ahead) {
      const rangeEnd = Number(ahead[1]);
      const rangeStart = Number(ahead[2]);
      if (
        Number.isFinite(rangeEnd) &&
        Number.isFinite(rangeStart) &&
        rangeStart > rangeEnd
      ) {
        chainTip = rangeEnd;
      } else {
        throw e;
      }
    } else if (/h2 protocol error|GetBlockRange/i.test(msg)) {
      throw new Error(
        `Lightwalletd dropped the compact-block stream (start ${startFloor}). Sync again from wallet birthday near tip — a long range fills the phone and the HTTP/2 stream dies.`,
      );
    } else {
      throw e;
    }
  }
  try {
    await saplingScan({
      mnemonic: paths.mnemonic,
      walletDataDir: paths.walletDataDir,
      compactDbPath: paths.compactDbPath,
      startFloor,
      full,
    });
  } catch {
    // Compact download succeeded; Sapling scan can catch up next tap.
  }
  try {
    const accounts = await listOnDeviceAccounts();
    const maxAccount = accounts.reduce((m, a) => Math.max(m, a.index), 0);
    await orchardScan({
      mnemonic: paths.mnemonic,
      walletDataDir: paths.walletDataDir,
      compactDbPath: paths.compactDbPath,
      startFloor,
      maxAccount,
      full,
    });
    if (full) await clearOnDeviceForceRescan();
  } catch {
    // Compact download succeeded; Orchard/Ironwood scan can catch up next tap.
  }
  await onDeviceRefreshNoteMemos(paths);
  const snap = await onDeviceShieldedSnapshot();
  return {
    chainTip,
    unspentZec: snap.unspentZec,
    orchardZec: snap.orchardZec,
    ironwoodZec: snap.ironwoodZec,
  };
  } finally {
    if (progressTimer) clearInterval(progressTimer);
  }
}
