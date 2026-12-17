import { useCallback, useEffect, useState } from "react";
import toast from "react-hot-toast";
import { Copy, CheckCircle } from "@solar-icons/react";
import { walletApi } from "../lib/api";
import type { BonsaiDeskStatus } from "../lib/types";
import { Button } from "../components/Button";
import { PageHeader } from "../components/PageHeader";
import { FeatureShell, MetricTile } from "../components/FeatureSurface";
import { Modal } from "../components/Modal";

function zatToTaz(zat: number): string {
  return (zat / 100_000_000).toFixed(8);
}

function invokeError(error: unknown, fallback: string): string {
  if (typeof error === "string" && error.trim()) return error;
  if (error instanceof Error && error.message) return error.message;
  if (error && typeof error === "object" && "message" in error) {
    const message = (error as { message?: unknown }).message;
    if (typeof message === "string" && message.trim()) return message;
  }
  return fallback;
}

export function AgentDeskPage() {
  const [status, setStatus] = useState<BonsaiDeskStatus | null>(null);
  const [loadError, setLoadError] = useState<string | null>(null);
  const [busy, setBusy] = useState<"faucet" | "spend" | null>(null);
  const [confirmOpen, setConfirmOpen] = useState(false);
  const [copied, setCopied] = useState(false);

  const refresh = useCallback(async () => {
    try {
      const res = await walletApi.getBonsaiDeskStatus();
      setStatus(res.data);
      setLoadError(null);
    } catch (error) {
      setLoadError(invokeError(error, "Could not read the NU8 address"));
    }
  }, []);

  useEffect(() => {
    void refresh();
    const timer = window.setInterval(() => {
      void refresh();
    }, 15000);
    return () => window.clearInterval(timer);
  }, [refresh]);

  const copyAddress = async () => {
    if (!status?.address) return;
    try {
      await navigator.clipboard.writeText(status.address);
      setCopied(true);
      window.setTimeout(() => setCopied(false), 1600);
    } catch {
      toast.error("Could not copy the address");
    }
  };

  const requestFaucet = async () => {
    setBusy("faucet");
    try {
      const res = await walletApi.requestBonsaiFaucet();
      toast.success(res.data.message);
      await refresh();
    } catch (error) {
      toast.error(invokeError(error, "Faucet request failed"));
    } finally {
      setBusy(null);
    }
  };

  const spend = async () => {
    setBusy("spend");
    try {
      const res = await walletApi.spendBonsaiFaucet();
      toast.success(res.data.message);
      setConfirmOpen(false);
      await refresh();
    } catch (error) {
      toast.error(invokeError(error, "Spend failed"));
    } finally {
      setBusy(null);
    }
  };

  const enabled = status?.enabled === true;
  const checking = status == null && loadError == null;

  return (
    <div className="flex flex-col gap-8 animate-fade-in w-full pb-4">
      <PageHeader
        title="Agent desk"
        description="A throwaway Bonsai address on the public testnet. The coins have no value and are not this wallet's ZEC."
      />

      <FeatureShell tone="platinum">
        <p className="text-[0.65rem] font-bold uppercase tracking-[0.22em] text-emerald-200">
          Privacy
        </p>
        <ul className="mt-3 space-y-2 text-sm leading-relaxed text-emerald-50/90">
          <li>The test key is created on this computer. It is not the wallet seed, and this desk does not show it.</li>
          <li>The address starts with tutest1. A coin there is public: the amount and the time are on the chain.</li>
          <li>The only payment this desk builds spends the faucet coin to the next address of the same test key.</li>
          <li>Do not send real ZEC here. Home still shows the shielded balance.</li>
        </ul>
      </FeatureShell>

      {checking ? (
        <p className="text-sm text-emerald-100/70">Checking the NU8 address…</p>
      ) : null}

      {loadError ? (
        <div className="rounded-2xl border border-amber-400/40 bg-amber-500/10 px-4 py-3 text-sm text-amber-50">
          {loadError}
        </div>
      ) : null}

      {status && !enabled ? (
        <FeatureShell tone="platinum">
          <h3 className="text-lg font-semibold text-primary-100">Bonsai address not ready</h3>
          <p className="mt-2 max-w-2xl text-sm leading-relaxed text-emerald-100/80">
            The Bonsai address is not available yet. The public testnet lightwalletd has to
            report an NU8 height before this desk can show a tutest1 address.
          </p>
        </FeatureShell>
      ) : null}

      {enabled && status ? (
        <FeatureShell tone="platinum">
          <div className="flex flex-wrap items-center gap-2">
            <span className="rounded-full border border-amber-400/50 bg-amber-500/15 px-3 py-1 text-[0.65rem] font-bold uppercase tracking-[0.18em] text-amber-100">
              NU8 Bonsai
            </span>
            <span className="text-xs text-emerald-200/70">Public test coins</span>
          </div>
          <div className="mt-4 flex flex-wrap items-start gap-2">
            <code className="min-w-0 flex-1 break-all font-mono text-sm text-emerald-50">
              {status.address}
            </code>
            <Button variant="outline" size="sm" onClick={() => void copyAddress()} className="gap-2">
              {copied ? <CheckCircle size={16} /> : <Copy size={16} />}
              {copied ? "Copied" : "Copy"}
            </Button>
          </div>
          <p className="mt-3 text-sm leading-relaxed text-emerald-100/80">{status.message}</p>
          <div className="mt-4 grid gap-3 sm:grid-cols-3">
            <MetricTile
              tone="platinum"
              label="Confirmed"
              value={`${zatToTaz(status.confirmed_zatoshis)} TAZ`}
              hint={status.spendable ? "Ready to spend" : "Waiting on confirmations"}
              accent={status.spendable ? "emerald" : "amber"}
            />
            <MetricTile
              tone="platinum"
              label="Pending"
              value={`${zatToTaz(status.pending_zatoshis)} TAZ`}
              hint="In the mempool"
              accent={status.pending_zatoshis > 0 ? "amber" : "default"}
            />
            <MetricTile
              tone="platinum"
              label="Confirmations"
              value={String(status.confirmations)}
              hint="Spendable after 6"
            />
          </div>
          <div className="mt-5 flex flex-wrap gap-2">
            <Button
              variant="outline"
              loading={busy === "faucet"}
              disabled={busy != null}
              onClick={() => void requestFaucet()}
            >
              Request faucet
            </Button>
            <Button
              loading={busy === "spend"}
              disabled={busy != null || !status.spendable}
              onClick={() => setConfirmOpen(true)}
            >
              Spend faucet coin
            </Button>
          </div>
        </FeatureShell>
      ) : null}

      <Modal
        isOpen={confirmOpen && enabled && status != null}
        onClose={() => {
          if (busy !== "spend") setConfirmOpen(false);
        }}
        title="Spend the faucet coin?"
      >
        {status ? (
          <div className="space-y-4 text-sm leading-relaxed text-emerald-50/90">
            <p>
              {zatToTaz(status.confirmed_zatoshis)} TAZ leaves{" "}
              <span className="break-all font-mono text-xs">{status.address}</span> and pays the
              next address of the same test key. The fee comes out of that coin.
            </p>
            <p>
              The public record keeps the amount and both test addresses. This desk does not pay
              the wallet's shielded address, and the coins have no value.
            </p>
            <div className="flex flex-wrap gap-2 pt-1">
              <Button loading={busy === "spend"} disabled={busy != null} onClick={() => void spend()}>
                Confirm spend
              </Button>
              <Button
                variant="outline"
                disabled={busy === "spend"}
                onClick={() => setConfirmOpen(false)}
              >
                Leave it
              </Button>
            </div>
          </div>
        ) : null}
      </Modal>
    </div>
  );
}
