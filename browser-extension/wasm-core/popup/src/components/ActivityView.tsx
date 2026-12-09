import { useState } from "react";
import type { TxStateEntry } from "../lib/extensionApi";
import {
  Button,
  Card,
  CopyButton,
  EmptyState,
  Hint,
  PageHeader,
  Pill,
  Screen,
  SectionTitle,
  StatRow
} from "./ui";

function zecFromZats(zats: number): string {
  return (zats / 1e8).toFixed(8);
}

function whenLabel(tx: TxStateEntry): string {
  if (tx.direction === "received") {
    return tx.blockHeight ? `Block ${tx.blockHeight.toLocaleString()}` : "Received";
  }
  if (tx.createdAt > 1_000_000_000_000) return new Date(tx.createdAt).toLocaleString();
  return tx.blockHeight ? `Block ${tx.blockHeight.toLocaleString()}` : "";
}

function toneFor(tx: TxStateEntry): "success" | "danger" | "neutral" {
  if (tx.state === "confirmed" || tx.direction === "received") return "success";
  if (tx.state === "failed" || tx.state === "expired") return "danger";
  return "neutral";
}

function TxButton({
  tx,
  selected,
  onSelect
}: {
  tx: TxStateEntry;
  selected: boolean;
  onSelect: () => void;
}) {
  return (
    <button
      type="button"
      className="w-full rounded-xl p-2.5 text-left"
      style={{
        background: selected ? "var(--nw-platinum-soft)" : "var(--nw-surface-alt)",
        border: selected ? "1px solid var(--nw-platinum)" : "1px solid transparent"
      }}
      onClick={onSelect}
    >
      <div className="flex items-center justify-between gap-2">
        <Pill tone={toneFor(tx)}>{tx.direction === "received" ? "received" : tx.state}</Pill>
        <span className="text-[12px] font-semibold tabular-nums">
          {zecFromZats(tx.amount)} ZEC
        </span>
      </div>
      <p className="mt-1 text-[11px]" style={{ color: "var(--nw-faint)" }}>
        {whenLabel(tx)}
        {typeof tx.fee === "number" ? ` · fee ${zecFromZats(tx.fee)} ZEC` : ""}
      </p>
    </button>
  );
}

function TxDetail({
  tx,
  onRetry,
  onSpeedUp
}: {
  tx: TxStateEntry;
  onRetry: (id: string) => Promise<void>;
  onSpeedUp: (id: string) => Promise<void>;
}) {
  return (
    <Card tone="accent" className="space-y-1.5">
      <SectionTitle>Transaction details</SectionTitle>
      <StatRow label="Direction" value={tx.direction === "received" ? "Received" : "Sent"} />
      <StatRow label="Status" value={tx.direction === "received" ? "confirmed" : tx.state} />
      <StatRow label="Amount" value={`${zecFromZats(tx.amount)} ZEC`} />
      <StatRow
        label="Fee"
        value={typeof tx.fee === "number" ? `${zecFromZats(tx.fee)} ZEC` : "Not recorded"}
      />
      {tx.blockHeight ? <StatRow label="Block" value={tx.blockHeight.toLocaleString()} /> : null}
      <StatRow label="When" value={whenLabel(tx) || "—"} />
      {tx.memo ? <StatRow label="Memo" value={tx.memo} /> : null}
      {tx.recipientAddress ? <StatRow label="Address" value={tx.recipientAddress} /> : null}
      {tx.txid ? (
        <div className="flex items-center justify-between gap-2 pt-1">
          <p className="nw-mono truncate text-[10px]" style={{ color: "var(--nw-faint)" }}>
            {tx.txid}
          </p>
          <CopyButton value={tx.txid} label="Copy txid" />
        </div>
      ) : (
        <Hint>No txid yet.</Hint>
      )}
      {tx.error ? <Hint style={{ color: "var(--nw-danger)" }}>{tx.error}</Hint> : null}
      {tx.state === "failed" && (
        <Button size="sm" onClick={() => void onRetry(tx.id)}>
          Retry broadcast
        </Button>
      )}
      {tx.state === "expired" && (
        <Button size="sm" onClick={() => void onSpeedUp(tx.id)}>
          Speed up
        </Button>
      )}
    </Card>
  );
}

export function ActivityView({
  txs,
  onRetry,
  onSpeedUp,
  pageMode = false
}: {
  txs: TxStateEntry[];
  onRetry: (id: string) => Promise<void>;
  onSpeedUp: (id: string) => Promise<void>;
  pageMode?: boolean;
}) {
  const [selectedId, setSelectedId] = useState<string | null>(null);
  const selected = txs.find((tx) => tx.id === selectedId) ?? null;
  const received = txs.filter((tx) => tx.direction === "received");
  const sent = txs.filter((tx) => tx.direction !== "received").slice().reverse();

  return (
    <Screen className={pageMode ? "max-w-5xl px-6 pt-5" : undefined}>
      <PageHeader
        title="Activity"
        description="Full history of sends and notes found while syncing."
      />
      {selected ? <TxDetail tx={selected} onRetry={onRetry} onSpeedUp={onSpeedUp} /> : null}
      <Card className="space-y-2">
        <SectionTitle>Sent ({sent.length})</SectionTitle>
        {sent.length === 0 && <EmptyState>No sent transactions yet.</EmptyState>}
        {sent.map((tx) => (
          <TxButton
            key={tx.id}
            tx={tx}
            selected={tx.id === selectedId}
            onSelect={() => setSelectedId(tx.id)}
          />
        ))}
      </Card>
      <Card className="space-y-2">
        <SectionTitle>Received ({received.length})</SectionTitle>
        {received.length === 0 && <EmptyState>No received notes yet.</EmptyState>}
        {received.map((tx) => (
          <TxButton
            key={tx.id}
            tx={tx}
            selected={tx.id === selectedId}
            onSelect={() => setSelectedId(tx.id)}
          />
        ))}
      </Card>
    </Screen>
  );
}
