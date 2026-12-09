import AsyncStorage from "@react-native-async-storage/async-storage";
import { useEffect, useState } from "react";
import { Alert, ScrollView, StyleSheet, Text, View } from "react-native";
import { SafeAreaView } from "react-native-safe-area-context";
import { Button } from "../Button";
import { Input } from "../Input";
import { SettingsBackButton } from "./SettingsBackButton";
import { useWalletSession } from "../../context/WalletSessionContext";
import { isOnDeviceBackendAvailable } from "../../lib/walletBackend";
import {
  defaultHostedLwdUrl,
  localNodeBlockReason,
  syncServerBlockReason,
} from "../../lib/connectionPresets";
import { NU5_ORCHARD_MAINNET, parseRestoreHeight } from "../../lib/zcashHeights";
import { colors, fontSize, spacing } from "../../theme";

export const ONDEVICE_MNEMONIC_KEY = "nozy.ondevice.mnemonic";
export const ONDEVICE_DATA_DIR_KEY = "nozy.ondevice.dataDir";
export const ONDEVICE_COMPACT_DB_KEY = "nozy.ondevice.compactDb";
export const ONDEVICE_ZEBRA_URL_KEY = "nozy.ondevice.zebraUrl";
export const ONDEVICE_LWD_URL_KEY = "nozy.ondevice.lwdUrl";
export const ONDEVICE_PASSWORD_KEY = "nozy.ondevice.password";
/** Compact-sync birthday (first height to fetch). Create = LWD tip; restore = NU5 unless set. */
export const ONDEVICE_BIRTHDAY_KEY = "nozy.ondevice.birthday";
/** "create" (scan from tip) or "restore" (scan from birthday / NU5). */
export const ONDEVICE_WALLET_KIND_KEY = "nozy.ondevice.walletKind";

type Props = { onBack: () => void };

export function OnDeviceWalletSettings({ onBack }: Props) {
  const { backendMode, setBackendMode, isOnDeviceNativeAvailable } =
    useWalletSession();
  const [dataDir, setDataDir] = useState("nozy-wallet-data");
  const [compactDb, setCompactDb] = useState("nozy-wallet-data/lwd_compact.sqlite");
  const [zebraUrl, setZebraUrl] = useState("");
  const [lwdUrl, setLwdUrl] = useState(defaultHostedLwdUrl());
  const [birthday, setBirthday] = useState(String(NU5_ORCHARD_MAINNET));
  const [status, setStatus] = useState("");
  const [error, setError] = useState("");
  const available = isOnDeviceNativeAvailable || isOnDeviceBackendAvailable();

  useEffect(() => {
    void (async () => {
      const [d, c, z, l, b] = await Promise.all([
        AsyncStorage.getItem(ONDEVICE_DATA_DIR_KEY),
        AsyncStorage.getItem(ONDEVICE_COMPACT_DB_KEY),
        AsyncStorage.getItem(ONDEVICE_ZEBRA_URL_KEY),
        AsyncStorage.getItem(ONDEVICE_LWD_URL_KEY),
        AsyncStorage.getItem(ONDEVICE_BIRTHDAY_KEY),
      ]);
      if (d) setDataDir(d);
      if (c) setCompactDb(c);
      if (z && !localNodeBlockReason(z)) setZebraUrl(z);
      if (l && !syncServerBlockReason(l)) setLwdUrl(l);
      else setLwdUrl(defaultHostedLwdUrl());
      if (b) setBirthday(b);
    })();
  }, []);

  async function savePaths() {
    setError("");
    const lwd = lwdUrl.trim() || defaultHostedLwdUrl();
    const blocked = syncServerBlockReason(lwd) || localNodeBlockReason(zebraUrl);
    if (blocked) {
      setError(blocked);
      setStatus("");
      return;
    }
    await AsyncStorage.multiSet([
      [ONDEVICE_DATA_DIR_KEY, dataDir.trim()],
      [ONDEVICE_COMPACT_DB_KEY, compactDb.trim()],
      [ONDEVICE_ZEBRA_URL_KEY, zebraUrl.trim()],
      [ONDEVICE_LWD_URL_KEY, lwd],
      [ONDEVICE_BIRTHDAY_KEY, String(parseRestoreHeight(birthday))],
    ]);
    setStatus("On-device Sapling paths saved.");
  }

  async function enableOnDevice() {
    setError("");
    try {
      await savePaths();
      await setBackendMode("on_device");
      setStatus("Using the wallet on this phone.");
    } catch (e) {
      const msg = e instanceof Error ? e.message : String(e);
      setError(msg);
      Alert.alert("On-device unavailable", msg);
    }
  }

  async function useCompanion() {
    setError("");
    await setBackendMode("companion");
    setStatus("Backend mode: companion API.");
  }

  return (
    <SafeAreaView style={styles.safe} edges={["bottom"]}>
      <SettingsBackButton onPress={onBack} />
      <ScrollView
        contentContainerStyle={styles.container}
        keyboardShouldPersistTaps="handled"
      >
        <Text style={styles.title}>On-device wallet</Text>
        <Text style={styles.body}>
          Keys stay on this phone. Sync uses the Nozy server or a node on your
          home network. To see your recovery phrase, open Account and enter
          your wallet password.
        </Text>
        <Text style={styles.meta}>
          Native FFI: {available ? "available" : "not loaded"} · Mode:{" "}
          {backendMode}
        </Text>

        <Input
          label="Wallet data dir (absolute on device)"
          value={dataDir}
          onChangeText={setDataDir}
          autoCapitalize="none"
        />
        <Input
          label="Compact DB path"
          value={compactDb}
          onChangeText={setCompactDb}
          autoCapitalize="none"
        />
        <Input
          label="Zebrad JSON-RPC URL"
          value={zebraUrl}
          onChangeText={setZebraUrl}
          autoCapitalize="none"
        />
        <Input
          label="lightwalletd gRPC URL"
          value={lwdUrl}
          onChangeText={setLwdUrl}
          autoCapitalize="none"
        />
        <Input
          label="Sync from height (wallet birthday)"
          value={birthday}
          onChangeText={setBirthday}
          keyboardType="number-pad"
          autoCapitalize="none"
        />
        <Text style={styles.body}>
          New wallets start from the current network height. Restored wallets
          scan from {NU5_ORCHARD_MAINNET.toLocaleString()} unless you set a
          later height.
        </Text>

        <View style={styles.actions}>
          <Button label="Save paths" onPress={() => void savePaths()} />
          <Button
            label="Use on-device backend"
            onPress={() => void enableOnDevice()}
            disabled={!available}
          />
          <Button
            label="Use companion API"
            variant="secondary"
            onPress={() => void useCompanion()}
          />
        </View>
        {status ? <Text style={styles.ok}>{status}</Text> : null}
        {error ? <Text style={styles.err}>{error}</Text> : null}
      </ScrollView>
    </SafeAreaView>
  );
}

const styles = StyleSheet.create({
  safe: { flex: 1, backgroundColor: colors.background },
  container: { padding: spacing.lg, gap: spacing.md },
  title: {
    color: colors.text,
    fontSize: fontSize.xl,
    fontWeight: "700",
  },
  body: { color: colors.textMuted, fontSize: fontSize.sm, lineHeight: 20 },
  meta: { color: colors.textMuted, fontSize: fontSize.sm },
  actions: { gap: spacing.sm, marginTop: spacing.sm },
  ok: { color: colors.primary, fontSize: fontSize.sm },
  err: { color: "#c0392b", fontSize: fontSize.sm },
});
