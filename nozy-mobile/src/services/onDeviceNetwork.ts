import AsyncStorage from "@react-native-async-storage/async-storage";
import { lwdGetInfo, walletPaths } from "nozy-wallet";
import {
  ONDEVICE_BIRTHDAY_KEY,
  ONDEVICE_COMPACT_DB_KEY,
  ONDEVICE_DATA_DIR_KEY,
  ONDEVICE_LWD_URL_KEY,
} from "../components/settings/OnDeviceWalletSettings";
import {
  type PhoneNetwork,
  lwdUrlForNetwork,
  phoneNetworkFromLwd,
  syncServerBlockReason,
} from "../lib/connectionPresets";
import { NU5_ORCHARD_MAINNET } from "../lib/zcashHeights";
import {
  clearOnDeviceForceRescan,
  markOnDeviceForceRescan,
} from "./onDeviceSapling";

const NETWORK_KEY = "nozy.ondevice.network";
const MAINNET_DIR_KEY = "nozy.ondevice.mainnet.dataDir";
const MAINNET_DB_KEY = "nozy.ondevice.mainnet.compactDb";
const MAINNET_BIRTHDAY_KEY = "nozy.ondevice.mainnet.birthday";
const TESTNET_BIRTHDAY_KEY = "nozy.ondevice.testnet.birthday";
const RECEIVE_ADDRESS_CACHE_KEY = "nozy.ondevice.receiveUa";

export async function currentPhoneNetwork(): Promise<PhoneNetwork> {
  const [stored, lwd] = await Promise.all([
    AsyncStorage.getItem(NETWORK_KEY),
    AsyncStorage.getItem(ONDEVICE_LWD_URL_KEY),
  ]);
  if (stored === "mainnet" || stored === "testnet") return stored;
  return phoneNetworkFromLwd(lwd ?? "");
}

async function tipHeight(url: string, network: PhoneNetwork): Promise<string> {
  try {
    const info = await lwdGetInfo(url);
    const height = Number(info.block_height) || Number(info.estimated_height) || 0;
    if (height > 0) return String(Math.floor(height));
  } catch {
    // The server can be unreachable. A floor still avoids scanning from genesis.
  }
  return network === "mainnet" ? String(NU5_ORCHARD_MAINNET) : "1";
}

/**
 * Point this phone at mainnet or testnet.
 * Each chain keeps its own compact blocks, notes, and birthday.
 */
export async function selectPhoneNetwork(
  network: PhoneNetwork,
  lwdOverride?: string,
): Promise<void> {
  const nextUrl = (lwdOverride?.trim() || lwdUrlForNetwork(network)).trim();
  const blocked = syncServerBlockReason(nextUrl);
  if (blocked) throw new Error(blocked);
  if (phoneNetworkFromLwd(nextUrl) !== network && !lwdOverride?.trim()) {
    throw new Error("That server does not match the selected network.");
  }

  const native = walletPaths();
  const nativeDir = native.walletDataDir.replace(/\/+$/, "");
  if (!nativeDir) throw new Error("This phone has no wallet folder yet.");

  const [currentLwd, currentDir, currentDb, currentBirthday, storedNetwork] =
    await Promise.all([
      AsyncStorage.getItem(ONDEVICE_LWD_URL_KEY),
      AsyncStorage.getItem(ONDEVICE_DATA_DIR_KEY),
      AsyncStorage.getItem(ONDEVICE_COMPACT_DB_KEY),
      AsyncStorage.getItem(ONDEVICE_BIRTHDAY_KEY),
      AsyncStorage.getItem(NETWORK_KEY),
    ]);
  const current: PhoneNetwork =
    storedNetwork === "mainnet" || storedNetwork === "testnet"
      ? storedNetwork
      : phoneNetworkFromLwd(currentLwd ?? "");
  if (current === network && (currentLwd ?? "").trim() === nextUrl) return;

  if (current === "mainnet") {
    const dir = currentDir?.trim() || native.walletDataDir;
    const db = currentDb?.trim() || native.compactDbPath;
    const saved: [string, string][] = [
      [MAINNET_DIR_KEY, dir],
      [MAINNET_DB_KEY, db],
    ];
    if (currentBirthday?.trim()) saved.push([MAINNET_BIRTHDAY_KEY, currentBirthday.trim()]);
    await AsyncStorage.multiSet(saved);
  }

  let nextDir = currentDir?.trim() || native.walletDataDir;
  let nextDb = currentDb?.trim() || native.compactDbPath;
  let birthday = currentBirthday?.trim() || "";
  let forceRescan = false;

  if (network === "testnet") {
    nextDir = `${nativeDir}/testnet`;
    nextDb = `${nextDir}/lwd_compact.sqlite`;
    birthday =
      (await AsyncStorage.getItem(TESTNET_BIRTHDAY_KEY))?.trim() ||
      (await tipHeight(nextUrl, "testnet"));
    forceRescan = current !== "testnet";
  } else if (current === "testnet") {
    const savedDir = (await AsyncStorage.getItem(MAINNET_DIR_KEY))?.trim() ?? "";
    const savedDb = (await AsyncStorage.getItem(MAINNET_DB_KEY))?.trim() ?? "";
    const savedBirthday = (await AsyncStorage.getItem(MAINNET_BIRTHDAY_KEY))?.trim() ?? "";
    if (savedDir && savedDb && !savedDir.endsWith("/testnet")) {
      nextDir = savedDir;
      nextDb = savedDb;
      birthday = savedBirthday || currentBirthday?.trim() || (await tipHeight(nextUrl, "mainnet"));
      forceRescan = false;
    } else {
      nextDir = `${nativeDir}/mainnet`;
      nextDb = `${nextDir}/lwd_compact.sqlite`;
      birthday = savedBirthday || currentBirthday?.trim() || (await tipHeight(nextUrl, "mainnet"));
      forceRescan = true;
    }
  } else if (!birthday) {
    birthday = await tipHeight(nextUrl, "mainnet");
  }

  await AsyncStorage.multiSet([
    [ONDEVICE_LWD_URL_KEY, nextUrl],
    [NETWORK_KEY, network],
    [ONDEVICE_DATA_DIR_KEY, nextDir],
    [ONDEVICE_COMPACT_DB_KEY, nextDb],
    [ONDEVICE_BIRTHDAY_KEY, birthday],
    [network === "testnet" ? TESTNET_BIRTHDAY_KEY : MAINNET_BIRTHDAY_KEY, birthday],
  ]);
  await AsyncStorage.removeItem(RECEIVE_ADDRESS_CACHE_KEY);
  if (forceRescan) await markOnDeviceForceRescan();
  else if (current !== network) await clearOnDeviceForceRescan();
}
