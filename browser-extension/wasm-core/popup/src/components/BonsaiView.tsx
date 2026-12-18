import { useCallback, useEffect, useState } from "react";
import QRCode from "react-qr-code";
import { extensionApi, type BonsaiDeskStatus } from "../lib/extensionApi";
import {
  Button,
  Callout,
  Card,
  CopyButton,
  Eyebrow,
  Hint,
  Input,
  PageHeader,
  Pill,
  Screen,
  StatRow,
  Textarea
} from "./ui";

type WalletMode = "checking" | "empty" | "create" | "restore" | "ready";

function zec(zatoshis: number): string {
  return (zatoshis / 100_000_000).toFixed(8);
}

function messageOf(error: unknown, fallback: string): string {
  if (error instanceof Error && error.message.trim()) return error.message;
  if (typeof error === "string" && error.trim()) return error;
  return fallback;
}

function zatoshisOf(text: string): string {
  const trimmed = text.trim();
  if (!/^\d+(\.\d{1,8})?$/.test(trimmed)) return "";
  const [whole, frac = ""] = trimmed.split(".");
  const padded = `${frac}00000000`.slice(0, 8);
  const zat = BigInt(whole) * 100_000_000n + BigInt(padded);
  return zat > 0n ? zat.toString() : "";
}

export function BonsaiView() {
  const [mode, setMode] = useState<WalletMode>("checking");
  const [status, setStatus] = useState<BonsaiDeskStatus | null>(null);
  const [draftPhrase, setDraftPhrase] = useState("");
  const [restoreInput, setRestoreInput] = useState("");
  const [revealedPhrase, setRevealedPhrase] = useState<string | null>(null);
  const [receiveOpen, setReceiveOpen] = useState(false);
  const [confirmRemove, setConfirmRemove] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [recipient, setRecipient] = useState("");
  const [amount, setAmount] = useState("");
  const [notice, setNotice] = useState<string | null>(null);

  const refresh = useCallback(async () => {
    try {
      const next = await extensionApi.bonsaiDeskStatus();
      setStatus(next);
      setMode(next.hasWallet ? "ready" : "empty");
      setError(null);
    } catch (err) {
      setError(messageOf(err, "Could not read the Bonsai wallet"));
    }
  }, []);

  useEffect(() => {
    void refresh();
  }, [refresh]);

  useEffect(() => {
    if (mode !== "ready") return;
    const timer = window.setInterval(() => {
      void refresh();
    }, 15000);
    return () => window.clearInterval(timer);
  }, [mode, refresh]);

  const startCreate = async () => {
    setBusy(true);
    setError(null);
    try {
      const res = await extensionApi.bonsaiWalletGenerate();
      setDraftPhrase(res.mnemonic);
      setMode("create");
    } catch (err) {
      setError(messageOf(err, "Could not generate a recovery phrase."));
    } finally {
      setBusy(false);
    }
  };

  const confirmCreate = async () => {
    setBusy(true);
    setError(null);
    try {
      await extensionApi.bonsaiWalletSave(draftPhrase);
      setDraftPhrase("");
      setStatus(null);
      setMode("checking");
      await refresh();
    } catch (err) {
      setError(messageOf(err, "Could not save the Bonsai wallet."));
    } finally {
      setBusy(false);
    }
  };

  const submitRestore = async () => {
    setBusy(true);
    setError(null);
    try {
      await extensionApi.bonsaiWalletSave(restoreInput);
      setRestoreInput("");
      setStatus(null);
      setMode("checking");
      await refresh();
    } catch (err) {
      setError(messageOf(err, "That recovery phrase is not valid."));
    } finally {
      setBusy(false);
    }
  };

  const toggleReveal = async () => {
    if (revealedPhrase !== null) {
      setRevealedPhrase(null);
      return;
    }
    setError(null);
    try {
      const res = await extensionApi.bonsaiWalletReveal();
      setRevealedPhrase(res.mnemonic);
    } catch (err) {
      setError(messageOf(err, "Could not read the Bonsai recovery phrase."));
    }
  };

  const removeWallet = async () => {
    setBusy(true);
    setError(null);
    try {
      await extensionApi.bonsaiWalletRemove();
      setStatus(null);
      setRevealedPhrase(null);
      setReceiveOpen(false);
      setConfirmRemove(false);
      setNotice(null);
      setRecipient("");
      setAmount("");
      setMode("empty");
    } catch (err) {
      setError(messageOf(err, "Could not remove the Bonsai wallet."));
    } finally {
      setBusy(false);
    }
  };

  const amountZatoshis = zatoshisOf(amount);
  const canPay =
    Boolean(status?.spendable) && recipient.trim().startsWith("tu1") && amountZatoshis !== "";

  const pay = async () => {
    if (!canPay) return;
    setBusy(true);
    setNotice(null);
    setError(null);
    try {
      const result = await extensionApi.bonsaiDeskPay(recipient.trim(), amountZatoshis);
      setNotice(result.message);
      setAmount("");
      await refresh();
    } catch (err) {
      setError(messageOf(err, "Payment failed"));
    } finally {
      setBusy(false);
    }
  };

  if (mode === "checking") {
    return (
      <Screen>
        <div className="flex flex-col items-center gap-3 py-8">
          <img src="./bonsai-desk.png" alt="Bonsai wallet" className="w-24 object-contain" />
          <Hint>Checking Bonsai wallet…</Hint>
          {error ? <Callout tone="danger">{error}</Callout> : null}
        </div>
      </Screen>
    );
  }

  if (mode === "empty") {
    return (
      <Screen>
        <div className="flex flex-col items-center gap-2 text-center">
          <img src="./bonsai-desk.png" alt="Bonsai wallet" className="w-28 object-contain" />
          <PageHeader
            title="Bonsai wallet"
            description="A separate mainnet Bonsai wallet with its own recovery phrase."
          />
        </div>
        <Card className="space-y-2">
          <Eyebrow>Separate wallet</Eyebrow>
          <Hint>
            This wallet has its own recovery phrase, separate from your main shielded Nozy wallet.
            It is encrypted in extension storage while your wallet is locked.
          </Hint>
          <Hint>
            Coins sent to a Bonsai tu1 address are public post-quantum ZEC. Creating or removing
            this wallet does not touch your shielded balance.
          </Hint>
        </Card>
        {error ? <Callout tone="danger">{error}</Callout> : null}
        <div className="space-y-2">
          <Button variant="primary" fullWidth disabled={busy} onClick={() => void startCreate()}>
            {busy ? "Generating…" : "Create Bonsai wallet"}
          </Button>
          <Button
            variant="secondary"
            fullWidth
            disabled={busy}
            onClick={() => {
              setError(null);
              setRestoreInput("");
              setMode("restore");
            }}
          >
            Restore Bonsai wallet
          </Button>
        </div>
      </Screen>
    );
  }

  if (mode === "create") {
    return (
      <Screen>
        <div className="flex flex-col items-center gap-2 text-center">
          <img src="./bonsai-desk.png" alt="Bonsai wallet" className="w-20 object-contain" />
          <PageHeader
            title="Save Bonsai phrase"
            description="Write these words down before opening your Bonsai wallet."
          />
        </div>
        <Card className="space-y-3">
          <Eyebrow>Recovery phrase</Eyebrow>
          <p className="nw-mono select-all text-[12px] leading-relaxed">{draftPhrase}</p>
          <CopyButton value={draftPhrase} label="Copy phrase" fullWidth variant="secondary" />
        </Card>
        <Hint>
          This phrase is separate from your main Nozy wallet. If you lose it, ZEC on this Bonsai
          address cannot be recovered.
        </Hint>
        {error ? <Callout tone="danger">{error}</Callout> : null}
        <div className="space-y-2">
          <Button variant="primary" fullWidth disabled={busy} onClick={() => void confirmCreate()}>
            {busy ? "Saving…" : "I saved it — open wallet"}
          </Button>
          <Button
            variant="secondary"
            fullWidth
            disabled={busy}
            onClick={() => {
              setDraftPhrase("");
              setError(null);
              setMode("empty");
            }}
          >
            Back
          </Button>
        </div>
      </Screen>
    );
  }

  if (mode === "restore") {
    return (
      <Screen>
        <div className="flex flex-col items-center gap-2 text-center">
          <img src="./bonsai-desk.png" alt="Bonsai wallet" className="w-20 object-contain" />
          <PageHeader
            title="Restore Bonsai wallet"
            description="Enter your Bonsai recovery phrase. Your main shielded wallet stays separate."
          />
        </div>
        <Textarea
          label="Recovery phrase"
          value={restoreInput}
          placeholder="Enter 12 or 24 recovery words"
          rows={4}
          autoComplete="off"
          spellCheck={false}
          onChange={(event) => {
            setRestoreInput(event.target.value);
            setError(null);
          }}
        />
        {error ? <Callout tone="danger">{error}</Callout> : null}
        <div className="space-y-2">
          <Button
            variant="primary"
            fullWidth
            disabled={busy || !restoreInput.trim()}
            onClick={() => void submitRestore()}
          >
            {busy ? "Restoring…" : "Restore wallet"}
          </Button>
          <Button
            variant="secondary"
            fullWidth
            disabled={busy}
            onClick={() => {
              setRestoreInput("");
              setError(null);
              setMode("empty");
            }}
          >
            Back
          </Button>
        </div>
      </Screen>
    );
  }

  return (
    <Screen>
      <PageHeader
        title="Bonsai wallet"
        description="Separate mainnet Bonsai wallet. Coins sent here are public ZEC."
      />
      <Card>
        <div className="mb-2">
          <Pill tone="accent">NU8 Bonsai · Mainnet</Pill>
        </div>
        <Hint>
          This Bonsai wallet has its own recovery phrase, separate from your main shielded wallet.
          A coin here is public. Sends pay another tu1 address and do not move shielded ZEC.
        </Hint>
      </Card>
      {error ? <Callout tone="danger">{error}</Callout> : null}
      {notice ? <Callout tone="success">{notice}</Callout> : null}
      {status ? (
        <Card>
          <p className="nw-mono break-all text-[12px]">{status.address}</p>
          {status.address ? (
            <div className="mt-3 grid grid-cols-2 gap-2">
              <Button
                variant="primary"
                onClick={() => setReceiveOpen((current) => !current)}
              >
                {receiveOpen ? "Hide QR" : "Receive ZEC"}
              </Button>
              <CopyButton value={status.address} label="Copy address" variant="secondary" />
            </div>
          ) : null}
          {receiveOpen && status.address ? (
            <div className="mt-3 flex flex-col items-center gap-2.5 rounded-xl border border-white/10 bg-black/30 p-3">
              <div className="nw-receive__qr">
                <QRCode value={status.address} size={172} bgColor="#ffffff" fgColor="#0b0b0e" />
              </div>
              <Hint className="text-center">
                Verify this starts with tu1. Send from an NU8 / Bonsai-capable wallet. To fund from
                Coinbase (t1 → tu1), use the same Bonsai recovery phrase on Nozy Mobile iOS.
              </Hint>
            </div>
          ) : null}
          <Hint className="mt-3">{status.message}</Hint>
          <div className="mt-3 space-y-1">
            <StatRow label="Confirmed" value={`${zec(status.confirmedZatoshis)} ZEC`} />
            <StatRow label="Pending" value={`${zec(status.pendingZatoshis)} ZEC`} />
            <StatRow label="Confirmations" value={String(status.confirmations)} />
          </div>
          <div className="mt-3 space-y-2">
            <Input
              label="Pay tu address"
              value={recipient}
              placeholder="tu1…"
              autoComplete="off"
              spellCheck={false}
              onChange={(event) => setRecipient(event.target.value)}
            />
            <Input
              label="Amount (ZEC)"
              value={amount}
              placeholder="0.00000000"
              inputMode="decimal"
              onChange={(event) => setAmount(event.target.value)}
            />
            <Button variant="primary" fullWidth disabled={!canPay || busy} onClick={() => void pay()}>
              {busy ? "Paying…" : "Pay"}
            </Button>
          </div>
        </Card>
      ) : (
        <Hint>Checking the NU8 address…</Hint>
      )}

      <Card className="space-y-2">
        <Eyebrow>Backup &amp; wallet</Eyebrow>
        <Button variant="secondary" fullWidth onClick={() => void toggleReveal()}>
          {revealedPhrase !== null ? "Hide recovery phrase" : "Show recovery phrase"}
        </Button>
        {revealedPhrase !== null ? (
          <div className="space-y-2 rounded-xl border border-white/10 bg-black/30 p-3">
            <p className="nw-mono select-all text-[12px] leading-relaxed">{revealedPhrase}</p>
            <CopyButton value={revealedPhrase} label="Copy phrase" fullWidth variant="secondary" />
          </div>
        ) : null}
        {confirmRemove ? (
          <div className="space-y-2 pt-1">
            <Hint>
              Removes only the Bonsai wallet from this extension. Your main shielded wallet stays
              intact. Make sure your Bonsai phrase is backed up.
            </Hint>
            <div className="grid grid-cols-2 gap-2">
              <Button variant="secondary" disabled={busy} onClick={() => setConfirmRemove(false)}>
                Cancel
              </Button>
              <Button variant="primary" disabled={busy} onClick={() => void removeWallet()}>
                {busy ? "Removing…" : "Remove"}
              </Button>
            </div>
          </div>
        ) : (
          <Button variant="ghost" fullWidth onClick={() => setConfirmRemove(true)}>
            Remove Bonsai wallet
          </Button>
        )}
      </Card>
    </Screen>
  );
}
