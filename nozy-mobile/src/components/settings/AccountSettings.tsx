import { useEffect, useState } from "react";
import { ScrollView, StyleSheet, Text } from "react-native";
import { SafeAreaView } from "react-native-safe-area-context";
import * as Clipboard from "expo-clipboard";
import { Button } from "../Button";
import { Input } from "../Input";
import { SettingsBackButton } from "./SettingsBackButton";
import { onDeviceReceiveAddress } from "../../services/onDeviceWallet";
import { api } from "../../services/api";
import { useWalletSession } from "../../context/WalletSessionContext";
import { getSecret } from "../../lib/secretStorage";
import { colors, fontSize, spacing } from "../../theme";
import {
  ONDEVICE_MNEMONIC_KEY,
  ONDEVICE_PASSWORD_KEY,
} from "./OnDeviceWalletSettings";

type Props = { onBack: () => void };

export function AccountSettings({ onBack }: Props) {
  const { backendMode, password: sessionPassword } = useWalletSession();
  const [address, setAddress] = useState("");
  const [copied, setCopied] = useState(false);
  const [error, setError] = useState("");
  const [revealPassword, setRevealPassword] = useState("");
  const [showRevealPass, setShowRevealPass] = useState(false);
  const [seedPhrase, setSeedPhrase] = useState("");
  const [seedCopied, setSeedCopied] = useState(false);
  const [revealing, setRevealing] = useState(false);

  useEffect(() => {
    if (backendMode !== "on_device") return;
    void (async () => {
      try {
        const res = await onDeviceReceiveAddress();
        setAddress(res.address);
      } catch (e) {
        setError(e instanceof Error ? e.message : "Could not load address");
      }
    })();
  }, [backendMode]);

  async function copyAddress() {
    if (!address) return;
    await Clipboard.setStringAsync(address);
    setCopied(true);
    setTimeout(() => setCopied(false), 2000);
  }

  async function revealSeed() {
    setError("");
    setRevealing(true);
    try {
      if (backendMode === "on_device") {
        const storedPassword = (await getSecret(ONDEVICE_PASSWORD_KEY)) ?? "";
        const expected = storedPassword || sessionPassword;
        if (expected && revealPassword !== expected) {
          setError("Enter your wallet password to show the recovery phrase.");
          setSeedPhrase("");
          return;
        }
        const mnemonic = (await getSecret(ONDEVICE_MNEMONIC_KEY)) ?? "";
        if (!mnemonic.trim()) {
          setError("No recovery phrase is stored on this phone.");
          setSeedPhrase("");
          return;
        }
        setSeedPhrase(mnemonic.trim());
        return;
      }
      const { value } = await api.revealMnemonic(revealPassword);
      setSeedPhrase(value);
    } catch (e) {
      setSeedPhrase("");
      setError(
        e instanceof Error ? e.message : "Could not show the recovery phrase.",
      );
    } finally {
      setRevealing(false);
    }
  }

  function hideSeed() {
    setSeedPhrase("");
    setRevealPassword("");
    setSeedCopied(false);
  }

  async function copySeed() {
    if (!seedPhrase) return;
    await Clipboard.setStringAsync(seedPhrase);
    setSeedCopied(true);
    setTimeout(() => setSeedCopied(false), 2000);
  }

  return (
    <SafeAreaView style={styles.safe} edges={["bottom"]}>
      <SettingsBackButton onPress={onBack} />
      <ScrollView
        contentContainerStyle={styles.container}
        keyboardShouldPersistTaps="handled"
      >
        <Text style={styles.title}>Account</Text>
        <Text style={styles.body}>
          This phone holds your Nozy wallet. Keys stay here. Use Receive to
          share your unified address.
        </Text>
        {address ? (
          <>
            <Text style={styles.label}>Unified address</Text>
            <Text style={styles.address} selectable>
              {address}
            </Text>
            <Button
              label={copied ? "Copied!" : "Copy address"}
              onPress={() => void copyAddress()}
            />
          </>
        ) : (
          <Text style={styles.body}>
            Unlock the wallet to see your address.
          </Text>
        )}
        {error ? <Text style={styles.error}>{error}</Text> : null}

        <Text style={styles.title}>Recovery phrase</Text>
        <Text style={styles.body}>
          Enter your wallet password to show the 24 words. Anyone with this
          phrase can spend your funds.
        </Text>
        <Input
          label="Wallet password"
          value={revealPassword}
          onChangeText={setRevealPassword}
          secureTextEntry={!showRevealPass}
          autoCapitalize="none"
          autoCorrect={false}
          textContentType="password"
        />
        <Button
          label={showRevealPass ? "Hide password" : "Show password"}
          variant="ghost"
          onPress={() => setShowRevealPass((v) => !v)}
        />
        {seedPhrase ? (
          <>
            <Text style={styles.seed} selectable>
              {seedPhrase}
            </Text>
            <Button
              label={seedCopied ? "Copied!" : "Copy recovery phrase"}
              onPress={() => void copySeed()}
            />
            <Button label="Hide phrase" variant="secondary" onPress={hideSeed} />
          </>
        ) : (
          <Button
            label={revealing ? "Checking..." : "Show recovery phrase"}
            onPress={() => void revealSeed()}
            loading={revealing}
          />
        )}
      </ScrollView>
    </SafeAreaView>
  );
}

const styles = StyleSheet.create({
  safe: { flex: 1, backgroundColor: colors.background },
  container: { padding: spacing.lg, gap: spacing.md },
  title: { color: colors.text, fontSize: fontSize.xl, fontWeight: "700" },
  body: { color: colors.textMuted, fontSize: fontSize.sm, lineHeight: 20 },
  label: { color: colors.textMuted, fontSize: fontSize.sm, fontWeight: "600" },
  address: {
    color: colors.text,
    fontSize: 12,
    fontFamily: "monospace",
    lineHeight: 18,
  },
  error: { color: "#c0392b", fontSize: fontSize.sm },
  seed: {
    color: colors.text,
    fontSize: fontSize.sm,
    lineHeight: 22,
    fontFamily: "monospace",
  },
});
