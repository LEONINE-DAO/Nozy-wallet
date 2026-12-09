export type SendRunPhase = "building" | "broadcasting" | "pending" | "confirmed";

const COPY: Record<SendRunPhase, { title: string; why: string }> = {
  building: {
    title: "Building the proof",
    why: "The shielded proof is being built on this device. Zebrad is matching your note to the chain tip before anything is sent."
  },
  broadcasting: {
    title: "Submitting",
    why: "The proof is ready. Zebrad is taking the transaction onto the network."
  },
  pending: {
    title: "Pending",
    why: "Zebrad has the transaction. It stays pending until a miner includes it in the next block. That is usually about a minute."
  },
  confirmed: {
    title: "Mined",
    why: "The transaction is in a block. Zebrad can stop running."
  }
};

export function ZebradRun({
  phase,
  detail,
  txid
}: {
  phase: SendRunPhase;
  detail?: string | null;
  txid?: string | null;
}) {
  const copy = COPY[phase];
  const running = phase !== "confirmed";
  return (
    <div className={`nw-zebrad${running ? "" : " nw-zebrad--stand"}`} role="status" aria-live="polite">
      <div className="nw-zebrad__stage">
        <div className="nw-zebrad__runner" aria-hidden="true">
          <svg viewBox="0 0 96 56" className="nw-zebrad__svg">
            <ellipse cx="58" cy="28" rx="22" ry="12" fill="#f4f4f5" />
            <rect x="44" y="18" width="4" height="20" fill="#18181b" />
            <rect x="52" y="18" width="4" height="20" fill="#18181b" />
            <rect x="60" y="18" width="4" height="20" fill="#18181b" />
            <rect x="68" y="18" width="3" height="18" fill="#18181b" />
            <path d="M36 26c-8 0-14 4-16 8 6 1 12-2 16-6z" fill="#f4f4f5" />
            <circle cx="22" cy="30" r="7" fill="#f4f4f5" />
            <rect x="16" y="26" width="3" height="8" fill="#18181b" />
            <circle cx="19" cy="29" r="1" fill="#18181b" />
            <path d="M14 24c2-6 8-8 12-6" fill="none" stroke="#18181b" strokeWidth="2" />
            <path className="nw-zebrad__leg nw-zebrad__leg--a" d="M48 36 v14" />
            <path className="nw-zebrad__leg nw-zebrad__leg--b" d="M58 36 v14" />
            <path className="nw-zebrad__leg nw-zebrad__leg--c" d="M66 36 v14" />
            <path className="nw-zebrad__leg nw-zebrad__leg--d" d="M74 36 v12" />
            <path d="M78 24c6 2 10 6 10 6" fill="none" stroke="#18181b" strokeWidth="2" />
          </svg>
        </div>
        <div className="nw-zebrad__ground" />
      </div>
      <p className="nw-zebrad__title">{copy.title}</p>
      <p className="nw-zebrad__why">{detail || copy.why}</p>
      {txid ? <p className="nw-zebrad__txid">{txid}</p> : null}
    </div>
  );
}
