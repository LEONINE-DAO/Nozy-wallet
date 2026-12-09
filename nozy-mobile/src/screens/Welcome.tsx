import { NativeStackScreenProps } from "@react-navigation/native-stack";
import AsyncStorage from "@react-native-async-storage/async-storage";
import * as Clipboard from "expo-clipboard";
import { useEffect, useState } from "react";
import { Platform, Pressable, ScrollView, StyleSheet, Text, View } from "react-native";
import { SafeAreaView } from "react-native-safe-area-context";
import { Button } from "../components/Button";
import {
  ONDEVICE_LWD_URL_KEY,
  ONDEVICE_ZEBRA_URL_KEY,
} from "../components/settings/OnDeviceWalletSettings";
import {
  defaultHostedLwdUrl,
  defaultLocalZebraUrl,
  localNodeBlockReason,
} from "../lib/connectionPresets";
import { AppLogo } from "../components/AppLogo";
import { Card } from "../components/Card";
import { ConnectionSetupFields } from "../components/ConnectionSetupFields";
import { Input } from "../components/Input";
import { Textarea } from "../components/Textarea";
import { useWalletSession } from "../context/WalletSessionContext";
import { api } from "../services/api";
import {
  createOnDeviceWallet,
  onDeviceWalletMeta,
  restoreOnDeviceWallet,
  unlockOnDeviceWallet,
} from "../services/onDeviceWallet";
import { colors, fontSize, radius, spacing } from "../theme";
import type { RootStackParamList } from "../types";

type Props = NativeStackScreenProps<RootStackParamList, "Welcome">;
type ViewState = "initial" | "create" | "restore" | "securityTips";
type SyncChoice = "ask" | "vps" | "own" | "local";

const SYNC_CHOICE_KEY = "nozy.sync.vpsChoice";

/**
 * Same login flow as desktop-client/src/pages/Welcome.tsx:
 * logo, Privacy by Default, Unlock / Create / Restore / mnemonic / security tips.
 */
export function WelcomeScreen({ navigation }: Props) {
  const {
    unlockSession,
    apiUrl,
    setApiUrl,
    apiKey,
    setApiKey,
    setBackendMode,
    isOnDeviceNativeAvailable,
  } = useWalletSession();
  const [view, setView] = useState<ViewState>("initial");
  const [isLoading, setIsLoading] = useState(false);
  const [checking, setChecking] = useState(true);
  const [apiReachable, setApiReachable] = useState(true);
  const [error, setError] = useState<string | null>(null);
  const [walletExistsOnDisk, setWalletExistsOnDisk] = useState(false);
  const [requiresPassword, setRequiresPassword] = useState(false);
  const [urlDraft, setUrlDraft] = useState(apiUrl);
  const [keyDraft, setKeyDraft] = useState(apiKey);
  const [connStatus, setConnStatus] = useState("");
  const [connError, setConnError] = useState("");
  const [syncChoice, setSyncChoice] = useState<SyncChoice>("ask");
  const [syncError, setSyncError] = useState("");
  const [localNodeUrl, setLocalNodeUrl] = useState(
    Platform.OS === "android" ? "http://10.0.2.2:8232" : defaultLocalZebraUrl(),
  );
  const [connSaving, setConnSaving] = useState(false);

  const [createPassword, setCreatePassword] = useState("");
  const [confirmPassword, setConfirmPassword] = useState("");
  const [showCreatePass, setShowCreatePass] = useState(false);
  const [showConfirmPass, setShowConfirmPass] = useState(false);
  const [generatedMnemonic, setGeneratedMnemonic] = useState<string | null>(
    null,
  );
  const [mnemonicCopied, setMnemonicCopied] = useState(false);
  const [copyFlash, setCopyFlash] = useState(false);

  const [mnemonic, setMnemonic] = useState("");
  const [restorePassword, setRestorePassword] = useState("");
  const [restoreHeight, setRestoreHeight] = useState("");
  const [showRestorePass, setShowRestorePass] = useState(false);
  const [replaceExisting, setReplaceExisting] = useState(false);
  const [unlockPassword, setUnlockPassword] = useState("");
  const [showUnlockPass, setShowUnlockPass] = useState(false);

  useEffect(() => {
    setUrlDraft(apiUrl);
    setKeyDraft(apiKey);
  }, [apiUrl, apiKey]);

  // Re-check after apiUrl/apiKey hydrate from storage (first mount often races).
  useEffect(() => {
    let cancelled = false;
    setChecking(true);
    void (async () => {
      if (isOnDeviceNativeAvailable) {
        try {
          const meta = await onDeviceWalletMeta();
          if (cancelled) return;
          setApiReachable(true);
          setWalletExistsOnDisk(meta.exists);
          setRequiresPassword(meta.hasPassword);
        } catch {
          if (cancelled) return;
          setApiReachable(true);
          setWalletExistsOnDisk(false);
          setRequiresPassword(false);
        } finally {
          if (!cancelled) setChecking(false);
        }
        return;
      }
      try {
        await Promise.race([
          api.health(),
          new Promise<never>((_, reject) =>
            setTimeout(() => reject(new Error("API health timed out")), 8000),
          ),
        ]);
        if (cancelled) return;
        setApiReachable(true);
        const info = await api.walletExists();
        if (cancelled) return;
        setWalletExistsOnDisk(info.exists);
        setRequiresPassword(Boolean(info.has_password));
      } catch {
        if (cancelled) return;
        setApiReachable(false);
        // Still offer Unlock — user may already have a wallet on this API.
        setWalletExistsOnDisk(true);
        setRequiresPassword(false);
      } finally {
        if (!cancelled) setChecking(false);
      }
    })();
    return () => {
      cancelled = true;
    };
  }, [apiUrl, apiKey, isOnDeviceNativeAvailable]);

  useEffect(() => {
    if (!isOnDeviceNativeAvailable) return;
    let cancelled = false;
    void (async () => {
      const [choice, zebra] = await Promise.all([
        AsyncStorage.getItem(SYNC_CHOICE_KEY),
        AsyncStorage.getItem(ONDEVICE_ZEBRA_URL_KEY),
      ]);
      if (cancelled) return;
      if (zebra?.trim() && !localNodeBlockReason(zebra)) {
        setLocalNodeUrl(zebra.trim());
        setSyncChoice("local");
        return;
      }
      if (zebra?.trim()) {
        await AsyncStorage.removeItem(ONDEVICE_ZEBRA_URL_KEY);
      }
      if (choice === "vps" || choice === "own") setSyncChoice(choice);
      else setSyncChoice("ask");
    })();
    return () => {
      cancelled = true;
    };
  }, [isOnDeviceNativeAvailable]);

  async function chooseNozyVps() {
    await AsyncStorage.multiSet([
      [ONDEVICE_LWD_URL_KEY, defaultHostedLwdUrl()],
      [SYNC_CHOICE_KEY, "vps"],
    ]);
    await AsyncStorage.removeItem(ONDEVICE_ZEBRA_URL_KEY);
    setSyncError("");
    setSyncChoice("vps");
  }

  async function chooseLocalNode() {
    const url =
      localNodeUrl.trim() ||
      (Platform.OS === "android" ? "http://10.0.2.2:8232" : defaultLocalZebraUrl());
    const blocked = localNodeBlockReason(url);
    if (blocked) {
      setSyncError(blocked);
      return;
    }
    setSyncError("");
    await AsyncStorage.multiSet([
      [ONDEVICE_ZEBRA_URL_KEY, url],
      [ONDEVICE_LWD_URL_KEY, defaultHostedLwdUrl()],
      [SYNC_CHOICE_KEY, "local"],
    ]);
    setLocalNodeUrl(url);
    setSyncChoice("local");
  }

  async function handleSaveConnection() {
    setConnSaving(true);
    setConnError("");
    setConnStatus("");
    setError(null);
    const previousUrl = apiUrl;
    const previousKey = apiKey;
    try {
      await setApiUrl(urlDraft);
      await setApiKey(keyDraft);
      await api.health();
      setApiReachable(true);
      setConnStatus("Connected to API");
      const info = await api.walletExists();
      setWalletExistsOnDisk(info.exists);
      setRequiresPassword(Boolean(info.has_password));
    } catch (e) {
      // Revert drafts that failed health so a bad URL does not stick.
      await setApiUrl(previousUrl);
      await setApiKey(previousKey);
      setUrlDraft(previousUrl);
      setKeyDraft(previousKey);
      setApiReachable(false);
      setConnError(
        e instanceof Error
          ? e.message
          : "Could not reach API. Check URL / key.",
      );
    } finally {
      setConnSaving(false);
    }
  }

  async function handleUnlockWallet() {
    setIsLoading(true);
    setError(null);
    try {
      if (isOnDeviceNativeAvailable) {
        await unlockOnDeviceWallet(unlockPassword);
        await setBackendMode("on_device");
        await unlockSession(unlockPassword);
        navigation.replace("Main");
        return;
      }
      const info = await api.walletExists();
      setWalletExistsOnDisk(info.exists);
      setRequiresPassword(Boolean(info.has_password));
      if (!info.exists) {
        setError("No wallet found on this API. Create or restore one first.");
        return;
      }
      const pwd = info.has_password ? unlockPassword : "";
      if (info.has_password && !pwd.trim()) {
        setError("Enter your wallet password to unlock.");
        return;
      }
      await api.unlockWallet(pwd);
      await unlockSession(pwd);
      navigation.replace("Main");
    } catch (err: unknown) {
      const message =
        err instanceof Error
          ? err.message
          : "Failed to unlock wallet. Check your password.";
      setError(message);
    } finally {
      setIsLoading(false);
    }
  }

  async function handleCreateWallet() {
    if (!createPassword.trim()) {
      setError("A password is required to create a wallet.");
      return;
    }
    if (createPassword !== confirmPassword) {
      setError("Passwords do not match");
      return;
    }
    setIsLoading(true);
    setError(null);
    try {
      if (isOnDeviceNativeAvailable) {
        const mnemonic = await createOnDeviceWallet(createPassword);
        setGeneratedMnemonic(mnemonic);
        setWalletExistsOnDisk(true);
        setRequiresPassword(Boolean(createPassword));
        await setBackendMode("on_device");
        await unlockSession(createPassword);
        return;
      }
      const response = await api.createWallet(createPassword);
      if (response.mnemonic) {
        setGeneratedMnemonic(response.mnemonic);
        setWalletExistsOnDisk(true);
        setRequiresPassword(Boolean(createPassword));
        await unlockSession(createPassword);
      } else {
        await unlockSession(createPassword);
        navigation.replace("Main");
      }
    } catch (err: unknown) {
      setError(
        err instanceof Error
          ? err.message
          : "Failed to create wallet. Please try again.",
      );
    } finally {
      setIsLoading(false);
    }
  }

  async function handleRestoreWallet() {
    if (!mnemonic.trim()) {
      setError("Mnemonic is required");
      return;
    }
    if (!restorePassword.trim()) {
      setError("A password is required to restore a wallet via the companion API.");
      return;
    }
    setIsLoading(true);
    setError(null);
    try {
      if (isOnDeviceNativeAvailable) {
        await restoreOnDeviceWallet(
          mnemonic.trim(),
          restorePassword,
          restoreHeight,
        );
        setWalletExistsOnDisk(true);
        setRequiresPassword(Boolean(restorePassword));
        await setBackendMode("on_device");
        await unlockSession(restorePassword);
        setView("securityTips");
        return;
      }
      await api.restoreWallet(mnemonic.trim(), restorePassword, {
        confirmOverwrite: replaceExisting,
      });
      setWalletExistsOnDisk(true);
      setRequiresPassword(Boolean(restorePassword));
      await unlockSession(restorePassword);
      setView("securityTips");
    } catch (err: unknown) {
      setError(
        err instanceof Error
          ? err.message
          : "Failed to restore wallet. Please check your mnemonic.",
      );
    } finally {
      setIsLoading(false);
    }
  }

  function handleBack() {
    setView("initial");
    setError(null);
    setCreatePassword("");
    setConfirmPassword("");
    setMnemonic("");
    setRestorePassword("");
    setGeneratedMnemonic(null);
  }

  async function handleMnemonicCopied() {
    if (!generatedMnemonic) return;
    await Clipboard.setStringAsync(generatedMnemonic);
    setMnemonicCopied(true);
    setCopyFlash(true);
    setTimeout(() => setCopyFlash(false), 2000);
  }

  async function handlePasteMnemonic() {
    const fromClipboard = (await Clipboard.getStringAsync()).trim();
    if (fromClipboard) setMnemonic(fromClipboard);
  }

  function handleMnemonicConfirmed() {
    setGeneratedMnemonic(null);
    setView("securityTips");
  }

  async function handleGetStarted() {
    if (!isOnDeviceNativeAvailable) {
      try {
        await api.walletStatus();
      } catch {
        // Best-effort; session should already be open after create/restore.
      }
    }
    setView("initial");
    navigation.replace("Main");
  }

  return (
    <SafeAreaView style={styles.safe}>
      <ScrollView
        contentContainerStyle={styles.scroll}
        keyboardShouldPersistTaps="handled"
      >
        <View style={styles.heroGlow} />

        <AppLogo variant="welcome" />
        <Text style={styles.brandTitle}>Privacy by Default.</Text>

        {generatedMnemonic ? (
          <View style={styles.section}>
            <Text style={styles.sectionTitle}>Save Your Recovery Phrase</Text>
            <Text style={styles.subtitle}>
              Write these 24 words down in order and keep them somewhere safe.
              You will need them to recover this wallet.
            </Text>
            <View style={styles.warnBox}>
              <Text style={styles.warnTitle}>
                Important: Never share your recovery phrase with anyone!
              </Text>
              <Text style={styles.warnBody}>
                Anyone with access to these words can control your wallet.
              </Text>
            </View>
            <Card variant="elevated" padding="md">
              <View style={styles.mnemonicGrid}>
                {generatedMnemonic.split(" ").map((word, index) => (
                  <View key={`${index}-${word}`} style={styles.mnemonicCell}>
                    <Text style={styles.mnemonicIndex}>{index + 1}.</Text>
                    <Text style={styles.mnemonicWord} selectable>
                      {word}
                    </Text>
                  </View>
                ))}
              </View>
            </Card>
            <Text style={styles.mnemonicPlain} selectable>
              {generatedMnemonic}
            </Text>
            <Button
              label={copyFlash ? "Copied!" : "Copy recovery phrase"}
              onPress={() => void handleMnemonicCopied()}
              variant={mnemonicCopied ? "secondary" : "primary"}
              size="lg"
            />
            <Button
              label="I've Saved My Recovery Phrase"
              onPress={handleMnemonicConfirmed}
              disabled={!mnemonicCopied}
              size="lg"
            />
          </View>
        ) : null}

        {!generatedMnemonic && view === "initial" ? (
          <View style={styles.section}>
            {!walletExistsOnDisk && !checking ? (
              <Text style={styles.lead}>
                {isOnDeviceNativeAvailable
                  ? "Keys stay on this phone. Sync uses the Nozy server or a node on your home network."
                  : "Experience private finance. Keys stay on this phone."}
              </Text>
            ) : null}

            {isOnDeviceNativeAvailable ? (
              <Card variant="elevated" padding="lg">
                <Text style={styles.sectionTitle}>Connect</Text>
                <Text style={styles.subtitle}>
                  Use a local node or the Nozy server. Keys stay on this phone.
                </Text>
                <Button
                  label="NozyWallet"
                  variant={syncChoice === "vps" ? "primary" : "secondary"}
                  onPress={() => void chooseNozyVps()}
                  size="lg"
                />
                <Button
                  label="Local node"
                  variant={syncChoice === "local" ? "primary" : "secondary"}
                  onPress={() => void chooseLocalNode()}
                  size="lg"
                />
                {syncChoice === "local" ? (
                  <>
                    <Input
                      label="Local node URL"
                      placeholder="http://10.0.2.2:8232"
                      value={localNodeUrl}
                      onChangeText={setLocalNodeUrl}
                      autoCapitalize="none"
                      autoCorrect={false}
                    />
                    <Button
                      label="Save local node"
                      onPress={() => void chooseLocalNode()}
                      size="lg"
                    />
                  </>
                ) : (
                  <Text style={styles.subtitle}>
                    NozyWallet sync uses {defaultHostedLwdUrl()}. A node on this
                    PC is http://10.0.2.2:8232 from the emulator.
                  </Text>
                )}
                {syncError ? <Text style={styles.error}>{syncError}</Text> : null}
              </Card>
            ) : null}

            {!checking && !apiReachable && !isOnDeviceNativeAvailable ? (
              <Card variant="elevated" padding="lg">
                <Text style={styles.sectionTitle}>Connect API first</Text>
                <Text style={styles.subtitle}>
                  This Expo Go / companion build cannot reach nozywallet-api.
                  Emulator default is http://10.0.2.2:3000. A native store
                  build keeps keys on the phone and does not need this.
                </Text>
                <ConnectionSetupFields
                  urlDraft={urlDraft}
                  keyDraft={keyDraft}
                  onUrlChange={setUrlDraft}
                  onKeyChange={setKeyDraft}
                  onSave={handleSaveConnection}
                  saving={connSaving}
                  status={connStatus}
                  error={connError}
                />
              </Card>
            ) : null}

            <View style={styles.unlockBlock}>
              <Text style={styles.sectionTitle}>Welcome back</Text>
              <Text style={styles.subtitle}>
                {requiresPassword
                  ? "Enter your password to unlock your wallet"
                  : "Unlock to open your existing wallet"}
              </Text>
              {checking ? (
                <Text style={styles.subtitle}>Checking wallet…</Text>
              ) : null}
              {requiresPassword ? (
                <>
                  <Input
                    label="Password"
                    placeholder="Enter your wallet password"
                    value={unlockPassword}
                    onChangeText={setUnlockPassword}
                    secureTextEntry={!showUnlockPass}
                    error={error || undefined}
                  />
                  <Pressable onPress={() => setShowUnlockPass((v) => !v)}>
                    <Text style={styles.toggle}>
                      {showUnlockPass ? "Hide password" : "Show password"}
                    </Text>
                  </Pressable>
                </>
              ) : error ? (
                <Text style={styles.error}>{error}</Text>
              ) : null}
              <Button
                label={isLoading ? "Unlocking..." : "Unlock Wallet"}
                onPress={() => void handleUnlockWallet()}
                loading={isLoading}
                disabled={
                  isLoading ||
                  (!isOnDeviceNativeAvailable && !apiReachable) ||
                  (requiresPassword && !unlockPassword.trim())
                }
                size="lg"
              />
            </View>

            <Text style={styles.orSetup}>or set up a different wallet</Text>
            <Text style={styles.subtitle}>
              {isOnDeviceNativeAvailable
                ? "Restore the same 24-word phrase as Desktop. Create makes a new seed on this phone."
                : "Use the same 24-word phrase as Nozy Desktop. Create makes a new address that will not match Desktop."}
            </Text>

            <View style={styles.actions}>
              <Button
                label="Restore Desktop wallet"
                onPress={() => {
                  setError(null);
                  setView("restore");
                }}
                disabled={!apiReachable}
                size="lg"
              />
              <Button
                label="Create New Wallet"
                variant="secondary"
                onPress={() => {
                  setError(null);
                  setView("create");
                }}
                disabled={!isOnDeviceNativeAvailable && !apiReachable}
                size="lg"
              />
            </View>
          </View>
        ) : null}

        {!generatedMnemonic && view === "create" ? (
          <View style={styles.section}>
            <Card variant="elevated" padding="lg">
              <Text style={styles.sectionTitle}>Create New Wallet</Text>
              <Text style={styles.subtitle}>
                Choose a password. Write down the 24 words on the next screen.
              </Text>
              <Input
                label="Password"
                placeholder="Enter a strong password"
                value={createPassword}
                onChangeText={setCreatePassword}
                secureTextEntry={!showCreatePass}
              />
              <Pressable onPress={() => setShowCreatePass((v) => !v)}>
                <Text style={styles.toggle}>
                  {showCreatePass ? "Hide password" : "Show password"}
                </Text>
              </Pressable>
              <Input
                label="Confirm Password"
                placeholder="Confirm your password"
                value={confirmPassword}
                onChangeText={setConfirmPassword}
                secureTextEntry={!showConfirmPass}
                error={error || undefined}
              />
              <Pressable onPress={() => setShowConfirmPass((v) => !v)}>
                <Text style={styles.toggle}>
                  {showConfirmPass ? "Hide password" : "Show password"}
                </Text>
              </Pressable>
              <Button
                label={isLoading ? "Creating..." : "Create Wallet"}
                onPress={() => void handleCreateWallet()}
                loading={isLoading}
                size="lg"
              />
              <Button label="Back" variant="ghost" onPress={handleBack} />
            </Card>
          </View>
        ) : null}

        {!generatedMnemonic && view === "restore" ? (
          <View style={styles.section}>
            <Card variant="elevated" padding="lg">
              <Text style={styles.sectionTitle}>Restore Desktop wallet</Text>
              <Text style={styles.subtitle}>
                Paste or type your 24-word recovery phrase. Use the same phrase
                as your other Nozy wallets.
              </Text>
              <Textarea
                label="Recovery phrase"
                placeholder="Paste or type your 24 words"
                value={mnemonic}
                onChangeText={setMnemonic}
                autoCapitalize="none"
                autoCorrect={false}
                spellCheck={false}
                textContentType="none"
                autoComplete="off"
                importantForAutofill="no"
                contextMenuHidden={false}
              />
              <Button
                label="Paste from clipboard"
                variant="secondary"
                onPress={() => void handlePasteMnemonic()}
              />
              <Input
                label="New Password"
                placeholder="Set a password for this device"
                value={restorePassword}
                onChangeText={setRestorePassword}
                secureTextEntry={!showRestorePass}
              />
              {isOnDeviceNativeAvailable ? (
                <Input
                  label="Birthday height"
                  placeholder="Block height where this wallet started"
                  value={restoreHeight}
                  onChangeText={setRestoreHeight}
                  keyboardType="number-pad"
                  autoCapitalize="none"
                />
              ) : null}
              {isOnDeviceNativeAvailable ? (
                <Text style={styles.subtitle}>
                  Nozy scans forward from this block for your notes. Use the
                  height from when this wallet was created.
                </Text>
              ) : null}
              <Pressable onPress={() => setShowRestorePass((v) => !v)}>
                <Text style={styles.toggle}>
                  {showRestorePass ? "Hide password" : "Show password"}
                </Text>
              </Pressable>
              {walletExistsOnDisk && !isOnDeviceNativeAvailable ? (
                <Pressable
                  onPress={() => setReplaceExisting((v) => !v)}
                  style={{ marginBottom: spacing.md }}
                >
                  <Text style={styles.subtitle}>
                    {replaceExisting ? "☑" : "☐"} Replace the wallet on this API
                    with this phrase. Required if the phone was pointing at a
                    different wallet. Do not check this against Desktop on this
                    PC unless you intend to overwrite it.
                  </Text>
                </Pressable>
              ) : null}
              {error ? <Text style={styles.error}>{error}</Text> : null}
              <Button
                label={isLoading ? "Restoring..." : "Restore Desktop wallet"}
                onPress={() => void handleRestoreWallet()}
                loading={isLoading}
                disabled={
                  isLoading ||
                  (!isOnDeviceNativeAvailable &&
                    walletExistsOnDisk &&
                    !replaceExisting)
                }
                size="lg"
              />
              <Button label="Back" variant="ghost" onPress={handleBack} />
            </Card>
          </View>
        ) : null}

        {!generatedMnemonic && view === "securityTips" ? (
          <View style={styles.section}>
            <Text style={styles.sectionTitle}>A few security tips</Text>
            <Text style={styles.subtitle}>Keep your wallet and funds safe</Text>
            <View style={styles.tip}>
              <Text style={styles.tipTitle}>
                Never share your recovery phrase
              </Text>
              <Text style={styles.tipBody}>
                Nozy Wallet and no one else will ever ask for it. Anyone with
                these words can control your funds.
              </Text>
            </View>
            <View style={styles.tip}>
              <Text style={styles.tipTitle}>Verify addresses before sending</Text>
              <Text style={styles.tipBody}>
                Always double-check the recipient address. Transactions cannot
                be reversed.
              </Text>
            </View>
            <View style={styles.tip}>
              <Text style={styles.tipTitle}>Sync your wallet</Text>
              <Text style={styles.tipBody}>
                After unlocking, sync to load your balance and transaction
                history from the network.
              </Text>
            </View>
            <View style={styles.tip}>
              <Text style={styles.tipTitle}>Keep your app updated</Text>
              <Text style={styles.tipBody}>
                Updates include security fixes. Download only from official
                sources.
              </Text>
            </View>
            <Button
              label="Get started"
              onPress={() => void handleGetStarted()}
              size="lg"
            />
          </View>
        ) : null}
      </ScrollView>
    </SafeAreaView>
  );
}

const styles = StyleSheet.create({
  safe: {
    flex: 1,
    backgroundColor: colors.background,
  },
  scroll: {
    flexGrow: 1,
    padding: spacing.lg,
    paddingBottom: spacing.xl,
    alignItems: "center",
  },
  heroGlow: {
    position: "absolute",
    top: 0,
    left: 0,
    right: 0,
    height: 220,
    backgroundColor: "rgba(200, 204, 212, 0.08)",
  },
  brandTitle: {
    color: colors.primary,
    fontSize: fontSize.xl,
    fontWeight: "800",
    textAlign: "center",
    marginBottom: spacing.lg,
    letterSpacing: -0.5,
  },
  section: {
    width: "100%",
    maxWidth: 480,
    gap: spacing.md,
  },
  unlockBlock: {
    gap: spacing.md,
  },
  sectionTitle: {
    color: colors.text,
    fontSize: fontSize.lg,
    fontWeight: "700",
    textAlign: "center",
  },
  lead: {
    color: colors.textMuted,
    fontSize: fontSize.md,
    lineHeight: 24,
    textAlign: "center",
    marginBottom: spacing.sm,
  },
  subtitle: {
    color: colors.textMuted,
    fontSize: fontSize.sm,
    lineHeight: 20,
    textAlign: "center",
  },
  orSetup: {
    color: colors.textMuted,
    fontSize: fontSize.sm,
    textAlign: "center",
  },
  actions: {
    gap: spacing.md,
    marginTop: spacing.sm,
  },
  error: {
    color: colors.error,
    fontSize: fontSize.sm,
    textAlign: "center",
  },
  toggle: {
    color: colors.primary,
    fontSize: fontSize.sm,
    marginTop: -spacing.sm,
  },
  warnBox: {
    backgroundColor: colors.warnBg,
    borderWidth: 1,
    borderColor: colors.warn,
    borderRadius: radius.lg,
    padding: spacing.md,
    gap: spacing.xs,
  },
  warnTitle: {
    color: colors.warn,
    fontSize: fontSize.sm,
    fontWeight: "700",
  },
  warnBody: {
    color: colors.textMuted,
    fontSize: fontSize.xs,
  },
  mnemonicGrid: {
    flexDirection: "row",
    flexWrap: "wrap",
    gap: spacing.sm,
  },
  mnemonicCell: {
    width: "30%",
    flexGrow: 1,
    flexDirection: "row",
    alignItems: "center",
    gap: spacing.xs,
    backgroundColor: colors.surface,
    borderRadius: radius.sm,
    padding: spacing.sm,
  },
  mnemonicIndex: {
    color: colors.textMuted,
    fontSize: fontSize.xs,
    fontFamily: "monospace",
    width: 22,
  },
  mnemonicWord: {
    color: colors.text,
    fontSize: fontSize.sm,
    fontWeight: "600",
  },
  mnemonicPlain: {
    color: colors.text,
    fontSize: fontSize.sm,
    lineHeight: 22,
    textAlign: "center",
  },
  tip: {
    backgroundColor: colors.surface,
    borderRadius: radius.xl,
    borderWidth: 1,
    borderColor: colors.border,
    padding: spacing.md,
    gap: spacing.xs,
  },
  tipTitle: {
    color: colors.text,
    fontSize: fontSize.md,
    fontWeight: "700",
  },
  tipBody: {
    color: colors.textMuted,
    fontSize: fontSize.sm,
    lineHeight: 20,
  },
});
