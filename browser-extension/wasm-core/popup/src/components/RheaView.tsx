import { useCallback, useEffect, useState } from "react";
import { Button, Card, Hint, StatRow } from "./ui";

const ACCOUNT = "nozy-agent.near";
const CONTRACT = "lst.rhealab.near";
const TOKEN = "token.rhealab.near";
const MARKET = "https://app.rhea.finance/#near|token.rhealab.near";
const RPC = "https://rpc.mainnet.fastnear.com";

type RheaStatus = {
  near: string;
  rnear: string;
  rhea: string;
};

function formatUnits(raw: string, decimals: number, places = 4): string {
  const value = BigInt(raw || "0");
  const scale = 10n ** BigInt(decimals);
  const whole = value / scale;
  const frac = (value % scale).toString().padStart(decimals, "0").slice(0, places);
  return `${whole.toString()}.${frac}`;
}

async function nearQuery(params: Record<string, unknown>): Promise<unknown> {
  const response = await fetch(RPC, {
    method: "POST",
    headers: { "content-type": "application/json" },
    body: JSON.stringify({ jsonrpc: "2.0", id: "1", method: "query", params })
  });
  const json = (await response.json()) as { result?: unknown; error?: { message?: string } };
  if (!response.ok || json.error) {
    throw new Error(json.error?.message || "NEAR RPC did not answer");
  }
  return json.result;
}

async function tokenBalance(contract: string): Promise<string> {
  const args = btoa(JSON.stringify({ account_id: ACCOUNT }));
  const call = (await nearQuery({
    request_type: "call_function",
    finality: "final",
    account_id: contract,
    method_name: "ft_balance_of",
    args_base64: args
  })) as { result?: number[] };
  const bytes = call.result ?? [];
  return new TextDecoder().decode(new Uint8Array(bytes)).replaceAll('"', "");
}

async function loadRhea(): Promise<RheaStatus> {
  const account = (await nearQuery({
    request_type: "view_account",
    finality: "final",
    account_id: ACCOUNT
  })) as { amount?: string };
  const [rnear, rhea] = await Promise.all([
    tokenBalance(CONTRACT),
    tokenBalance(TOKEN)
  ]);
  return {
    near: formatUnits(account.amount ?? "0", 24),
    rnear: formatUnits(rnear || "0", 24),
    rhea: formatUnits(rhea || "0", 18)
  };
}

export function RheaView() {
  const [status, setStatus] = useState<RheaStatus | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [loading, setLoading] = useState(true);

  const refresh = useCallback(async () => {
    setLoading(true);
    setError(null);
    try {
      setStatus(await loadRhea());
    } catch (err) {
      setError(err instanceof Error ? err.message : "Could not read Rhea");
    } finally {
      setLoading(false);
    }
  }, []);

  useEffect(() => {
    void refresh();
  }, [refresh]);

  return (
    <div className="space-y-3 p-4">
      <Card>
        <p className="text-xs font-semibold" style={{ color: "var(--nw-faint)" }}>
          Rhea Finance · mainnet
        </p>
        <h2 className="mt-1 text-lg font-semibold">rNEAR</h2>
        <p className="mt-1 text-sm" style={{ color: "var(--nw-muted)" }}>
          Liquid stake for {ACCOUNT}. The Zcash seed does not sign these calls.
        </p>
        <div className="mt-3 space-y-2">
          <StatRow label="NEAR" value={loading ? "Reading…" : status?.near ?? "—"} />
          <StatRow label="rNEAR" value={loading ? "Reading…" : status?.rnear ?? "—"} />
          <StatRow label="RHEA" value={loading ? "Reading…" : status?.rhea ?? "—"} />
          <StatRow label="Stake" value={CONTRACT} />
        </div>
        <p className="mt-3 text-sm">
          <a href={MARKET} target="_blank" rel="noopener noreferrer" style={{ color: "var(--nw-text)" }}>
            RHEA market
          </a>
        </p>
        {error ? (
          <p className="mt-3 text-xs" style={{ color: "var(--nw-danger, #f0a8a0)" }}>
            {error}
          </p>
        ) : null}
        <div className="mt-3">
          <Button size="sm" onClick={() => void refresh()} disabled={loading}>
            Refresh
          </Button>
        </div>
      </Card>
      <Hint>
        The Rhea key on this computer can stake, unstake, and withdraw on {CONTRACT}. A RHEA swap
        stays an unsigned quote on the agent desk.
      </Hint>
    </div>
  );
}
