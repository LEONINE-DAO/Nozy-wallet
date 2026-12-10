import { useCallback, useEffect, useState } from "react";
import toast from "react-hot-toast";
import { walletApi } from "../lib/api";
import type { TestnetTransparentStatus } from "../lib/types";
import { Button } from "./Button";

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

export function Nu8TransparentCard() {
  const [status, setStatus] = useState<TestnetTransparentStatus | null>(null);
  const [busy, setBusy] = useState<"faucet" | "shield" | null>(null);

  const refresh = useCallback(async () => {
    try {
      const res = await walletApi.getTestnetTransparentStatus();
      setStatus(res.data.enabled ? res.data : null);
    } catch {
      setStatus(null);
    }
  }, []);

  useEffect(() => {
    void refresh();
    const timer = window.setInterval(() => {
      void refresh();
    }, 15000);
    return () => window.clearInterval(timer);
  }, [refresh]);

  if (!status?.enabled) return null;

  const requestFaucet = async () => {
    setBusy("faucet");
    try {
      const res = await walletApi.requestTestnetFaucet();
      toast.success(res.data.message);
      await refresh();
    } catch (error) {
      const message = invokeError(error, "Faucet request failed");
      toast.error(message);
    } finally {
      setBusy(null);
    }
  };

  const shield = async () => {
    setBusy("shield");
    try {
      const res = await walletApi.shieldTestnetTransparent();
      toast.success(res.data.message);
      await refresh();
    } catch (error) {
      const message = invokeError(error, "Shield failed");
      toast.error(message);
    } finally {
      setBusy(null);
    }
  };

  return (
    <div className="mt-4 rounded-2xl border border-amber-400/40 bg-amber-500/10 px-4 py-3 text-sm text-amber-50/95">
      <p className="font-semibold">NU8 faucet</p>
      <p className="mt-1 leading-relaxed text-amber-100/80">{status.message}</p>
      <p className="mt-2 break-all font-mono text-xs text-amber-100/70">{status.address}</p>
      <p className="mt-2 text-xs text-amber-100/70">
        Confirmed {zatToTaz(status.confirmed_zatoshis)} TAZ
        {status.confirmations > 0 ? ` · ${status.confirmations} confirmation(s)` : ""}
        {status.pending_zatoshis > 0
          ? ` · pending ${zatToTaz(status.pending_zatoshis)} TAZ`
          : ""}
      </p>
      <div className="mt-3 flex flex-wrap gap-2">
        <Button
          variant="outline"
          size="sm"
          loading={busy === "faucet"}
          disabled={busy != null}
          onClick={() => void requestFaucet()}
        >
          Request faucet
        </Button>
        <Button
          size="sm"
          loading={busy === "shield"}
          disabled={busy != null || !status.spendable}
          onClick={() => void shield()}
        >
          Shield into wallet
        </Button>
      </div>
    </div>
  );
}
