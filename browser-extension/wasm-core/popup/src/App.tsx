import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import {
  extensionApi,
  getCompanionPrefs,
  setCompanionPrefs,
  type PendingApproval,
  type TxStateEntry,
  type WalletScanProgressResult,
  type WalletStatus
} from "./lib/extensionApi";
import QRCode from "react-qr-code";
import { AppHeader } from "./components/AppHeader";
import { BottomNav, MORE_VIEWS, MoreSheet } from "./components/BottomNav";
import { FullWalletShell } from "./components/FullWalletShell";
import { NetworkPrivacyPanel, SendEgressBadge } from "./components/NetworkPrivacyPanel";
import { BrowserView, NymVpnPromoCard } from "./components/BrowserView";
import { NodeConnectCard } from "./components/NodeConnectCard";
import { SeedBackupPanel } from "./components/SeedBackupPanel";
import { AccountSwitcher, AccountsCard } from "./components/AccountsCard";
import { ActivityView } from "./components/ActivityView";
import { ZebradRun, type SendRunPhase } from "./components/ZebradRun";
import { SeedRevealCard } from "./components/SeedRevealCard";
import { VoteView } from "./components/VoteView";
import { BonsaiView } from "./components/BonsaiView";
import { RheaView } from "./components/RheaView";
import {
  Button,
  Callout,
  Card,
  CopyButton,
  EmptyState,
  Eyebrow,
  Hint,
  Icon,
  Input,
  ListRow,
  LogBlock,
  PageHeader,
  Pill,
  CyberpunkSyncPanel,
  Screen,
  SectionTitle,
  SegmentedControl,
  StatRow,
  Textarea
} from "./components/ui";
import {
  isScanInProgress,
  scanPercentDisplay,
  scanPercentLabel,
  scanRateLabel,
  shouldJumpToOwnBirthday
} from "./lib/scanFormat";
import { useUiStore } from "./store/uiStore";
import {
  classifyRecipientInput,
  formatCheckingZnsLabel,
  formatUnresolvedZnsLabel,
  formatValidAddressLabel,
  formatValidZnsLabel,
  isLikelyZnsName,
  isUnifiedZcashAddress,
  normalizeUnifiedAddress,
  resolveSendRecipient,
  type ZnsRegistration
} from "./lib/zns";
import { amountZecToZats, tryParsePaymentInput } from "./lib/zip321";
import zecMark from "./assets/zec.svg";
import { fiatForZec, formatFiat, useZecFiatPrice } from "./lib/zecPrice";
import { DEFAULT_RPC, isPublicLwdUrl } from "./lib/nodeConnect";
import { isFullPage, openWalletPage, viewFromUrl } from "./lib/walletPage";
import {
  DEFAULT_LOCAL_LWD_URL as DEFAULT_LWD_URL,
  MIXNET_LWD_GRPC_URL
} from "./lib/lwdMixnet";

function WelcomeView({
  onCreated,
  onRestored,
  initialMode = "restore"
}: {
  onCreated: () => void;
  onRestored: (address: string) => void;
  initialMode?: "restore" | "create";
}) {
  const [password, setPassword] = useState("");
  const [mnemonic, setMnemonic] = useState("");
  const [restoreBirthday, setRestoreBirthday] = useState("");
  const [mode, setMode] = useState<"restore" | "create">(initialMode);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [nodeConnected, setNodeConnected] = useState(false);
  /** After create: show backup + verify before entering the wallet. */
  const [pendingBackupMnemonic, setPendingBackupMnemonic] = useState<string | null>(null);

  useEffect(() => {
    setMode(initialMode);
  }, [initialMode]);

  const submit = async () => {
    if (!nodeConnected) {
      setError(
        "Connect a node first — Find node (local), or choose NozyWallet."
      );
      return;
    }
    setBusy(true);
    setError(null);
    try {
      if (mode === "create") {
        const created = await extensionApi.walletCreate(password);
        if (!created.mnemonic?.trim()) {
          throw new Error("Wallet created but recovery phrase was missing from the response.");
        }
        setPendingBackupMnemonic(created.mnemonic.trim());
        return;
      }
      let restoreOpts: { birthdayHeight: number } | undefined;
      const rb = restoreBirthday.trim().replace(/,/g, "");
      if (rb) {
        const n = Number(rb);
        if (!Number.isFinite(n) || n < 0 || !Number.isInteger(n)) {
          setError("Optional birthday must be a non-negative integer (block height).");
          setBusy(false);
          return;
        }
        restoreOpts = { birthdayHeight: n };
      }
      const restored = await extensionApi.walletRestore(mnemonic.trim(), password, restoreOpts);
      onRestored(restored.address);
    } catch (e) {
      setError((e as Error).message);
    } finally {
      setBusy(false);
    }
  };

  const canSubmit =
    nodeConnected && !busy && !!password && (mode !== "restore" || !!mnemonic.trim());

  if (pendingBackupMnemonic) {
    return (
      <Screen>
        <div className="pt-1 text-center">
          <img className="nw-hero-logo nw-hero-logo--welcome" src="./logo.jpg" alt="Nozy Wallet" />
          <h1 className="nw-title mt-3">Backup your wallet</h1>
          <Hint className="mt-1.5">
            Wallet created. Save the phrase, then confirm a few word numbers.
          </Hint>
        </div>
        <SeedBackupPanel
          mnemonic={pendingBackupMnemonic}
          onConfirmed={(answers) => {
            void extensionApi
              .walletConfirmSeedBackup(answers)
              .then(() => {
                setPendingBackupMnemonic(null);
                onCreated();
              })
              .catch((e: unknown) => {
                setError(e instanceof Error ? e.message : "Could not confirm the backup.");
              });
          }}
        />
        {error && <Callout tone="danger">{error}</Callout>}
      </Screen>
    );
  }

  return (
    <Screen>
      <div className="pt-1 text-center">
        <img className="nw-hero-logo nw-hero-logo--welcome" src="./logo.jpg" alt="Nozy Wallet" />
        <h1 className="nw-title mt-3">Privacy by default</h1>
        <Hint className="mt-1.5">
          Restore your recovery phrase, or create a new wallet.
        </Hint>
      </div>

      <NodeConnectCard
        variant="welcome"
        onStateChange={(s) => setNodeConnected(s.connected)}
      />

      <SegmentedControl
        value={mode}
        onChange={setMode}
        options={[
          { value: "restore", label: "Restore" },
          { value: "create", label: "Create" }
        ]}
      />

      {mode === "restore" && (
        <>
          <Textarea
            label="Recovery phrase"
            rows={3}
            placeholder="Enter your 24-word mnemonic"
            value={mnemonic}
            onChange={(e) => setMnemonic(e.target.value)}
            disabled={!nodeConnected}
          />
          <Input
            label="Birthday height (optional)"
            hint="Leave blank to scan from shielded history so existing funds are found. Enter a block height only if you know this wallet's birthday."
            mono
            placeholder="3050000"
            value={restoreBirthday}
            onChange={(e) => setRestoreBirthday(e.target.value)}
            disabled={!nodeConnected}
          />
        </>
      )}

      {mode === "create" && (
        <Callout>
          Create makes a new recovery phrase. You’ll reveal, copy, and verify it before continuing.
          Restore instead if you already have one.
        </Callout>
      )}

      <Input
        label="Password"
        type="password"
        placeholder="Encrypts this copy on Chrome"
        value={password}
        onChange={(e) => setPassword(e.target.value)}
        disabled={!nodeConnected}
      />

      {error && <Callout tone="danger">{error}</Callout>}

      <Button variant="primary" fullWidth onClick={submit} disabled={!canSubmit}>
        {busy
          ? "Working…"
          : !nodeConnected
            ? "Connect node to continue"
            : mode === "create"
              ? "Create wallet"
              : "Restore wallet"}
      </Button>

      <Hint className="text-center">
        Write the recovery phrase down offline. Nobody can recover it for you.
      </Hint>
    </Screen>
  );
}

function UnlockView({
  onUnlocked,
  onCreate,
  onRestore
}: {
  onUnlocked: () => void;
  onCreate: () => void | Promise<void>;
  onRestore: () => void | Promise<void>;
}) {
  const [password, setPassword] = useState("");
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const unlock = async () => {
    setBusy(true);
    setError(null);
    try {
      await extensionApi.walletUnlock(password);
      onUnlocked();
    } catch (e) {
      setError((e as Error).message);
    } finally {
      setBusy(false);
    }
  };

  const startFresh = async (kind: "create" | "restore") => {
    const ok = window.confirm(
      kind === "create"
        ? "Create a new wallet on this browser? This removes the current extension vault (Desktop wallet is unchanged). You will need the recovery phrase to get those funds back here."
        : "Restore a recovery phrase on this browser? This removes the current extension vault (Desktop wallet is unchanged)."
    );
    if (!ok) return;
    setBusy(true);
    setError(null);
    try {
      if (kind === "create") await onCreate();
      else await onRestore();
    } catch (e) {
      setError((e as Error).message);
    } finally {
      setBusy(false);
    }
  };

  return (
    <Screen className="pt-4">
      <div className="text-center">
        <img className="nw-hero-logo" src="./logo.jpg" alt="Nozy Wallet" />
        <h1 className="nw-title mt-3">Welcome back</h1>
        <Hint className="mt-1">Unlock NozyWallet to see your shielded balance.</Hint>
      </div>
      <Input
        label="Password"
        type="password"
        autoFocus
        placeholder="Wallet password"
        value={password}
        onChange={(e) => setPassword(e.target.value)}
        onKeyDown={(e) => {
          if (e.key === "Enter" && password && !busy) void unlock();
        }}
      />
      {error && <Callout tone="danger">{error}</Callout>}
      <Button variant="primary" fullWidth onClick={unlock} disabled={!password || busy}>
        {busy ? "Unlocking…" : "Unlock"}
      </Button>
      <div className="flex gap-2">
        <Button
          variant="secondary"
          fullWidth
          disabled={busy}
          onClick={() => void startFresh("create")}
        >
          Create
        </Button>
        <Button
          variant="secondary"
          fullWidth
          disabled={busy}
          onClick={() => void startFresh("restore")}
        >
          Restore
        </Button>
      </div>
      <Hint className="text-center">
        Create or Restore replaces this browser vault only — not your Desktop wallet.dat.
      </Hint>
    </Screen>
  );
}

function zatsToZec(zats: number): string {
  return (zats / 1e8).toFixed(8);
}

/** ZEC entry, up to 8 decimal places — same unit as the balance. */
function sanitizeZecAmountInput(raw: string): string {
  const cleaned = raw.replace(/-/g, "").replace(/[^0-9.]/g, "");
  const dotIndex = cleaned.indexOf(".");
  if (dotIndex === -1) return cleaned;
  const intPart = cleaned.slice(0, dotIndex);
  const fracPart = cleaned.slice(dotIndex + 1).replace(/\./g, "").slice(0, 8);
  return `${intPart}.${fracPart}`;
}

function shortAddress(addr: string): string {
  const a = addr.trim();
  if (!a) return "No address yet";
  if (a.length <= 20) return a;
  return `${a.slice(0, 8)}…${a.slice(-6)}`;
}

function DashboardView({
  status,
  txs,
  onRetry,
  onSpeedUp,
  scan,
  pageMode = false,
  onAccountsChanged
}: {
  status: WalletStatus | null;
  txs: TxStateEntry[];
  onRetry: (id: string) => Promise<void>;
  onSpeedUp: (id: string) => Promise<void>;
  scan: WalletScanProgressResult | null;
  pageMode?: boolean;
  onAccountsChanged?: () => void;
}) {
  const setView = useUiStore((s) => s.setView);
  const { currency: fiatCode, rate: zecFiat } = useZecFiatPrice();

  const syncPill = useMemo<{ label: string; tone: "neutral" | "accent" | "success" | "danger" } | null>(() => {
    const p = scan;
    if (p?.status === "stopped") return { label: `Paused ${scanPercentLabel(p)}%`, tone: "neutral" };
    if (p?.status === "scanning" && p.sessionWaitingSince)
      return { label: "Unlock to resume sync", tone: "neutral" };
    if (p?.status === "failed") return { label: "Sync failed", tone: "danger" };
    return null;
  }, [scan]);

  const scanDetail = useMemo(() => {
    const p = scan;
    if (p?.status === "scanning" && p.sessionWaitingSince)
      return "Sync is paused — unlock your wallet and it will resume automatically.";
    if (p?.status === "failed") return p.scanError || "Sync failed.";
    if (p?.status === "stopped") return "Sync stopped before reaching the chain tip. Resume from Settings.";
    if (!p || p.status === "idle") return "Run a sync from Settings to load your notes.";
    return "";
  }, [scan]);

  const poolBalances = useMemo(() => {
    const orchard = scan?.orchardBalanceZats ?? 0;
    const ironwood = scan?.ironwoodBalanceZats ?? 0;
    const sapling = scan?.saplingBalanceZats ?? 0;
    const total = scan?.totalBalanceZats ?? orchard + ironwood + sapling;
    return { total, orchard, ironwood, sapling };
  }, [scan]);

  const totalZec = scan ? poolBalances.total / 1e8 : null;
  const balanceFiat = totalZec != null ? fiatForZec(totalZec, zecFiat, fiatCode) : null;
  const unitPrice = zecFiat != null ? `1 ZEC ≈ ${formatFiat(zecFiat, fiatCode)}` : null;
  const incoming = txs.filter((t) => t.direction === "received").slice(0, 3);
  const outgoing = txs.filter((t) => t.direction !== "received").slice(-3).reverse();
  const recentTxs = [...outgoing, ...incoming].slice(0, 4);
  const address = status?.address || "";

  const assets = [
    {
      id: "orchard",
      label: "Orchard",
      hint: "Shielded · spendable",
      zats: poolBalances.orchard
    },
    {
      id: "ironwood",
      label: "Ironwood",
      hint: "Current send pool",
      zats: poolBalances.ironwood
    },
    {
      id: "sapling",
      label: "Sapling",
      hint: "Legacy · shield to spend",
      zats: poolBalances.sapling
    }
  ] as const;

  return (
    <Screen className={pageMode ? "max-w-5xl px-6 pt-5" : undefined}>
      {!pageMode && (
        <img
          className="nw-hero-logo nw-hero-logo--home"
          src="./logo.jpg"
          alt="Nozy Wallet"
        />
      )}
      <div className="flex items-center justify-between gap-2">
        <div className="flex min-w-0 items-center gap-2">
          <img className="nw-zec-ticker__icon" src={zecMark} alt="" />
          <div className="min-w-0">
            <Eyebrow>Available</Eyebrow>
            <div className="mt-1 flex flex-wrap items-center gap-1.5">
              <AccountSwitcher
                unlocked={Boolean(status?.unlocked)}
                onChanged={onAccountsChanged}
                onManage={() => setView("settings")}
              />
              <p className="nw-mono truncate text-[11px]" style={{ color: "var(--nw-muted)" }}>
                {shortAddress(address)}
              </p>
            </div>
          </div>
        </div>
        <div className="flex shrink-0 items-center gap-1.5">
          {syncPill && <Pill tone={syncPill.tone}>{syncPill.label}</Pill>}
          <CopyButton value={address} label="Copy" />
        </div>
      </div>

      <div>
        <div className="nw-dash-fiat">
          {balanceFiat ?? (totalZec != null ? `${zatsToZec(poolBalances.total)} ZEC` : "—")}
        </div>
        {balanceFiat && totalZec != null ? (
          <p className="mt-1 text-[15px] font-semibold tabular-nums" style={{ color: "var(--nw-platinum)" }}>
            {zatsToZec(poolBalances.total)}{" "}
            <span className="text-sm font-medium" style={{ color: "var(--nw-faint)" }}>
              ZEC
            </span>
          </p>
        ) : null}
        {unitPrice ? <Hint className="mt-1">{unitPrice}</Hint> : <Hint className="mt-1">Price unavailable</Hint>}
        {scanDetail ? <Hint className="mt-1">{scanDetail}</Hint> : null}
      </div>

      <div className="grid grid-cols-2 gap-2">
        <Button variant="secondary" icon="receive" onClick={() => setView("receive")}>
          Deposit
        </Button>
        <Button variant="primary" icon="send" onClick={() => setView("send")}>
          Send
        </Button>
      </div>

      <button
        type="button"
        onClick={() => setView("bonsai")}
        className="flex flex-col items-center gap-1 self-center rounded-2xl border border-white/10 bg-white/[0.03] px-5 py-2.5 transition hover:border-white/25 hover:bg-white/[0.06]"
        aria-label="Open Bonsai wallet"
      >
        <img src="./bonsai-desk.png" alt="" className="w-24 object-contain" />
        <span className="text-[12px] font-semibold tracking-wide">Bonsai</span>
      </button>

      <Card flush>
        <div className="px-3.5 py-2.5">
          <SectionTitle>Assets</SectionTitle>
        </div>
        {assets.map((asset, i) => {
          const zec = scan ? asset.zats / 1e8 : null;
          const fiat = zec != null ? fiatForZec(zec, zecFiat, fiatCode) : null;
          return (
            <div
              key={asset.id}
              className="nw-asset-row"
              style={i === 0 ? { borderTop: "1px solid var(--nw-border)" } : undefined}
            >
              <img className="nw-zec-ticker__icon" src={zecMark} alt="" />
              <div className="min-w-0 flex-1">
                <p className="text-[13px] font-semibold leading-tight">{asset.label}</p>
                <p className="nw-hint mt-0.5 truncate">{asset.hint}</p>
              </div>
              <div className="shrink-0 text-right">
                <p className="text-[13px] font-semibold tabular-nums">
                  {zec != null ? `${zatsToZec(asset.zats)} ZEC` : "—"}
                </p>
                {fiat ? (
                  <p className="nw-hint mt-0.5 tabular-nums">{fiat}</p>
                ) : null}
              </div>
            </div>
          );
        })}
      </Card>

      {pageMode ? (
        <NymVpnPromoCard
          onOpenBrowser={() => {
            setView("browser");
          }}
        />
      ) : null}

      <Card>
        <SectionTitle>Activity</SectionTitle>
        <div className="mt-2 space-y-2">
          {recentTxs.length === 0 && <EmptyState>No transactions yet.</EmptyState>}
          {recentTxs.map((tx) => (
            <div
              key={tx.id}
              className="rounded-xl p-2.5"
              style={{ background: "var(--nw-surface-alt)" }}
            >
              <div className="flex items-center justify-between gap-2">
                <span className="flex items-center gap-1.5">
                  <Pill
                    tone={
                      tx.state === "confirmed"
                        ? "success"
                        : tx.state === "failed" || tx.state === "expired"
                          ? "danger"
                          : "neutral"
                    }
                  >
                    {tx.direction === "received" ? "received" : tx.state}
                  </Pill>
                  {tx.inputMode && (
                    <Pill tone={tx.inputMode === "multi" ? "accent" : "success"}>
                      {tx.inputMode}
                      {typeof tx.inputsUsed === "number" ? ` ×${tx.inputsUsed}` : ""}
                    </Pill>
                  )}
                </span>
                <span className="text-[12px] font-semibold tabular-nums">
                  {(tx.amount / 1e8).toFixed(4)} ZEC
                </span>
              </div>
              <p
                className="nw-mono mt-1.5 truncate text-[10px]"
                style={{ color: "var(--nw-faint)" }}
              >
                {shortAddress(tx.recipientAddress || tx.txid || "n/a")}
                {typeof tx.fee === "number" ? ` · fee ${(tx.fee / 1e8).toFixed(8)} ZEC` : ""}
              </p>
              {tx.memo ? (
                <p className="mt-1 truncate text-[11px]" style={{ color: "var(--nw-text)" }}>
                  {tx.memo}
                </p>
              ) : null}
              {tx.state === "failed" && (
                <Button size="sm" className="mt-2" onClick={() => onRetry(tx.id)}>
                  Retry broadcast
                </Button>
              )}
              {tx.state === "expired" && (
                <Button size="sm" className="mt-2" onClick={() => onSpeedUp(tx.id)}>
                  Speed up
                </Button>
              )}
            </div>
          ))}
        </div>
        <Button className="mt-3" variant="secondary" fullWidth onClick={() => setView("activity")}>
          View full history
        </Button>
      </Card>
    </Screen>
  );
}

function CrosslinkComingSoon() {
  return (
    <Screen className="max-w-5xl px-6 pt-5">
      <PageHeader title="Crosslink" description="Staking" />
      <Card className="space-y-2">
        <SectionTitle>Coming soon on testnet</SectionTitle>
        <Hint>
          Crosslink staking is not in the extension yet. It will show up here when testnet staking
          is ready.
        </Hint>
      </Card>
    </Screen>
  );
}

type RecipientLookup =
  | { input: string; status: "resolving" }
  | { input: string; status: "resolved"; name: string; address: string }
  | { input: string; status: "unresolved"; name: string }
  | { input: string; status: "error"; message: string };

function SendView() {
  const { currency: fiatCode, rate: zecFiat } = useZecFiatPrice();
  const [status, setStatus] = useState<string>("");
  const [recipient, setRecipient] = useState("");
  const [resolvedName, setResolvedName] = useState<string | null>(null);
  const [recipientLookup, setRecipientLookup] = useState<RecipientLookup | null>(null);
  const [amount, setAmount] = useState("");
  const [memo, setMemo] = useState("");
  const [rawTxHex, setRawTxHex] = useState<string | null>(null);
  const [preflight, setPreflight] = useState<{
    txid: string;
    requestedAmount: number;
    fee: number;
    selectedNotesCount: number;
    selectedNotesTotalValue: number;
    selectedNotes: Array<{ value: number; cmx: string; block_height: number }>;
  } | null>(null);
  const [busy, setBusy] = useState(false);
  const [quotedFeeZats, setQuotedFeeZats] = useState<number | null>(null);
  const [feeQuoteReady, setFeeQuoteReady] = useState(false);
  const [runPhase, setRunPhase] = useState<SendRunPhase | null>(null);
  const [runError, setRunError] = useState<string | null>(null);
  const [pendingTxid, setPendingTxid] = useState<string | null>(null);
  const [pendingWhy, setPendingWhy] = useState<string | null>(null);
  const [minedHeight, setMinedHeight] = useState<number | null>(null);

  const recipientClass = classifyRecipientInput(recipient, "mainnet");
  const liveLookup =
    recipientLookup && recipientLookup.input === recipient.trim() ? recipientLookup : null;

  useEffect(() => {
    const chromeStorage = (globalThis as { chrome?: { storage?: { session?: {
      get: (key: string) => Promise<Record<string, { uri?: string } | undefined>>;
      remove: (key: string) => Promise<void>;
    } } } }).chrome?.storage?.session;
    if (!chromeStorage) return;
    let cancelled = false;
    chromeStorage.get("nozyPendingPayment").then((raw) => {
      const uri = raw?.nozyPendingPayment?.uri;
      if (cancelled || typeof uri !== "string" || !/^zcash:/i.test(uri)) return;
      void chromeStorage.remove("nozyPendingPayment");
      try {
        const parsed = tryParsePaymentInput(uri);
        if (!parsed) return;
        setRecipient(parsed.address);
        if (parsed.amountZec) setAmount(sanitizeZecAmountInput(parsed.amountZec));
        if (parsed.memo) setMemo(parsed.memo);
        setResolvedName(parsed.label || parsed.message || null);
        setStatus("Loaded shielded payment request (ZIP-321)");
      } catch (err) {
        setStatus((err as Error).message);
      }
    }).catch(() => undefined);
    return () => {
      cancelled = true;
    };
  }, []);

  /** Live Valid / Invalid under the recipient field (UA shape + ZNS lookup). */
  useEffect(() => {
    const trimmed = recipient.trim();
    const classified = classifyRecipientInput(trimmed, "mainnet");
    if (classified.kind !== "likely_name") {
      setRecipientLookup(null);
      return;
    }
    let cancelled = false;
    const timer = window.setTimeout(() => {
      void (async () => {
        setRecipientLookup((prev) =>
          prev?.input === trimmed && prev.status === "resolved"
            ? prev
            : { input: trimmed, status: "resolving" }
        );
        try {
          const prefs = await getCompanionPrefs();
          const result = await resolveSendRecipient(
            trimmed,
            async (name, network) => {
              const res = await extensionApi.companionZnsResolve({
                name,
                network,
                baseUrl: prefs.baseUrl
              });
              if (!res.found || !res.registration?.address) return null;
              return res.registration as ZnsRegistration;
            },
            "mainnet"
          );
          if (cancelled) return;
          if (result.kind === "name") {
            setResolvedName(result.name);
            setRecipientLookup({
              input: trimmed,
              status: "resolved",
              name: result.name,
              address: result.registration.address
            });
            return;
          }
          if (result.kind === "unresolved") {
            setResolvedName(null);
            setRecipientLookup({
              input: trimmed,
              status: "unresolved",
              name: result.name
            });
            return;
          }
          if (result.kind === "address") {
            setResolvedName(null);
            setRecipientLookup({
              input: trimmed,
              status: "resolved",
              name: classified.name,
              address: result.address
            });
            return;
          }
          setResolvedName(null);
          setRecipientLookup({
            input: trimmed,
            status: "error",
            message: result.message
          });
        } catch (e) {
          if (cancelled) return;
          setResolvedName(null);
          const raw = (e as Error).message || "Could not check Zcash name.";
          const message =
            raw === "Failed to fetch" || /NetworkError|network failed|Load failed/i.test(raw)
              ? "Could not check Zcash name (network). Reload the extension and try again."
              : raw;
          setRecipientLookup({
            input: trimmed,
            status: "error",
            message
          });
        }
      })();
    }, 450);
    return () => {
      cancelled = true;
      window.clearTimeout(timer);
    };
  }, [recipient]);

  useEffect(() => {
    let cancelled = false;
    setFeeQuoteReady(false);
    const timer = window.setTimeout(() => {
      void extensionApi
        .walletEstimateSendFee({ memo, priority: false })
        .then((quote) => {
          if (cancelled) return;
          const fee = Number(quote.fee);
          setQuotedFeeZats(Number.isFinite(fee) && fee > 0 ? Math.floor(fee) : null);
          setFeeQuoteReady(true);
        })
        .catch(() => {
          if (!cancelled) {
            setQuotedFeeZats(null);
            setFeeQuoteReady(true);
          }
        });
    }, 200);
    return () => {
      cancelled = true;
      window.clearTimeout(timer);
    };
  }, [memo]);

  async function resolveRecipientToAddress(): Promise<string | undefined> {
    const trimmed = recipient.trim();
    if (!trimmed) return undefined;
    if (isUnifiedZcashAddress(trimmed)) {
      setResolvedName(null);
      return normalizeUnifiedAddress(trimmed);
    }
    if (!isLikelyZnsName(trimmed)) {
      throw new Error("Enter a unified address (u1…) or a Zcash name (e.g. zoie).");
    }
    const prefs = await getCompanionPrefs();
    const result = await resolveSendRecipient(
      trimmed,
      async (name, network) => {
        const res = await extensionApi.companionZnsResolve({
          name,
          network,
          baseUrl: prefs.baseUrl
        });
        if (!res.found || !res.registration?.address) return null;
        return res.registration as ZnsRegistration;
      },
      "mainnet"
    );
    if (result.kind === "address") {
      setResolvedName(null);
      return result.address;
    }
    if (result.kind === "name") {
      setResolvedName(result.name);
      return result.registration.address;
    }
    if (result.kind === "unresolved") {
      throw new Error(`No Zcash name registered for “${result.name}”.`);
    }
    throw new Error(result.message);
  }

  useEffect(() => {
    if (runPhase !== "pending" || !pendingTxid) return;
    let stop = false;
    const look = async () => {
      try {
        const snap = await extensionApi.rpcTxStatus(pendingTxid);
        if (stop) return;
        if (snap.confirmed) {
          setMinedHeight(snap.blockHeight);
          setPendingWhy(null);
          setRunPhase("confirmed");
          setStatus(
            snap.blockHeight
              ? `Mined in block ${snap.blockHeight.toLocaleString()}.`
              : "Mined."
          );
          return;
        }
        if (snap.pendingReason) setPendingWhy(snap.pendingReason);
      } catch (e) {
        if (!stop) setPendingWhy((e as Error).message);
      }
    };
    void look();
    const timer = window.setInterval(() => void look(), 4000);
    return () => {
      stop = true;
      window.clearInterval(timer);
    };
  }, [runPhase, pendingTxid]);

  async function runPreflight() {
    setBusy(true);
    setPreflight(null);
    setRawTxHex(null);
    setPendingTxid(null);
    setMinedHeight(null);
    setPendingWhy(null);
    setRunError(null);
    let building = false;
    try {
      const zats = amountZecToZats(amount.trim());
      const requestedAmount = zats ? Number(zats) : 0;
      if (requestedAmount <= 0) throw new Error("Enter an amount in ZEC");
      building = true;
      setRunPhase("building");
      const to = await resolveRecipientToAddress();
      // Standard fee only until NU7 priority / faster-inclusion ships in the store build.
      let result: Awaited<ReturnType<typeof extensionApi.walletProveTransaction>> | undefined;
      let lastRebuildHeight = -1;
      let stuckRebuilds = 0;
      for (let attempt = 0; attempt < 800; attempt += 1) {
        try {
          result = await extensionApi.walletProveTransaction({
            to,
            amount: requestedAmount,
            memo: memo || undefined,
            priority: false
          });
        } catch (err) {
          const msg = String((err as Error)?.message || err);
          const dropped = /message channel closed/i.test(msg);
          if (!dropped || attempt >= 799) throw err;
          continue;
        }
        if (!result?.rebuilding) break;
        const nextHeight = Number(result.nextHeight ?? -1);
        if (nextHeight <= lastRebuildHeight) stuckRebuilds += 1;
        else {
          stuckRebuilds = 0;
          lastRebuildHeight = nextHeight;
        }
        if (stuckRebuilds >= 2) {
          throw new Error("Witness rebuild stalled before it reached the chain tip.");
        }
        result = undefined;
      }
      if (!result || result.rebuilding) throw new Error("Send was interrupted before the proof finished.");
      setRawTxHex(result.rawTxHex || null);
      setPreflight({
        txid: result.txid,
        requestedAmount,
        fee: Number(result.fee ?? 0),
        selectedNotesCount: Number(result.selected_notes_count ?? 0),
        selectedNotesTotalValue: Number(result.selected_notes_total_value ?? 0),
        selectedNotes: result.selected_notes ?? []
      });
      setRunPhase(null);
      setStatus("Transaction built — review the fee, then confirm.");
    } catch (e) {
      if (!building) setRunPhase(null);
      else setRunError((e as Error).message);
      setStatus((e as Error).message);
    } finally {
      setBusy(false);
    }
  }

  async function broadcast() {
    if (!rawTxHex || !preflight) return;
    setBusy(true);
    setRunError(null);
    setRunPhase("broadcasting");
    setPendingWhy(null);
    try {
      const txid = await extensionApi.rpcSendRawTx(rawTxHex, {
        recipientAddress: recipient.trim(),
        amount: preflight.requestedAmount,
        fee: preflight.fee,
        memo
      });
      setPendingTxid(txid);
      setRunPhase("pending");
      setStatus("Pending — Zebrad has the transaction and is waiting for the next block.");
      setPreflight(null);
      setRawTxHex(null);
    } catch (e) {
      setRunError(`Broadcast failed: ${(e as Error).message}`);
      setStatus(`Broadcast failed: ${(e as Error).message}`);
    } finally {
      setBusy(false);
    }
  }

  const amountZec = (() => {
    const n = Number(amount);
    return Number.isFinite(n) && n > 0 ? n : null;
  })();
  const amountFiat = amountZec != null ? fiatForZec(amountZec, zecFiat, fiatCode) : null;

  const statusTone: "success" | "accent" | "danger" =
    status.startsWith("Mined") || status.startsWith("Broadcast OK")
      ? "success"
      : status.startsWith("Pending") || status.startsWith("Transaction built")
        ? "accent"
        : "danger";

  if (runPhase) {
    return (
      <Screen>
        <PageHeader
          title="Send"
          description="Shielded payment status."
          trailing={<Pill tone="neutral">v{chrome.runtime.getManifest().version}</Pill>}
        />
        <ZebradRun
          phase={runPhase}
          detail={
            runError
              ? runError
              : runPhase === "confirmed" && minedHeight
                ? `Mined in block ${minedHeight.toLocaleString()}. The payment is on chain.`
                : pendingWhy
          }
          txid={pendingTxid}
        />
        {runError && <Callout tone="danger">{runError}</Callout>}
        {(runError || runPhase === "pending" || runPhase === "confirmed") && (
          <Button
            variant={runPhase === "confirmed" ? "primary" : "secondary"}
            fullWidth
            onClick={() => {
              setRunPhase(null);
              setRunError(null);
              setPendingTxid(null);
              setPendingWhy(null);
              setMinedHeight(null);
              if (runPhase === "confirmed") setStatus("");
            }}
          >
            {runPhase === "confirmed"
              ? "Send another"
              : runError
                ? "Back to send"
                : "Hide this. Activity keeps the pending send."}
          </Button>
        )}
        {status && !runError && <Callout tone={statusTone}>{status}</Callout>}
      </Screen>
    );
  }

  return (
    <Screen>
      <img
        className="nw-hero-logo nw-hero-logo--send"
        src="./logo.jpg"
        alt="Nozy Wallet"
      />
      <PageHeader
        title="Send"
        description="Shielded Orchard/Ironwood transfer from your synced notes."
        trailing={<Pill tone="neutral">v{chrome.runtime.getManifest().version}</Pill>}
      />
      <SendEgressBadge compact />

      <Input
        label="Recipient"
        placeholder="u1…, nozywallet.zec, or zcash:… URI"
        value={recipient}
        error={
          recipientClass.kind === "invalid"
            ? recipientClass.message
            : liveLookup?.status === "unresolved"
              ? formatUnresolvedZnsLabel(liveLookup.name)
              : liveLookup?.status === "error"
                ? liveLookup.message
                : null
        }
        onChange={(e) => {
          const raw = e.target.value;
          try {
            const parsed = tryParsePaymentInput(raw);
            if (parsed) {
              setRecipient(parsed.address);
              if (parsed.amountZec) setAmount(sanitizeZecAmountInput(parsed.amountZec));
              if (parsed.memo) setMemo(parsed.memo);
              setResolvedName(parsed.label || parsed.message || null);
              setRecipientLookup(null);
              setStatus("Loaded shielded payment request (ZIP-321)");
              return;
            }
          } catch (err) {
            setStatus((err as Error).message);
            return;
          }
          setRecipient(raw);
          setResolvedName(null);
          setRecipientLookup(null);
        }}
      />
      {recipientClass.kind === "empty" && (
        <Hint>Leave blank to send to your own address. Names may use .zec / .zcash.</Hint>
      )}
      {recipientClass.kind === "valid_address" && (
        <Hint style={{ color: "var(--nw-success)" }}>
          {formatValidAddressLabel()}
          {resolvedName ? ` · ${resolvedName}` : ""}
        </Hint>
      )}
      {recipientClass.kind === "likely_name" && liveLookup?.status === "resolving" && (
        <Hint>{formatCheckingZnsLabel()}</Hint>
      )}
      {recipientClass.kind === "likely_name" && liveLookup?.status === "resolved" && (
        <Hint style={{ color: "var(--nw-success)" }}>
          {formatValidZnsLabel(liveLookup.name, liveLookup.address)}
        </Hint>
      )}

      <Input
        label="Amount (ZEC)"
        placeholder="0.00"
        inputMode="decimal"
        mono
        value={amount}
        onChange={(e) => setAmount(sanitizeZecAmountInput(e.target.value))}
      />
      {amountFiat && <Hint>≈ {amountFiat}</Hint>}

      <Textarea
        label="Memo (optional, max 512 bytes)"
        rows={2}
        placeholder="Private message attached to the transaction"
        value={memo}
        onChange={(e) => setMemo(e.target.value)}
      />

      <Card className="space-y-1.5">
        <StatRow
          label="Network fee"
          tone="accent"
          value={
            !feeQuoteReady
              ? "Calculating…"
              : quotedFeeZats != null
                ? `${(quotedFeeZats / 1e8).toFixed(8)} ZEC`
                : "Unavailable until the node answers"
          }
        />
        {quotedFeeZats != null && (
          <Hint>{quotedFeeZats.toLocaleString()} zats. This is included before you confirm.</Hint>
        )}
        {amountZec != null && quotedFeeZats != null && (
          <StatRow
            label="Total"
            value={`${((Math.round(amountZec * 1e8) + quotedFeeZats) / 1e8).toFixed(8)} ZEC`}
          />
        )}
      </Card>

      {!preflight ? (
        <Button
          variant="primary"
          fullWidth
          disabled={busy || !amount}
          onClick={runPreflight}
        >
          {busy ? "Building transaction…" : "Review transaction"}
        </Button>
      ) : (
        <div className="space-y-2">
          <Card tone="accent" className="space-y-1.5">
            <Eyebrow>Confirm details</Eyebrow>
            <StatRow
              label="Amount"
              value={`${zatsToZec(preflight.requestedAmount)} ZEC`}
            />
            <StatRow
              label="Network fee"
              tone="accent"
              value={`${(preflight.fee / 1e8).toFixed(8)} ZEC · ${preflight.fee.toLocaleString()} zats`}
            />
            <StatRow
              label="Total"
              value={`${((preflight.requestedAmount + preflight.fee) / 1e8).toFixed(8)} ZEC`}
            />
            <StatRow
              label="Input notes"
              value={`${preflight.selectedNotesCount} · ${preflight.selectedNotesTotalValue} zats`}
            />
            {memo && <StatRow label="Memo" value={memo} />}
          </Card>
          <div className="flex gap-2">
            <Button
              variant="success"
              className="flex-1"
              disabled={busy}
              onClick={broadcast}
            >
              {busy ? "Broadcasting…" : "Confirm & send"}
            </Button>
            <Button
              variant="secondary"
              onClick={() => {
                setPreflight(null);
                setRawTxHex(null);
                setStatus("");
              }}
            >
              Cancel
            </Button>
          </div>
        </div>
      )}

      {status && <Callout tone={statusTone}>{status}</Callout>}
    </Screen>
  );
}

function WalletSyncPanel({
  status,
  scan,
  onScanProgress,
  beforeSync
}: {
  status: WalletStatus | null;
  scan: WalletScanProgressResult | null;
  onScanProgress?: (p: WalletScanProgressResult) => void;
  beforeSync?: () => Promise<void>;
}) {
  const [actionMsg, setActionMsg] = useState("");
  const [infoMsg, setInfoMsg] = useState("");
  const [busy, setBusy] = useState(false);
  const busyScanning = busy || scan?.status === "scanning";
  const percent = scanPercentDisplay(scan);

  const statusLine = useMemo(() => {
    if (!scan || scan.status === "idle") return null;
    if (scan.status === "scanning") {
      const done = scan.scannedBlocks ?? 0;
      const total = scan.totalBlocks ?? 0;
      const pct = scanPercentLabel(scan);
      const rate = scanRateLabel(scan);
      const range =
        typeof scan.startHeight === "number" && typeof scan.endHeight === "number"
          ? ` · blocks ${scan.startHeight.toLocaleString()}–${scan.endHeight.toLocaleString()}`
          : "";
      return `${done.toLocaleString()} / ${total.toLocaleString()} blocks · ${pct}% · ${scan.discoveredNotes ?? 0} notes${rate ? ` · ${rate}` : ""}${range}`;
    }
    if (scan.status === "done" || scan.status === "watching") {
      const zec = ((scan.totalBalanceZats ?? 0) / 1e8).toFixed(8);
      if (scan.status === "watching") {
        return `Up to date — ${zec} ZEC · watching for new payments`;
      }
      return `Done — ${zec} ZEC · ${scan.discoveredNotes ?? 0} notes`;
    }
    if (scan.status === "failed" && scan.scanError) return scan.scanError;
    if (scan.status === "stopped") return `Stopped at ${scan.percent ?? 0}%`;
    return null;
  }, [scan]);

  const refreshScanProgress = async () => {
    try {
      const p = await extensionApi.walletScanProgress();
      onScanProgress?.(p);
      return p;
    } catch {
      return null;
    }
  };

  const runSync = async (start: () => Promise<{ startHeight: number; endHeight: number }>) => {
    setActionMsg("");
    setInfoMsg("");
    setBusy(true);
    try {
      if (beforeSync) await beforeSync();
      const result = await start();
      const blockCount = Math.max(1, result.endHeight - result.startHeight + 1);
      const rpcNote =
        "rpcEndpoint" in result && typeof result.rpcEndpoint === "string"
          ? ` RPC: ${result.rpcEndpoint}.`
          : "";
      setInfoMsg(
        `Scan started: ${result.startHeight.toLocaleString()} → ${result.endHeight.toLocaleString()} (${blockCount.toLocaleString()} blocks).${rpcNote} Large scans stay at 0% for a while — watch block counts below.`
      );
      await refreshScanProgress();
      // Poll a few times quickly so the UI updates before the 2s app interval.
      for (let i = 0; i < 5; i += 1) {
        await new Promise((r) => setTimeout(r, 400));
        const p = await refreshScanProgress();
        if (p?.status === "scanning" && (p.scannedBlocks ?? 0) > 0) break;
        if (p?.status === "done" || p?.status === "failed" || p?.status === "watching") break;
      }
    } catch (e) {
      setActionMsg((e as Error).message);
    } finally {
      setBusy(false);
    }
  };

  if (!status?.unlocked) return null;

  return (
    <Card className="space-y-2.5">
      <SectionTitle>Sync wallet</SectionTitle>
      <Hint>
        Scans Orchard + Ironwood via your RPC node. Sapling legacy notes sync in the
        background when nozywallet-api is running (Settings → Local API). Each wallet
        scans from its own birthday. 3,050,000 is only for the original wallet created at
        that height — not every restored phrase.
      </Hint>
      {shouldJumpToOwnBirthday(scan, status.orchardBirthdayHeight) && (
        <Callout tone="warn">
          This wallet&apos;s birthday is {status.orchardBirthdayHeight?.toLocaleString()}. The
          current scan started earlier than that. It will jump to this wallet&apos;s birthday.
        </Callout>
      )}
      {isScanInProgress(scan) && (
        <div className="space-y-2">
          <CyberpunkSyncPanel
            headline={
              statusLine ??
              `Syncing ${scanPercentLabel(scan)}% · ${(scan?.scannedBlocks ?? 0).toLocaleString()} blocks`
            }
            detail={
              typeof scan?.startHeight === "number" && typeof scan?.endHeight === "number"
                ? `Range ${scan.startHeight.toLocaleString()} → ${scan.endHeight.toLocaleString()}`
                : undefined
            }
            percent={Math.max(busyScanning && percent === 0 ? 0.8 : 0, percent)}
          />
        </div>
      )}
      <div className="flex flex-wrap gap-2">
        {!isScanInProgress(scan) && !busy ? (
          <>
            <Button
              variant="primary"
              size="sm"
              icon="refresh"
              disabled={busy}
              onClick={() =>
                void runSync(() => extensionApi.walletStartScan({ useBirthdayRange: true }))
              }
            >
              Sync to tip
            </Button>
            <Button
              size="sm"
              disabled={busy}
              onClick={() => void runSync(() => extensionApi.walletStartScan(20_000))}
            >
              Last 20k blocks
            </Button>
          </>
        ) : (
          <Button
            variant="danger"
            size="sm"
            onClick={async () => {
              setActionMsg("");
              setInfoMsg("");
              try {
                await extensionApi.walletStopScan();
                await refreshScanProgress();
              } catch (_) {
                /* ignore */
              }
            }}
          >
            Stop sync
          </Button>
        )}
      </div>
      {typeof status.orchardBirthdayHeight === "number" && (
        <StatRow
          label="Birthday height"
          value={status.orchardBirthdayHeight.toLocaleString()}
          tone="muted"
        />
      )}
      {infoMsg && <Callout tone="success">{infoMsg}</Callout>}
      {statusLine && scan?.status !== "done" && <Hint>{statusLine}</Hint>}
      {scan?.lastRpcError && scan.status === "scanning" && (
        <Hint style={{ color: "var(--nw-warn)" }}>RPC: {scan.lastRpcError}</Hint>
      )}
      {actionMsg && <Callout tone="danger">{actionMsg}</Callout>}
    </Card>
  );
}

function ReceiveView({ status }: { status: WalletStatus | null }) {
  const setView = useUiStore((s) => s.setView);
  const [kind, setKind] = useState<"shielded" | "bonsai">("shielded");
  const [bonsaiAddress, setBonsaiAddress] = useState("");
  const [hasBonsai, setHasBonsai] = useState<boolean | null>(null);
  const [bonsaiLoading, setBonsaiLoading] = useState(false);
  const [bonsaiError, setBonsaiError] = useState("");
  const address = status?.address || "";

  const loadBonsai = useCallback(async () => {
    setBonsaiLoading(true);
    setBonsaiError("");
    try {
      const res = await extensionApi.bonsaiDeskStatus();
      setHasBonsai(res.hasWallet);
      setBonsaiAddress(res.address || "");
    } catch (err) {
      setBonsaiError(err instanceof Error ? err.message : "Could not load Bonsai address.");
    } finally {
      setBonsaiLoading(false);
    }
  }, []);

  const selectKind = (next: "shielded" | "bonsai") => {
    setKind(next);
    if (next === "bonsai" && hasBonsai === null && !bonsaiLoading) {
      void loadBonsai();
    }
  };

  return (
    <Screen>
      <SegmentedControl
        value={kind}
        onChange={selectKind}
        options={[
          { value: "shielded", label: "Shielded (u1)" },
          { value: "bonsai", label: "Bonsai (tu1)" }
        ]}
      />

      {kind === "shielded" ? (
        <>
          <img
            className="nw-hero-logo nw-hero-logo--receive"
            src="./logo.jpg"
            alt="Nozy Wallet"
          />

          <Card className="nw-receive flex flex-col items-center gap-3.5">
            {address ? (
              <div className="nw-receive__qr">
                <QRCode value={address} size={200} bgColor="#ffffff" fgColor="#0b0b0e" />
              </div>
            ) : (
              <EmptyState>No address yet — unlock and sync your wallet.</EmptyState>
            )}

            <div className="nw-receive__address nw-mono">{address || "—"}</div>

            <CopyButton value={address} label="Copy address" fullWidth variant="primary" />
          </Card>

          <Callout>
            New payments show up in your balance automatically while this wallet is unlocked.
            {status?.activeAccount?.name
              ? ` This address is ${status.activeAccount.name} (account ${status.activeAccount.index}).`
              : " This address is account 0."}{" "}
            Account 0 matches Nozy Desktop Wallet 1 when you use the same recovery phrase.
          </Callout>
        </>
      ) : hasBonsai === false ? (
        <Card className="flex flex-col items-center gap-3 py-5 text-center">
          <img src="./bonsai-desk.png" alt="Bonsai wallet" className="w-20 object-contain" />
          <Hint>
            Create or restore your separate Bonsai wallet first to reveal its mainnet tu1 address.
          </Hint>
          <Button variant="primary" fullWidth onClick={() => setView("bonsai")}>
            Set up Bonsai wallet
          </Button>
        </Card>
      ) : (
        <>
          <Card className="nw-receive flex flex-col items-center gap-3.5">
            <Pill tone="accent">Mainnet Bonsai · starts with tu1</Pill>
            {bonsaiAddress ? (
              <div className="nw-receive__qr">
                <QRCode value={bonsaiAddress} size={200} bgColor="#ffffff" fgColor="#0b0b0e" />
              </div>
            ) : (
              <EmptyState>
                {bonsaiLoading ? "Loading Bonsai address…" : "Could not load Bonsai address."}
              </EmptyState>
            )}

            <div className="nw-receive__address nw-mono">{bonsaiAddress || "—"}</div>

            <CopyButton value={bonsaiAddress} label="Copy address" fullWidth variant="primary" />
          </Card>

          {bonsaiError ? <Callout tone="danger">{bonsaiError}</Callout> : null}
          <Callout>
            Send from an NU8 / Bonsai-capable wallet. This belongs to your separate Bonsai wallet,
            not your main u1 shielded wallet. Amounts are public.
          </Callout>
        </>
      )}
    </Screen>
  );
}

/** Advanced scan controls (birthday, custom heights) — tucked under Settings → Advanced. */
function ScanView({
  status,
  scan,
  onWalletMetaChanged
}: {
  status: WalletStatus | null;
  scan: WalletScanProgressResult | null;
  onWalletMetaChanged?: () => void;
}) {
  const [actionMsg, setActionMsg] = useState<string>("");
  const [chainTip, setChainTip] = useState<number | null>(null);
  const [scanStartStr, setScanStartStr] = useState("");
  const [scanEndStr, setScanEndStr] = useState("");
  const [birthdayEditStr, setBirthdayEditStr] = useState("");

  const scanning = scan?.status === "scanning";
  const percent = scanPercentDisplay(scan);
  const NU5_ORCHARD_START_MAINNET = 1_687_104;
  const NU5_ORCHARD_START_TESTNET = 1_842_420;

  const scanInfo = useMemo(() => {
    if (!scan) return "";
    const range =
      typeof scan.startHeight === "number" && typeof scan.endHeight === "number"
        ? ` (${scan.startHeight.toLocaleString()}–${scan.endHeight.toLocaleString()})`
        : "";
    if (isScanInProgress(scan)) {
      const elapsed = ((scan.elapsed ?? 0) / 1000).toFixed(0);
      const warn =
        typeof scan.lastRpcError === "string" && scan.lastRpcError.trim()
          ? ` — RPC: ${scan.lastRpcError.slice(0, 120)}${scan.lastRpcError.length > 120 ? "…" : ""}`
          : "";
      return `Scanning… ${scanPercentLabel(scan)}% (${scan.scannedBlocks ?? 0}/${scan.totalBlocks ?? 0} blocks, ${scan.discoveredNotes ?? 0} notes, ${elapsed}s)${range}${warn}`;
    }
    if (scan.status === "done") {
      const elapsed = ((scan.elapsed ?? 0) / 1000).toFixed(1);
      const zec = ((scan.totalBalanceZats ?? 0) / 1e8).toFixed(8);
      return `Done in ${elapsed}s — ${scan.scannedBlocks ?? 0} blocks, ${scan.discoveredNotes ?? 0} notes, balance: ${zec} ZEC${range}`;
    }
    if (scan.status === "stopped") {
      return `Scan stopped at ${scanPercentLabel(scan)}% (${scan.scannedBlocks ?? 0}/${scan.totalBlocks ?? 0} blocks)${range}`;
    }
    if (scan.status === "failed") {
      return scan.scanError ? `Scan failed: ${scan.scanError}` : "Scan failed.";
    }
    return "";
  }, [scan]);

  useEffect(() => {
    if (typeof status?.orchardBirthdayHeight === "number" && Number.isFinite(status.orchardBirthdayHeight)) {
      setBirthdayEditStr(String(status.orchardBirthdayHeight));
    } else {
      setBirthdayEditStr("");
    }
  }, [status?.orchardBirthdayHeight]);

  useEffect(() => {
    if (!status?.unlocked) {
      setChainTip(null);
      return;
    }
    let cancelled = false;
    extensionApi
      .rpcGetBlockCount()
      .then((n) => {
        if (cancelled || typeof n !== "number" || !Number.isFinite(n)) return;
        setChainTip(n);
        setScanEndStr(String(n));
        const b = status.orchardBirthdayHeight;
        if (typeof b === "number" && Number.isFinite(b)) {
          setScanStartStr(String(Math.min(b, n)));
        } else {
          setScanStartStr(String(Math.max(0, n - 20_000)));
        }
      })
      .catch(() => undefined);
    return () => {
      cancelled = true;
    };
  }, [status?.unlocked, status?.orchardBirthdayHeight]);

  const refreshChainTip = async () => {
    setActionMsg("");
    try {
      const n = await extensionApi.rpcGetBlockCount();
      if (typeof n !== "number" || !Number.isFinite(n)) throw new Error("Invalid chain tip from RPC");
      setChainTip(n);
      setScanEndStr(String(n));
    } catch (e) {
      setActionMsg((e as Error).message);
    }
  };

  const parseHeight = (s: string, label: string): number => {
    const t = s.trim().replace(/,/g, "");
    const n = Number(t);
    if (!Number.isFinite(n) || n < 0 || !Number.isInteger(n)) {
      throw new Error(`${label} must be a non-negative integer`);
    }
    return n;
  };

  const formatScanStartedMsg = (
    startHeight: number,
    endHeight: number,
    label: string
  ): string => {
    const n = Math.max(1, endHeight - startHeight + 1);
    return `${label}: heights ${startHeight.toLocaleString()}–${endHeight.toLocaleString()} (${n.toLocaleString()} blocks). Only this inclusive range is scanned.`;
  };

  const startScanWindow = async (windowBlocks: number) => {
    setActionMsg("");
    try {
      const r = await extensionApi.walletStartScan(windowBlocks);
      setActionMsg(
        formatScanStartedMsg(r.startHeight, r.endHeight, `Last ${windowBlocks.toLocaleString()}`)
      );
    } catch (e) {
      setActionMsg((e as Error).message);
    }
  };

  const startScanRange = async (startHeight: number, endHeight: number) => {
    setActionMsg("");
    try {
      const r = await extensionApi.walletStartScan({ startHeight, endHeight });
      setActionMsg(formatScanStartedMsg(r.startHeight, r.endHeight, "Preset range"));
    } catch (e) {
      setActionMsg((e as Error).message);
    }
  };

  const startScanBirthdayToTip = async () => {
    setActionMsg("");
    try {
      const r = await extensionApi.walletStartScan({ useBirthdayRange: true });
      setActionMsg(
        formatScanStartedMsg(r.startHeight, r.endHeight, "Birthday → tip") +
          " (start from saved creation/birthday height, not from a window preset)."
      );
    } catch (e) {
      setActionMsg((e as Error).message);
    }
  };

  const startScanCustomFields = async () => {
    setActionMsg("");
    try {
      let endH: number;
      if (scanEndStr.trim() === "") {
        if (chainTip === null) {
          throw new Error('Set end height or tap "Refresh tip" first.');
        }
        endH = chainTip;
      } else {
        endH = parseHeight(scanEndStr, "End height");
      }
      const startH = parseHeight(scanStartStr, "Start height");
      const r = await extensionApi.walletStartScan({ startHeight: startH, endHeight: endH });
      setActionMsg(formatScanStartedMsg(r.startHeight, r.endHeight, "Custom range"));
    } catch (e) {
      setActionMsg((e as Error).message);
    }
  };

  return (
    <div className="space-y-2.5">
      <SectionTitle>Custom scan</SectionTitle>

      {isScanInProgress(scan) && (
        <CyberpunkSyncPanel
          headline={`${scanPercentLabel(scan)}% · custom scan`}
          detail={
            typeof scan?.scannedBlocks === "number" && typeof scan?.totalBlocks === "number"
              ? `${scan.scannedBlocks.toLocaleString()} / ${scan.totalBlocks.toLocaleString()} blocks`
              : undefined
          }
          percent={percent}
        />
      )}

      <Hint>
        For recovery or older funds: set a birthday height or pick a block range. Normal use is{" "}
        <strong>Sync to tip</strong> above.
      </Hint>

      <div
        className="space-y-2 rounded-xl p-2.5"
        style={{ background: "var(--nw-surface-alt)", border: "1px solid var(--nw-border)" }}
      >
        <div className="flex items-center justify-between gap-2">
          <StatRow
            label="Chain tip"
            value={chainTip !== null ? chainTip.toLocaleString() : "—"}
          />
          <Button size="sm" icon="refresh" onClick={() => refreshChainTip()}>
            Refresh
          </Button>
        </div>
        <div className="grid grid-cols-2 gap-2">
          <Input
            label="Start height"
            mono
            value={scanStartStr}
            onChange={(e) => setScanStartStr(e.target.value)}
            inputMode="numeric"
            disabled={scanning}
          />
          <Input
            label="End height"
            mono
            value={scanEndStr}
            onChange={(e) => setScanEndStr(e.target.value)}
            inputMode="numeric"
            disabled={scanning}
          />
        </div>
        <div className="nw-divider" />
        <StatRow
          label="Saved Orchard birthday"
          value={
            typeof status?.orchardBirthdayHeight === "number"
              ? status.orchardBirthdayHeight.toLocaleString()
              : "not set"
          }
          tone="muted"
        />
        <div className="flex items-end gap-2">
          <div className="min-w-0 flex-1">
            <Input
              mono
              value={birthdayEditStr}
              onChange={(e) => setBirthdayEditStr(e.target.value)}
              placeholder="Block height"
              disabled={scanning}
            />
          </div>
          <Button
            size="sm"
            disabled={scanning}
            onClick={async () => {
              setActionMsg("");
              try {
                const h = parseHeight(birthdayEditStr, "Birthday");
                await extensionApi.walletSetBirthdayHeight(h);
                onWalletMetaChanged?.();
              } catch (e) {
                setActionMsg((e as Error).message);
              }
            }}
          >
            Save birthday
          </Button>
        </div>
      </div>

      <div className="flex flex-wrap items-center gap-2">
        {!scan ? (
          <Hint>Checking scan status…</Hint>
        ) : !scanning ? (
          <>
            <Button variant="primary" size="sm" onClick={() => void startScanWindow(20_000)}>
              Last 20k
            </Button>
            <Button size="sm" onClick={() => void startScanCustomFields()}>
              Custom range
            </Button>
            {chainTip !== null && (
              <>
                <Button
                  size="sm"
                  title="Mainnet NU5 / Orchard activation height"
                  onClick={() =>
                    void startScanRange(Math.min(NU5_ORCHARD_START_MAINNET, chainTip), chainTip)
                  }
                >
                  NU5 → tip (mainnet)
                </Button>
                <Button
                  size="sm"
                  title="Testnet NU5 / Orchard activation height"
                  onClick={() =>
                    void startScanRange(Math.min(NU5_ORCHARD_START_TESTNET, chainTip), chainTip)
                  }
                >
                  NU5 → tip (testnet)
                </Button>
                <Button size="sm" onClick={() => void startScanRange(0, chainTip)}>
                  Full chain 0 → tip
                </Button>
              </>
            )}
          </>
        ) : (
          <Button
            variant="danger"
            size="sm"
            onClick={async () => {
              setActionMsg("");
              try {
                await extensionApi.walletStopScan();
              } catch (_) {}
            }}
          >
            Stop scan
          </Button>
        )}
      </div>

      {actionMsg && <Callout tone="danger">{actionMsg}</Callout>}
      {scanInfo && <Hint>{scanInfo}</Hint>}
    </div>
  );
}

function CompanionView({ nested = false }: { nested?: boolean }) {
  const [baseUrl, setBaseUrl] = useState("http://127.0.0.1:3000");
  const [lwdUrl, setLwdUrl] = useState<string>(DEFAULT_LWD_URL);
  const [apiKey, setApiKey] = useState("");
  const [log, setLog] = useState("");
  const [busy, setBusy] = useState(false);
  const [syncStart, setSyncStart] = useState("0");
  const [syncEnd, setSyncEnd] = useState("");
  const [syncTipFloor, setSyncTipFloor] = useState("");
  const [legacyZec, setLegacyZec] = useState<number | null>(null);
  const [legacyFeeZec, setLegacyFeeZec] = useState(0);

  const refreshLegacyStatus = async (prefsBase?: string) => {
    try {
      const prefs = prefsBase
        ? { baseUrl: prefsBase }
        : await getCompanionPrefs();
      const s = await extensionApi.companionSaplingStatus(prefs.baseUrl);
      if (s.has_legacy_balance && s.unspent_zec > 0) {
        setLegacyZec(s.unspent_zec);
        setLegacyFeeZec(s.fee_zec);
      } else {
        setLegacyZec(null);
      }
    } catch {
      setLegacyZec(null);
    }
  };

  useEffect(() => {
    getCompanionPrefs()
      .then((p) => {
        setBaseUrl(p.baseUrl);
        setLwdUrl(p.lightwalletdUrl);
        setApiKey(p.apiKey || "");
        void refreshLegacyStatus(p.baseUrl);
      })
      .catch(() => undefined);
  }, []);

  const run = async (fn: () => Promise<void>) => {
    setBusy(true);
    try {
      await fn();
    } finally {
      setBusy(false);
    }
  };

  const body = (
    <div className="space-y-3">
      <Hint>
        Optional: run <span className="nw-mono">nozywallet-api</span> or Nozy Desktop for
        lightwalletd compact sync. Zebrad JSON-RPC in Settings is enough for scan + send.
      </Hint>
      <Hint>
        On Windows, if lightwalletd runs in WSL, set{" "}
        <span className="nw-mono">LIGHTWALLETD_GRPC</span> on the API process (e.g.{" "}
        <span className="nw-mono">http://&lt;wsl-ip&gt;:9067</span>), not only{" "}
        <span className="nw-mono">127.0.0.1</span>.
      </Hint>

      {legacyZec !== null && (
        <Card tone="accent" className="space-y-2">
          <Eyebrow>Legacy funds</Eyebrow>
          <Hint>
            {legacyZec.toFixed(8)} ZEC available to move into shielded balance (fee ~
            {legacyFeeZec.toFixed(8)} ZEC). Uses the companion wallet data dir — not the in-extension
            WASM wallet.
          </Hint>
          <Button
            variant="primary"
            size="sm"
            disabled={busy}
            onClick={() =>
              run(async () => {
                const prefs = await getCompanionPrefs();
                const password =
                  window.prompt("Companion wallet password (to move legacy funds)") ?? "";
                if (!password) {
                  setLog("Cancelled — password required to move legacy funds.");
                  return;
                }
                await extensionApi.companionSaplingScan({
                  baseUrl: prefs.baseUrl,
                  password
                });
                const res = await extensionApi.companionSaplingShield({
                  baseUrl: prefs.baseUrl,
                  password
                });
                setLog(JSON.stringify(res, null, 2));
                await refreshLegacyStatus(prefs.baseUrl);
              })
            }
          >
            Move to shielded
          </Button>
        </Card>
      )}

      <Card className="space-y-2.5">
        <Input
          label="Nozy API base URL"
          mono
          value={baseUrl}
          onChange={(e) => setBaseUrl(e.target.value)}
          placeholder="http://127.0.0.1:3000"
        />
        <Input
          label="Companion API key (required for send/shield)"
          hint={
            <>
              Copy from the wallet data dir file <span className="nw-mono">companion_api_key</span>{" "}
              (printed when nozywallet-api starts), or set{" "}
              <span className="nw-mono">NOZY_API_KEY</span>.
            </>
          }
          mono
          type="password"
          autoComplete="off"
          value={apiKey}
          onChange={(e) => setApiKey(e.target.value)}
          placeholder="Paste companion API key"
        />
        <Input
          label="lightwalletd gRPC (optional, local only)"
          hint="For compact sync via the desktop API — not used for in-extension block scan (use Zebrad RPC in Settings). Operator opt-in: :9068 = lwd-mixnet-client."
          mono
          value={lwdUrl}
          onChange={(e) => setLwdUrl(e.target.value)}
          placeholder={DEFAULT_LWD_URL}
        />
        <div className="flex flex-wrap gap-2">
          <Button size="sm" onClick={() => setLwdUrl(DEFAULT_LWD_URL)}>
            Reset to local
          </Button>
          <Button size="sm" variant="ghost" onClick={() => setLwdUrl(MIXNET_LWD_GRPC_URL)}>
            Mixnet proxy :9068
          </Button>
          <Button
            variant="primary"
            size="sm"
            disabled={busy}
            onClick={() =>
              run(async () => {
                await setCompanionPrefs({ baseUrl, lightwalletdUrl: lwdUrl, apiKey });
                setLog("Saved companion URLs and API key to extension storage.");
              })
            }
          >
            Save settings
          </Button>
        </div>
      </Card>

      <div className="flex flex-wrap gap-2">
        <Button
          variant="primary"
          size="sm"
          disabled={busy}
          onClick={() =>
            run(async () => {
              const prefs = await getCompanionPrefs();
              const s = await extensionApi.companionStatus(prefs.baseUrl);
              setLog(
                JSON.stringify(
                  {
                    companionReachable: s.companionReachable,
                    healthStatus: s.healthStatus,
                    lwdChainTip: s.lwdChainTip
                  },
                  null,
                  2
                )
              );
              await refreshLegacyStatus(prefs.baseUrl);
            })
          }
        >
          Check API
        </Button>
        <Button
          size="sm"
          disabled={busy}
          onClick={() =>
            run(async () => {
              const prefs = await getCompanionPrefs();
              const q = prefs.lightwalletdUrl.trim();
              const info = await extensionApi.companionLwdInfo(
                prefs.baseUrl,
                q || undefined
              );
              setLog(JSON.stringify(info, null, 2));
            })
          }
        >
          Lightd info
        </Button>
        <Button
          size="sm"
          disabled={busy}
          onClick={() =>
            run(async () => {
              const prefs = await getCompanionPrefs();
              const q = prefs.lightwalletdUrl.trim();
              const tip = await extensionApi.companionLwdChainTip(
                prefs.baseUrl,
                q || undefined
              );
              setLog(JSON.stringify(tip, null, 2));
            })
          }
        >
          Chain tip
        </Button>
      </div>

      <Card className="space-y-2.5">
        <SectionTitle>Compact sync</SectionTitle>
        <Hint>Writes the desktop SQLite store through the companion API.</Hint>
        <div className="grid grid-cols-2 gap-2">
          <Input
            label="Start"
            mono
            value={syncStart}
            onChange={(e) => setSyncStart(e.target.value)}
            placeholder="0"
          />
          <Input
            label="End (optional)"
            mono
            value={syncEnd}
            onChange={(e) => setSyncEnd(e.target.value)}
            placeholder="tip"
          />
        </div>
        <Button
          size="sm"
          disabled={busy}
          onClick={() =>
            run(async () => {
              const prefs = await getCompanionPrefs();
              const start = Math.max(0, Math.floor(Number(syncStart) || 0));
              const endRaw = syncEnd.trim();
              const end =
                endRaw === "" ? undefined : Math.max(start, Math.floor(Number(endRaw) || 0));
              const q = prefs.lightwalletdUrl.trim();
              const res = await extensionApi.companionLwdSyncCompact({
                baseUrl: prefs.baseUrl,
                start,
                end,
                lightwalletd_url: q || undefined
              });
              setLog(JSON.stringify(res, null, 2));
              await refreshLegacyStatus(prefs.baseUrl);
            })
          }
        >
          Sync compact range
        </Button>
        <div className="nw-divider" />
        <Input
          label="Birthday floor for “to tip”"
          hint="Empty = default 1."
          mono
          value={syncTipFloor}
          onChange={(e) => setSyncTipFloor(e.target.value)}
          placeholder="start_floor (optional)"
        />
        <Button
          size="sm"
          disabled={busy}
          onClick={() =>
            run(async () => {
              const prefs = await getCompanionPrefs();
              const q = prefs.lightwalletdUrl.trim();
              const floorRaw = syncTipFloor.trim();
              const start_floor =
                floorRaw === "" ? undefined : Math.max(0, Math.floor(Number(floorRaw) || 0));
              const res = await extensionApi.companionLwdSyncCompactToTip({
                baseUrl: prefs.baseUrl,
                lightwalletd_url: q || undefined,
                start_floor
              });
              setLog(JSON.stringify(res, null, 2));
              await refreshLegacyStatus(prefs.baseUrl);
            })
          }
        >
          Sync compact to tip
        </Button>
      </Card>

      {log && <LogBlock>{log}</LogBlock>}
    </div>
  );

  if (nested) return body;

  return (
    <Screen>
      <PageHeader
        title="Local API"
        description="Optional companion for lightwalletd compact sync and legacy funds."
      />
      {body}
    </Screen>
  );
}

function SettingsView({
  endpoint,
  onEndpointChange,
  onLock,
  onSetAutoLock,
  status,
  scan,
  onWalletMetaChanged,
  onScanProgress
}: {
  endpoint: string;
  onEndpointChange: (url: string) => void;
  onLock: () => void;
  onSetAutoLock: (ms: number) => Promise<void>;
  status: WalletStatus | null;
  scan: WalletScanProgressResult | null;
  onWalletMetaChanged?: () => void;
  onScanProgress?: (p: WalletScanProgressResult) => void;
}) {
  const [msg, setMsg] = useState<string | null>(null);
  const [autoLockMin, setAutoLockMin] = useState("15");

  useEffect(() => {
    if (typeof status?.autoLockMs === "number" && status.autoLockMs >= 60_000) {
      setAutoLockMin(String(Math.round(status.autoLockMs / 60_000)));
    }
  }, [status?.autoLockMs]);
  const [showAdvanced, setShowAdvanced] = useState(false);

  return (
    <Screen>
      <PageHeader
        title="Settings"
        trailing={<Pill tone="neutral">v{chrome.runtime.getManifest().version}</Pill>}
      />

      <NodeConnectCard
        variant="settings"
        initialEndpoint={endpoint}
        onConnected={(url) => {
          if (isPublicLwdUrl(url)) {
            setMsg("NozyWallet sync connected. Sending still uses a local node when you have one.");
            return;
          }
          void onEndpointChange(url);
          setMsg("Node connected and saved.");
        }}
      />
      {msg && <Callout tone="success">{msg}</Callout>}

      <NetworkPrivacyPanel />

      <SeedRevealCard />

      <AccountsCard unlocked={Boolean(status?.unlocked)} onChanged={onWalletMetaChanged} />

      <ConnectedSitesCard />

      <WalletSyncPanel
        status={status}
        scan={scan}
        onScanProgress={onScanProgress}
        beforeSync={async () => {
          try {
            const res = await extensionApi.rpcConnect({ tryCompanion: true });
            if (res.rpcEndpoint !== endpoint) {
              await onEndpointChange(res.rpcEndpoint);
            }
            setMsg(
              `Using Zebrad at ${res.rpcEndpoint} (${res.blockCount.toLocaleString()} blocks) for sync.`
            );
          } catch (e) {
            setMsg((e as Error).message);
            throw e;
          }
        }}
      />

      <Card className="space-y-2.5">
        <SectionTitle>Security</SectionTitle>
        <div className="flex items-end gap-2">
          <div className="w-28">
            <Input
              label="Auto-lock (min)"
              mono
              value={autoLockMin}
              onChange={(e) => setAutoLockMin(e.target.value)}
            />
          </div>
          <Button
            size="sm"
            onClick={async () => {
              const mins = Math.max(1, Number(autoLockMin) || 15);
              await onSetAutoLock(mins * 60_000);
              setMsg("Session policy saved.");
            }}
          >
            Save
          </Button>
        </div>
        <Hint>
          Idle lock waits while a sync is still catching up, so the popout and full-page
          dashboard can sit idle without stopping the scan. After the wallet is caught up,
          idle time locks it again.
        </Hint>
        <Button variant="secondary" icon="lock" fullWidth onClick={onLock}>
          Lock wallet
        </Button>
      </Card>

      <Card flush>
        <ListRow
          title="Advanced"
          description="Birthday height, custom scan, local API"
          onClick={() => setShowAdvanced((v) => !v)}
          trailing={<Pill tone={showAdvanced ? "accent" : "neutral"}>{showAdvanced ? "Open" : "Show"}</Pill>}
        />
      </Card>
      {showAdvanced && (
        <Card className="space-y-3">
          <ScanView status={status} scan={scan} onWalletMetaChanged={onWalletMetaChanged} />
          <div className="nw-divider" />
          <SectionTitle>Local API (optional)</SectionTitle>
          <CompanionView nested />
        </Card>
      )}
    </Screen>
  );
}

function PendingApprovals({
  approvals,
  onApprove,
  onReject
}: {
  approvals: PendingApproval[];
  onApprove: (id: string) => Promise<void>;
  onReject: (id: string) => Promise<void>;
}) {
  if (approvals.length === 0) return null;
  return (
    <div
      className="space-y-2 px-4 py-3"
      style={{ borderBottom: "1px solid var(--nw-border)", background: "var(--nw-platinum-soft)" }}
    >
      <Eyebrow>Pending site requests</Eyebrow>
      {approvals.map((a) => {
        const payload = a.payload as Record<string, unknown>;
        const origin = String(payload.origin || "Unknown site");
        const address = String(payload.address || "");
        const message = String(payload.message || "");
        const title =
          a.kind === "connect" ? "Connect" : a.kind === "sign" ? "Sign message" : "Transaction";
        return (
          <Card key={a.id} className="space-y-2">
            <div className="flex items-center gap-2">
              <span className="text-[13px] font-semibold">{title}</span>
              {a.kind === "transaction" &&
                (() => {
                  const p = payload.preflight as
                    | { input_mode?: string; inputs_used?: number }
                    | undefined;
                  if (!p) return <Pill tone="neutral">Preflight pending</Pill>;
                  const mode = String(p.input_mode || "single");
                  const used = Number(p.inputs_used ?? 0);
                  return (
                    <Pill tone={mode === "multi" ? "accent" : "success"}>
                      {mode} ×{used}
                    </Pill>
                  );
                })()}
            </div>
            {a.kind === "connect" && (
              <>
                <Hint>
                  <strong>{origin}</strong> wants to see your shielded address. Only that address
                  is shared — not your balance or notes.
                </Hint>
                {address ? <div className="nw-mono break-all text-[12px]">{address}</div> : null}
              </>
            )}
            {a.kind === "sign" && (
              <>
                <Hint>
                  <strong>{origin}</strong> wants a signature for the message below. Signing does
                  not spend funds.
                </Hint>
                <LogBlock>{message || "(empty message)"}</LogBlock>
              </>
            )}
            {a.kind === "transaction" && (
              <>
                {Boolean(payload.preflightError) && (
                  <Callout tone="warn">
                    Preflight warning: {String(payload.preflightError)}
                  </Callout>
                )}
                <LogBlock>{JSON.stringify(payload, null, 2)}</LogBlock>
              </>
            )}
            <div className="flex gap-2">
              <Button variant="primary" size="sm" className="flex-1" onClick={() => onApprove(a.id)}>
                Approve
              </Button>
              <Button size="sm" className="flex-1" onClick={() => onReject(a.id)}>
                Reject
              </Button>
            </div>
          </Card>
        );
      })}
    </div>
  );
}

function ConnectedSitesCard() {
  const [sites, setSites] = useState<string[]>([]);
  const [msg, setMsg] = useState<string | null>(null);

  const reload = async () => {
    const list = await extensionApi.walletListConnectedSites();
    setSites(Array.isArray(list) ? list : []);
  };

  useEffect(() => {
    void reload().catch(() => undefined);
  }, []);

  return (
    <Card className="space-y-2.5">
      <SectionTitle>Connected sites</SectionTitle>
      <Hint>
        Approved sites can read this wallet&apos;s shielded address. They cannot see balances,
        notes, or keys.
      </Hint>
      {sites.length === 0 ? (
        <Hint>No sites connected.</Hint>
      ) : (
        sites.map((origin) => (
          <div key={origin} className="flex items-center gap-2">
            <span className="min-w-0 flex-1 truncate text-[12px]">{origin}</span>
            <Button
              size="sm"
              onClick={async () => {
                await extensionApi.walletDisconnectSite(origin);
                setMsg(`Disconnected ${origin}`);
                await reload();
              }}
            >
              Disconnect
            </Button>
          </div>
        ))
      )}
      {msg ? <Hint>{msg}</Hint> : null}
    </Card>
  );
}

function SeedBackupGate({ onConfirmed }: { onConfirmed: () => void }) {
  const [mnemonic, setMnemonic] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    let cancelled = false;
    extensionApi
      .walletPendingBackupPhrase()
      .then((result) => {
        if (!cancelled) setMnemonic(result.mnemonic);
      })
      .catch((e: unknown) => {
        if (!cancelled) setError(e instanceof Error ? e.message : "Could not open the recovery phrase.");
      });
    return () => {
      cancelled = true;
    };
  }, []);

  return (
    <Screen>
      <div className="pt-1 text-center">
        <img className="nw-hero-logo nw-hero-logo--welcome" src="./logo.jpg" alt="Nozy Wallet" />
        <h1 className="nw-title mt-3">Backup your wallet</h1>
        <Hint className="mt-1.5">Save the phrase, then confirm a few word numbers before using the wallet.</Hint>
      </div>
      {error && <Callout tone="danger">{error}</Callout>}
      {mnemonic ? (
        <SeedBackupPanel
          mnemonic={mnemonic}
          onConfirmed={(answers) => {
            void extensionApi.walletConfirmSeedBackup(answers).then(onConfirmed).catch((e: unknown) => {
              setError(e instanceof Error ? e.message : "Could not confirm the backup.");
            });
          }}
        />
      ) : !error ? (
        <Hint className="text-center">Loading recovery phrase…</Hint>
      ) : null}
    </Screen>
  );
}

function ChainSyncPopup({
  scan,
  onOpenSync
}: {
  scan: WalletScanProgressResult | null;
  onOpenSync: () => void;
}) {
  if (!scan || !isScanInProgress(scan)) return null;
  const tip = Math.floor(Number(scan.endHeight ?? 0));
  const cursor = Number(scan.currentHeight ?? 0);
  const synced =
    Number.isFinite(tip) && tip > 0 && Number.isFinite(cursor)
      ? Math.max(0, Math.min(tip, Math.floor(cursor) - 1))
      : null;
  const detail =
    synced != null
      ? `height ${synced.toLocaleString()} / ${tip.toLocaleString()} · ${scan.discoveredNotes ?? 0} notes · ${scanRateLabel(scan) ?? "estimating…"}`
      : `${scan.discoveredNotes ?? 0} notes · ${scanRateLabel(scan) ?? "estimating…"}`;
  return (
    <div className="shrink-0 px-3 pb-1 pt-2">
      <button type="button" className="w-full text-left" onClick={onOpenSync}>
        <CyberpunkSyncPanel
          headline={`${scanPercentLabel(scan)}% · ${(scan.scannedBlocks ?? 0).toLocaleString()} / ${(scan.totalBlocks ?? 0).toLocaleString()} blocks`}
          detail={detail}
          percent={scanPercentDisplay(scan)}
        />
      </button>
    </div>
  );
}

export function App() {
  const { view, setView } = useUiStore();
  const [status, setStatus] = useState<WalletStatus | null>(null);
  const [approvals, setApprovals] = useState<PendingApproval[]>([]);
  const [txs, setTxs] = useState<TxStateEntry[]>([]);
  const [bootDebug, setBootDebug] = useState<string | null>(null);
  const [moreOpen, setMoreOpen] = useState(false);
  /** Preferred Create/Restore tab after wiping the extension vault from Unlock. */
  const [welcomeMode, setWelcomeMode] = useState<"restore" | "create">("restore");
  /** Orchard block scan progress; polled app-wide so it keeps updating when you leave Receive. */
  const [scanProgress, setScanProgress] = useState<WalletScanProgressResult | null>(null);
  const restoreRewindKicked = useRef(false);
  const activitySyncKey = useRef("");
  const endpoint = useMemo(() => status?.rpcEndpoint || DEFAULT_RPC, [status]);

  const refresh = async () => {
    try {
      setBootDebug("startup: wallet_status");
      const nextStatus = await extensionApi.walletStatus();
      setStatus(nextStatus);
      if (!nextStatus.exists) setView("welcome");
      else if (!nextStatus.unlocked) setView("unlock");
      else if (view === "welcome" || view === "unlock") {
        setView(viewFromUrl() ?? "dashboard");
      }

      setBootDebug("startup: wallet_get_pending_approvals");
      const nextApprovals = await extensionApi.walletGetPendingApprovals();
      setApprovals(nextApprovals);

      setBootDebug("startup: wallet_get_transactions");
      const txState = await extensionApi.walletGetTransactions();
      setTxs(Array.isArray(txState.txs) ? txState.txs : []);
      setBootDebug(null);

      return;
    } catch (err) {
      const msg = String((err as Error)?.message || err || "unknown");
      setBootDebug(`startup-error: ${msg}`);
      throw err;
    }
  };

  const resetVaultToWelcome = async (mode: "restore" | "create") => {
    setWelcomeMode(mode);
    await extensionApi.walletReset();
    await refresh();
  };

  useEffect(() => {
    refresh().catch((err) => {
      console.error(err);
    });
    const id = setInterval(() => {
      extensionApi.walletGetPendingApprovals().then(setApprovals).catch(() => undefined);
    }, 1500);
    return () => {
      clearInterval(id);
    };
  }, []);

  useEffect(() => {
    if (!status?.unlocked) {
      setScanProgress(null);
      restoreRewindKicked.current = false;
      return;
    }
    let cancelled = false;
    async function tick() {
      try {
        const p = await extensionApi.walletScanProgress();
        if (cancelled) return;
        if (p.sessionUnlocked === false) {
          setStatus((current) => (current ? { ...current, unlocked: false } : current));
          setView("unlock");
          return;
        }
        setScanProgress(p);
        const activityKey = `${p.discoveredNotes ?? 0}:${p.totalBalanceZats ?? 0}:${p.status}`;
        if (activitySyncKey.current !== activityKey) {
          activitySyncKey.current = activityKey;
          const txState = await extensionApi.walletGetTransactions();
          if (!cancelled) setTxs(Array.isArray(txState.txs) ? txState.txs : []);
        }
        if (
          !cancelled &&
          !restoreRewindKicked.current &&
          shouldJumpToOwnBirthday(p, status?.orchardBirthdayHeight)
        ) {
          restoreRewindKicked.current = true;
          const ownBirthday = status?.orchardBirthdayHeight as number;
          void extensionApi
            .walletStartScan({
              startHeight: ownBirthday,
              endHeight: typeof p.endHeight === "number" ? p.endHeight : undefined
            })
            .catch(() => {
              restoreRewindKicked.current = false;
            });
        }
      } catch {
        /* keep the last scan progress */
      }
    }
    tick();
    let id = setInterval(tick, 2000);
    return () => {
      cancelled = true;
      clearInterval(id);
    };
  }, [status?.unlocked, status?.orchardBirthdayHeight, status?.restoredFromPhrase]);

  // Poll faster while scanning so each integer % step is visible.
  useEffect(() => {
    if (!status?.unlocked || scanProgress?.status !== "scanning") return;
    let cancelled = false;
    const fast = setInterval(async () => {
      try {
        const p = await extensionApi.walletScanProgress();
        if (cancelled) return;
        if (p.sessionUnlocked === false) {
          setStatus((current) => (current ? { ...current, unlocked: false } : current));
          setView("unlock");
          return;
        }
        setScanProgress(p);
        const activityKey = `${p.discoveredNotes ?? 0}:${p.totalBalanceZats ?? 0}:${p.status}`;
        if (activitySyncKey.current !== activityKey) {
          activitySyncKey.current = activityKey;
          const txState = await extensionApi.walletGetTransactions();
          if (!cancelled) setTxs(Array.isArray(txState.txs) ? txState.txs : []);
        }
      } catch {
        /* ignore transient poll errors */
      }
    }, 400);
    return () => {
      cancelled = true;
      clearInterval(fast);
    };
  }, [status?.unlocked, scanProgress?.status]);

  const needsSeedBackup = Boolean(status?.unlocked && status.seedBackupConfirmed === false);

  const showAppBar = view !== "welcome" && view !== "unlock" && !needsSeedBackup;
  const pageUnlocked = isFullPage() && Boolean(status?.unlocked);

  const lockWallet = async () => {
    await extensionApi.walletLock();
    await refresh();
  };

  const chainSync = showAppBar && status?.unlocked && view !== "settings" && (
    <ChainSyncPopup
      scan={scanProgress}
      onOpenSync={() => {
        setMoreOpen(false);
        setView("settings");
      }}
    />
  );

  const mainViews = (
    <>
      {bootDebug && (
        <div className="px-4 pt-3">
          <Callout tone="danger">{bootDebug}</Callout>
        </div>
      )}
      <PendingApprovals
        approvals={approvals}
        onApprove={async (id) => {
          await extensionApi.walletApproveRequest(id);
          setApprovals(await extensionApi.walletGetPendingApprovals());
        }}
        onReject={async (id) => {
          await extensionApi.walletRejectRequest(id);
          setApprovals(await extensionApi.walletGetPendingApprovals());
        }}
      />

      {!pageUnlocked && status?.unlocked && MORE_VIEWS.includes(view) && (
        <div
          className="px-2 py-1.5"
          style={{ borderBottom: "1px solid var(--nw-border)" }}
        >
          <Button
            variant="ghost"
            size="sm"
            onClick={() => setView("dashboard")}
            style={{ color: "var(--nw-platinum)" }}
          >
            <span className="rotate-180">
              <Icon name="chevron" size={13} />
            </span>
            Home
          </Button>
        </div>
      )}

      {view === "welcome" && (
        <WelcomeView
          initialMode={welcomeMode}
          onCreated={() => {
            refresh().catch(console.error);
          }}
          onRestored={() => {
            refresh().catch(console.error);
          }}
        />
      )}
      {view === "unlock" && (
        <UnlockView
          onUnlocked={() => refresh().catch(console.error)}
          onCreate={() => resetVaultToWelcome("create")}
          onRestore={() => resetVaultToWelcome("restore")}
        />
      )}
      {view === "dashboard" && (
          <DashboardView
            pageMode={pageUnlocked}
            status={status}
            txs={txs}
            scan={scanProgress}
            onAccountsChanged={() => void refresh()}
          onRetry={async (id) => {
            await extensionApi.walletRetryBroadcast(id);
            await refresh();
          }}
          onSpeedUp={async (id) => {
            await extensionApi.walletSpeedUp(id);
            await refresh();
          }}
        />
      )}
      {view === "send" && <SendView />}
      {view === "activity" && (
        <ActivityView
          pageMode={pageUnlocked}
          txs={txs}
          onRetry={async (id) => {
            await extensionApi.walletRetryBroadcast(id);
            await refresh();
          }}
          onSpeedUp={async (id) => {
            await extensionApi.walletSpeedUp(id);
            await refresh();
          }}
        />
      )}
      {view === "receive" && <ReceiveView status={status} />}
      {view === "companion" && <CompanionView />}
      {view === "vote" && <VoteView />}
      {view === "bonsai" && <BonsaiView />}
      {view === "crosslink" && <CrosslinkComingSoon />}
      {view === "rhea" && <RheaView />}
      {view === "browser" && <BrowserView />}
      {view === "settings" && (
        <SettingsView
          endpoint={endpoint}
          status={status}
          scan={scanProgress}
          onWalletMetaChanged={() => void refresh()}
          onScanProgress={setScanProgress}
          onEndpointChange={async (url) => {
            await extensionApi.rpcSetEndpoint(url);
            await refresh();
          }}
          onLock={lockWallet}
          onSetAutoLock={async (ms) => {
            await extensionApi.walletSetSessionPolicy(ms);
            setStatus((current) => (current ? { ...current, autoLockMs: ms } : current));
          }}
        />
      )}
    </>
  );

  if (needsSeedBackup) {
    return (
      <SeedBackupGate
        onConfirmed={() => {
          refresh().catch(console.error);
        }}
      />
    );
  }

  if (pageUnlocked) {
    return (
      <FullWalletShell
        view={view}
        address={status?.address ?? null}
        accountName={status?.activeAccount?.name}
        unlocked={Boolean(status?.unlocked)}
        onAccountChanged={() => void refresh()}
        onNavigate={(next) => {
          setMoreOpen(false);
          setView(next);
        }}
        onLock={() => void lockWallet()}
      >
        {chainSync}
        {mainViews}
      </FullWalletShell>
    );
  }

  return (
    <div className="relative flex h-full flex-col overflow-hidden">
      {showAppBar && (
        <AppHeader
          scan={scanProgress}
          unlocked={Boolean(status?.unlocked)}
          showBrand={false}
          onOpenSync={() => {
            setMoreOpen(false);
            setView("settings");
          }}
          onLock={lockWallet}
        />
      )}
      {chainSync}
      <div className="min-h-0 flex-1 overflow-y-auto">{mainViews}</div>

      {status?.unlocked && (
        <BottomNav
          view={view}
          moreOpen={moreOpen}
          onChange={(next) => {
            setMoreOpen(false);
            setView(next);
          }}
          onOpenMore={() => setMoreOpen((v) => !v)}
        />
      )}

      {moreOpen && (
        <MoreSheet
          onSelect={(next) => {
            setMoreOpen(false);
            if (!isFullPage() && (next === "crosslink" || next === "browser")) {
              void openWalletPage({ view: next === "crosslink" ? "dashboard" : next });
              return;
            }
            setView(next);
          }}
          onClose={() => setMoreOpen(false)}
          onOpenFull={
            isFullPage()
              ? undefined
              : () => {
                  void openWalletPage({ view: "dashboard" });
                }
          }
          onLogout={lockWallet}
        />
      )}
    </div>
  );
}

