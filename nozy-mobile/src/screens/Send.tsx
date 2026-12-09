import { CompositeScreenProps, useFocusEffect } from "@react-navigation/native";
import type { BottomTabScreenProps } from "@react-navigation/bottom-tabs";
import type { NativeStackScreenProps } from "@react-navigation/native-stack";
import { useCallback, useEffect, useState } from "react";
import {
  KeyboardAvoidingView,
  Platform,
  ScrollView,
  StyleSheet,
  Switch,
  Text,
  View,
} from "react-native";
import { SafeAreaView } from "react-native-safe-area-context";
import { Button } from "../components/Button";
import { Input } from "../components/Input";
import { PageHeader } from "../components/PageHeader";
import { useWalletSession } from "../context/WalletSessionContext";
import { api } from "../services/api";
import {
  onDeviceSendPayment,
  onDeviceShieldedSnapshot,
  onDeviceSpendableZec,
} from "../services/onDeviceWallet";
import { subscribeWalletSync } from "../services/walletAutoSync";
import { loadHideBalances } from "../lib/displayPrefs";
import { formatUsd, getZecUsdPrice } from "../lib/zecPrice";
import {
  classifyRecipientInput,
  formatCheckingZnsLabel,
  formatInvalidRecipientLabel,
  formatUnresolvedZnsLabel,
  formatValidAddressLabel,
  formatValidZnsLabel,
  resolveSendRecipient,
  resolveZnsName,
  type ZnsRegistration,
} from "../lib/zns";
import {
  feeExceedsSourceMessage,
  formatZats,
  maxSendableZats,
  normalizeZecAmountInput,
  parseZecAmount,
  phoneSendFeeZats,
  zecToZats,
} from "../lib/sendFee";
import { tryParsePaymentInput } from "../lib/zip321";
import { takePendingPaymentUri } from "../lib/pendingPaymentUri";
import { colors, fontSize, spacing } from "../theme";
import type { MainTabParamList, RootStackParamList } from "../types";

type Props = CompositeScreenProps<
  BottomTabScreenProps<MainTabParamList, "Send">,
  NativeStackScreenProps<RootStackParamList>
>;

async function lookupPublicZns(
  name: string,
  network?: "mainnet" | "testnet",
): Promise<ZnsRegistration | null> {
  return resolveZnsName(name, network ?? "mainnet");
}

async function resolveRecipientOrThrow(raw: string): Promise<string> {
  const result = await resolveSendRecipient(raw, lookupPublicZns, "mainnet");
  if (result.kind === "address") return result.address;
  if (result.kind === "name") return result.registration.address;
  if (result.kind === "unresolved") {
    throw new Error(formatUnresolvedZnsLabel(result.name));
  }
  throw new Error(result.message);
}

function usdForZec(zec: number, usdPerZec: number | null): string | null {
  if (usdPerZec == null || usdPerZec <= 0 || !Number.isFinite(zec)) return null;
  return formatUsd(zec * usdPerZec);
}

export function SendScreen({ navigation, route }: Props) {
  const { password, backendMode } = useWalletSession();
  const [recipient, setRecipient] = useState(route.params?.recipient ?? "");
  const [amount, setAmount] = useState("");
  const [memo, setMemo] = useState("");
  const [loading, setLoading] = useState(false);
  const [error, setError] = useState("");
  const [result, setResult] = useState("");
  const [recipientStatus, setRecipientStatus] = useState("");
  const [recipientStatusTone, setRecipientStatusTone] = useState<"ok" | "bad" | "muted">(
    "muted",
  );
  const [spendable, setSpendable] = useState<number | null>(null);
  const [maxNoteZats, setMaxNoteZats] = useState<number | null>(null);
  const [unspentNoteCount, setUnspentNoteCount] = useState(0);
  const [usdPerZec, setUsdPerZec] = useState<number | null>(null);
  const [priceReady, setPriceReady] = useState(false);
  const [hideBalances, setHideBalances] = useState(false);
  const [fasterInclusion, setFasterInclusion] = useState(true);
  const [marginalFeeZats, setMarginalFeeZats] = useState<number | null>(null);
  const [quotedFeeZats, setQuotedFeeZats] = useState<number | null>(null);
  const onDevice = backendMode === "on_device";

  const loadSpendable = useCallback(async () => {
    try {
      if (onDevice) {
        const snap = await onDeviceShieldedSnapshot();
        const unspent = snap.notes.filter((note) => !note.spent);
        const largest = unspent.reduce((max, note) => Math.max(max, zecToZats(note.value_zec)), 0);
        setSpendable(snap.unspentZec);
        setMaxNoteZats(largest);
        setUnspentNoteCount(unspent.length);
        return;
      }
      setMaxNoteZats(null);
      setUnspentNoteCount(0);
      const balanceRes = await api.getBalance();
      setSpendable(balanceRes.available_zec ?? balanceRes.balance_zec);
    } catch {
      setSpendable(null);
    }
  }, [onDevice]);

  useFocusEffect(
    useCallback(() => {
      void loadHideBalances().then(setHideBalances);
      void loadSpendable();
      void getZecUsdPrice().then((rate) => {
        setUsdPerZec(rate);
        setPriceReady(true);
      });
    }, [loadSpendable]),
  );

  useEffect(() => {
    return subscribeWalletSync((event) => {
      if (event.type === "done") void loadSpendable();
    });
  }, [loadSpendable]);

  useEffect(() => {
    if (route.params?.recipient) {
      setRecipient(route.params.recipient);
    }
  }, [route.params?.recipient]);

  useEffect(() => {
    let cancelled = false;
    setQuotedFeeZats(null);
    api
      .estimateFee({ priority: fasterInclusion, memo: memo.trim() || undefined })
      .then((quote) => {
        if (cancelled) return;
        setQuotedFeeZats(quote.fee_zatoshis);
        setMarginalFeeZats(quote.marginal_fee_zatoshis ?? null);
      })
      .catch(() => {
        if (!cancelled) setQuotedFeeZats(null);
      });
    return () => {
      cancelled = true;
    };
  }, [fasterInclusion, memo]);

  useEffect(() => {
    const trimmed = recipient.trim();
    const classified = classifyRecipientInput(trimmed, "mainnet");
    if (classified.kind === "empty") {
      setRecipientStatus("");
      setRecipientStatusTone("muted");
      return;
    }
    if (classified.kind === "valid_address") {
      setRecipientStatus(formatValidAddressLabel());
      setRecipientStatusTone("ok");
      return;
    }
    if (classified.kind === "invalid") {
      setRecipientStatus(formatInvalidRecipientLabel(classified.message));
      setRecipientStatusTone("bad");
      return;
    }
    let cancelled = false;
    setRecipientStatus(formatCheckingZnsLabel());
    setRecipientStatusTone("muted");
    const timer = setTimeout(() => {
      void (async () => {
        try {
          const result = await resolveSendRecipient(trimmed, lookupPublicZns, "mainnet");
          if (cancelled) return;
          if (result.kind === "name") {
            setRecipientStatus(
              formatValidZnsLabel(result.name, result.registration.address),
            );
            setRecipientStatusTone("ok");
            return;
          }
          if (result.kind === "unresolved") {
            setRecipientStatus(formatUnresolvedZnsLabel(result.name));
            setRecipientStatusTone("bad");
            return;
          }
          if (result.kind === "address") {
            setRecipientStatus(formatValidAddressLabel());
            setRecipientStatusTone("ok");
            return;
          }
          setRecipientStatus(formatInvalidRecipientLabel(result.message));
          setRecipientStatusTone("bad");
        } catch (e) {
          if (cancelled) return;
          setRecipientStatus(
            e instanceof Error ? e.message : "Could not check Zcash name.",
          );
          setRecipientStatusTone("bad");
        }
      })();
    }, 450);
    return () => {
      cancelled = true;
      clearTimeout(timer);
    };
  }, [recipient]);

  function openStackScreen(name: "AddressBook" | "Keystone") {
    navigation.getParent()?.navigate(name);
  }

  async function handleSend() {
    setError("");
    setResult("");
    const parsed = parseZecAmount(amount);
    if (!recipient.trim() || Number.isNaN(parsed) || parsed <= 0) {
      setError("Enter a valid recipient and amount");
      return;
    }

    const feeZatsNow =
      quotedFeeZats ??
      phoneSendFeeZats(memo, { priority: fasterInclusion, marginalFeeZats });
    const sourceZatsNow = onDevice
      ? maxNoteZats
      : spendable == null
        ? null
        : zecToZats(spendable);
    const maxSendNow = sourceZatsNow == null ? null : maxSendableZats(sourceZatsNow, feeZatsNow);
    if (maxSendNow != null && zecToZats(parsed) > maxSendNow) {
      setError(feeExceedsSourceMessage(feeZatsNow, maxSendNow, onDevice && unspentNoteCount > 1));
      return;
    }

    setLoading(true);
    try {
      if (backendMode === "on_device") {
        const spendableNow = await onDeviceSpendableZec();
        if (spendableNow <= 0 || parsed > spendableNow) {
          throw new Error("No spendable ZEC yet.");
        }
        const resolved = await resolveRecipientOrThrow(recipient);
        if (resolved !== recipient.trim()) {
        }
        const txid = await onDeviceSendPayment({
          recipient: resolved,
          amountZec: parsed,
          memo: memo.trim() || undefined,
          priority: fasterInclusion,
          marginalFeeZats,
        });
        setResult(`Sent. TXID ${txid}`);
        setAmount("");
        setMemo("");
        return;
      }
      const resolved = await resolveRecipientOrThrow(recipient);
      if (resolved !== recipient.trim()) {
      }
      const res = await api.sendTransaction({
        recipient: resolved,
        amount: parsed,
        memo: memo.trim() || undefined,
        priority: fasterInclusion,
        password: password || undefined,
      });
      if (res.success) {
        setResult(res.message);
        setAmount("");
        setMemo("");
      } else {
        setError(res.message);
      }
    } catch (e) {
      const message = e instanceof Error ? e.message : "Send failed";
      setError(message);
    } finally {
      setLoading(false);
    }
  }

  const feeZats =
    quotedFeeZats ?? phoneSendFeeZats(memo, { priority: fasterInclusion, marginalFeeZats });
  const sourceZats = onDevice
    ? maxNoteZats
    : spendable == null
      ? null
      : zecToZats(spendable);
  const maxSendZats = sourceZats == null ? null : maxSendableZats(sourceZats, feeZats);
  const parsedAmount = parseZecAmount(amount);
  const amountZats = zecToZats(parsedAmount);
  const feeBlocksSend = maxSendZats != null && amountZats > maxSendZats;
  const feeWarning = feeBlocksSend
    ? feeExceedsSourceMessage(feeZats, maxSendZats, onDevice && unspentNoteCount > 1)
    : "";
  const sendUsd =
    Number.isFinite(parsedAmount) && parsedAmount > 0
      ? usdForZec(parsedAmount, usdPerZec)
      : null;
  const balanceUsd = spendable != null ? usdForZec(spendable, usdPerZec) : null;
  const balanceText =
    spendable == null ? "—" : hideBalances ? "••••••••" : spendable.toFixed(8);

  return (
    <SafeAreaView style={styles.safe} edges={["top"]}>
      <KeyboardAvoidingView
        style={styles.flex}
        behavior={Platform.OS === "ios" ? "padding" : undefined}
      >
        <ScrollView contentContainerStyle={styles.container}>
          <PageHeader
            title="Send"
            description="Shielded ZEC to a u1… address or Zcash name."
          />

          <View style={styles.balanceBox}>
            <Text style={styles.eyebrow}>Spendable</Text>
            <Text style={styles.balance}>
              {balanceText}
              <Text style={styles.zec}> ZEC</Text>
            </Text>
            {hideBalances || !priceReady ? null : (
              <Text style={styles.fiat}>
                {balanceUsd != null ? `≈ ${balanceUsd}` : "USD price unavailable"}
              </Text>
            )}
          </View>

          <Input
            label="Recipient"
            value={recipient}
            onChangeText={(t) => {
              setRecipient(t);
            }}
            autoCapitalize="none"
            placeholder="u1… or nozywallet.zec"
          />
          {recipientStatus ? (
            <Text
              style={
                recipientStatusTone === "ok"
                  ? styles.ok
                  : recipientStatusTone === "bad"
                    ? styles.bad
                    : styles.mutedStatus
              }
            >
              {recipientStatus}
            </Text>
          ) : null}
          <Button
            label="Pick from address book"
            variant="ghost"
            size="sm"
            onPress={() => openStackScreen("AddressBook")}
          />

          <Input
            label="Amount (ZEC)"
            value={amount}
            onChangeText={(t) => {
              setAmount(normalizeZecAmountInput(t));
              setError("");
            }}
            keyboardType="decimal-pad"
            placeholder="0.001"
          />
          {amount.trim() && priceReady ? (
            <Text style={styles.sendUsd}>
              {sendUsd != null ? `≈ ${sendUsd} USD` : "USD price unavailable"}
            </Text>
          ) : null}

          <Input
            label="Memo (optional)"
            value={memo}
            onChangeText={setMemo}
            placeholder="Private memo"
          />

          <View style={styles.inclusionRow}>
            <View style={styles.inclusionCopy}>
              <Text style={styles.inclusionTitle}>Faster inclusion (10× standard fee)</Text>
              <Text style={styles.fee}>
                Pays ten times the fee reported by the node. Turn off to pay the standard fee.
              </Text>
            </View>
            <Switch value={fasterInclusion} onValueChange={setFasterInclusion} />
          </View>
          <Text style={styles.fee}>
            Network fee {formatZats(feeZats)} ZEC
            {fasterInclusion ? " (10× standard)" : " (standard)"}
          </Text>
          {maxSendZats != null && !hideBalances ? (
            <Text style={styles.fee}>You can send up to {formatZats(maxSendZats)} ZEC</Text>
          ) : null}
          {feeWarning ? <Text style={styles.error}>{feeWarning}</Text> : null}

          {error ? <Text style={styles.error}>{error}</Text> : null}
          {result ? <Text style={styles.ok}>{result}</Text> : null}

          <Button
            label="Send ZEC"
            onPress={() => void handleSend()}
            loading={loading}
            disabled={feeBlocksSend}
          />
          {backendMode === "on_device" ? null : (
            <Button
              label="Send with Keystone"
              variant="secondary"
              onPress={() => openStackScreen("Keystone")}
            />
          )}
        </ScrollView>
      </KeyboardAvoidingView>
    </SafeAreaView>
  );
}

const styles = StyleSheet.create({
  safe: { flex: 1, backgroundColor: colors.background },
  flex: { flex: 1 },
  container: { padding: spacing.lg, gap: spacing.md, paddingBottom: spacing.xl },
  balanceBox: { gap: spacing.xs },
  eyebrow: {
    color: colors.primary,
    fontSize: 10,
    fontWeight: "700",
    textTransform: "uppercase",
    letterSpacing: 2,
  },
  balance: {
    color: colors.primary,
    fontSize: fontSize.xl,
    fontWeight: "800",
  },
  zec: {
    fontSize: fontSize.sm,
    fontWeight: "600",
    color: colors.textFaint,
  },
  fiat: {
    color: "rgba(57, 255, 159, 0.7)",
    fontSize: fontSize.sm,
    fontWeight: "600",
  },
  sendUsd: {
    color: "rgba(57, 255, 159, 0.85)",
    fontSize: fontSize.sm,
    fontWeight: "600",
    marginTop: -spacing.sm,
  },
  fee: { color: colors.textFaint, fontSize: fontSize.sm },
  inclusionRow: { flexDirection: "row", alignItems: "center", gap: spacing.md },
  inclusionCopy: { flex: 1, gap: spacing.xs },
  inclusionTitle: { color: colors.text, fontSize: fontSize.sm, fontWeight: "600" },
  error: { color: colors.error, fontSize: fontSize.sm },
  ok: { color: colors.success, fontSize: fontSize.sm },
  bad: { color: colors.error, fontSize: fontSize.sm, fontWeight: "600" },
  mutedStatus: { color: colors.textFaint, fontSize: fontSize.sm },
});
