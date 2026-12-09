import { useEffect, useState } from "react";

const STATUS_URL = `${import.meta.env.BASE_URL}api/node-status`;

type NodeStatusBody = {
  updated_at?: string;
  zebra?: { ok?: boolean; syncing?: boolean; blocks?: number; chain?: string };
  lightwalletd?: { ok?: boolean; height?: number };
  api?: { ok?: boolean };
  containers?: Record<string, string>;
};

type Load =
  | { state: "loading" }
  | { state: "error"; message: string }
  | { state: "ready"; body: NodeStatusBody };

function formatBlocks(n: number | undefined): string {
  if (typeof n !== "number" || !Number.isFinite(n)) return "—";
  return Math.floor(n).toLocaleString("en-US");
}

function formatUpdated(iso: string | undefined): string {
  if (!iso) return "Waiting for a fresh reading";
  const date = new Date(iso);
  if (Number.isNaN(date.getTime())) return iso;
  return new Intl.DateTimeFormat("en-GB", {
    day: "numeric",
    month: "short",
    year: "numeric",
    hour: "2-digit",
    minute: "2-digit",
    timeZone: "UTC",
    timeZoneName: "short",
  }).format(date);
}

function serviceTone(ok: boolean | undefined, syncing?: boolean): {
  label: string;
  className: string;
} {
  if (ok && syncing) {
    return {
      label: "Syncing",
      className: "text-[#c8ccd4] border-[#c8ccd4]/30 bg-[#c8ccd4]/10",
    };
  }
  if (ok) {
    return {
      label: "Online",
      className: "text-emerald-300 border-emerald-500/30 bg-emerald-500/10",
    };
  }
  return {
    label: "Offline",
    className: "text-red-300 border-red-500/30 bg-red-500/10",
  };
}

function uptimeLine(raw: string | undefined): string {
  if (!raw) return "No process report";
  const healthy = /healthy/i.test(raw);
  const up = raw.replace(/\(healthy\)/i, "").trim();
  return healthy ? `${up} · healthy` : up;
}

export default function NodeStatus() {
  const [load, setLoad] = useState<Load>({ state: "loading" });

  useEffect(() => {
    let cancelled = false;

    async function pull() {
      try {
        const resp = await fetch(STATUS_URL, { cache: "no-store" });
        if (!resp.ok) throw new Error(`Status HTTP ${resp.status}`);
        const body = (await resp.json()) as NodeStatusBody;
        if (!cancelled) setLoad({ state: "ready", body });
      } catch (err) {
        if (!cancelled) {
          setLoad({
            state: "error",
            message: err instanceof Error ? err.message : "Could not read the node",
          });
        }
      }
    }

    void pull();
    const id = window.setInterval(() => void pull(), 60_000);
    return () => {
      cancelled = true;
      window.clearInterval(id);
    };
  }, []);

  const body = load.state === "ready" ? load.body : null;
  const zebra = body?.zebra;
  const lwd = body?.lightwalletd;
  const online = Boolean(zebra?.ok && lwd?.ok && !zebra?.syncing);
  const syncing = Boolean(zebra?.syncing && zebra?.ok);
  const headline = load.state === "loading" ? "Checking" : load.state === "error" ? "Unreachable" : syncing ? "Syncing" : online ? "Online" : "Offline";
  const height = lwd?.height ?? zebra?.blocks;
  const zebraTone = serviceTone(zebra?.ok, zebra?.syncing);
  const lwdTone = serviceTone(lwd?.ok);
  const apiTone = serviceTone(body?.api?.ok);

  return (
    <section className="relative mx-auto max-w-6xl px-6 pb-24 pt-32">
      <p className="mb-4 text-sm font-medium uppercase tracking-[0.22em] text-[#c8ccd4]">
        Public node
      </p>
      <h1 className="font-display text-[clamp(3.5rem,10vw,7rem)] font-extrabold leading-none tracking-tight text-[#f5f0e6]">
        {headline}
      </h1>
      <p className="mt-6 max-w-xl text-lg leading-relaxed text-[#a39a88]">
        Compact sync for NozyWallet. Your keys stay on your device. This page reads the
        public node. It does not show balances or addresses.
      </p>

      <div className="mt-12 border-t border-[rgba(245,240,230,0.12)] pt-10">
        <p className="font-display text-[clamp(2.5rem,6vw,4.5rem)] font-bold leading-none text-[#f5f0e6]">
          {load.state === "ready" ? formatBlocks(height) : "—"}
        </p>
        <p className="mt-3 text-lg text-[#a39a88]">
          {zebra?.chain === "main" ? "Mainnet blocks" : "Blocks served"}
          {zebra?.chain && zebra.chain !== "main" ? ` · ${zebra.chain}` : ""}
        </p>
        <p className="mt-2 text-sm text-[#a39a88]">{formatUpdated(body?.updated_at)}</p>
      </div>

      {load.state === "error" ? (
        <p className="mt-8 max-w-xl text-[#f5f0e6]">
          {load.message}. The machine feed is still at{" "}
          <a className="text-[#c8ccd4] underline" href="https://nozywallet.org/status.json">
            nozywallet.org/status.json
          </a>
          .
        </p>
      ) : null}

      <div className="mt-14 grid gap-4 md:grid-cols-3">
        <article className="nw-panel p-6">
          <div className="flex items-center justify-between gap-3">
            <h2 className="font-display text-2xl font-bold text-[#f5f0e6]">Chain node</h2>
            <span className={`rounded-full border px-3 py-1 text-xs font-semibold ${zebraTone.className}`}>
              {load.state === "ready" ? zebraTone.label : "—"}
            </span>
          </div>
          <p className="mt-6 font-display text-3xl font-bold text-[#f5f0e6]">
            {load.state === "ready" ? formatBlocks(zebra?.blocks) : "—"}
          </p>
          <p className="mt-2 text-[#a39a88]">
            {syncing ? "Still catching up to the network." : "Zebrad on the public host."}
          </p>
          <p className="mt-6 text-sm text-[#a39a88]">
            {uptimeLine(body?.containers?.["nozy-node-zebra-1"])}
          </p>
        </article>

        <article className="nw-panel p-6">
          <div className="flex items-center justify-between gap-3">
            <h2 className="font-display text-2xl font-bold text-[#f5f0e6]">Compact sync</h2>
            <span className={`rounded-full border px-3 py-1 text-xs font-semibold ${lwdTone.className}`}>
              {load.state === "ready" ? lwdTone.label : "—"}
            </span>
          </div>
          <p className="mt-6 font-display text-3xl font-bold text-[#f5f0e6]">
            {load.state === "ready" ? formatBlocks(lwd?.height) : "—"}
          </p>
          <p className="mt-2 break-all text-[#a39a88]">lwd.nozywallet.org</p>
          <p className="mt-6 text-sm text-[#a39a88]">
            {uptimeLine(body?.containers?.["nozy-node-lightwalletd-1"])}
          </p>
        </article>

        <article className="nw-panel p-6">
          <div className="flex items-center justify-between gap-3">
            <h2 className="font-display text-2xl font-bold text-[#f5f0e6]">Operator API</h2>
            <span className={`rounded-full border px-3 py-1 text-xs font-semibold ${apiTone.className}`}>
              {load.state === "ready" ? apiTone.label : "—"}
            </span>
          </div>
          <p className="mt-6 text-lg leading-relaxed text-[#a39a88]">
            One operator wallet on api.nozywallet.org. Store wallets do not use it.
          </p>
        </article>
      </div>

      <p className="mt-10 text-sm text-[#a39a88]">
        Wallets and the extension still read{" "}
        <a className="text-[#c8ccd4] underline" href="https://nozywallet.org/status.json">
          status.json
        </a>
        . That file stays JSON on purpose.
      </p>
    </section>
  );
}
