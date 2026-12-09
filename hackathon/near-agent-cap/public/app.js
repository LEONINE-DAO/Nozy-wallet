const requestInput = document.querySelector("#request");
const form = document.querySelector("#ask-form");
const result = document.querySelector("#result");
const humanState = document.querySelector("#human-state");
const nymState = document.querySelector("#nym-state");
const walletDetail = document.querySelector("#wallet-detail");
const unlockForm = document.querySelector("#unlock-form");
const passwordInput = document.querySelector("#wallet-password");
const unlockButton = document.querySelector("#unlock-button");
const lockButton = document.querySelector("#lock-button");
const createWalletButton = document.querySelector("#create-wallet");
const agentCard = document.querySelector("#agent-card");
const agentStatus = document.querySelector("#agent-status");
const agentTee = document.querySelector("#agent-tee");
const shieldCard = document.querySelector("#shield-card");

function setAgent(state, label) {
  if (!agentCard || !agentStatus) return;
  agentCard.dataset.state = state;
  agentStatus.textContent = label;
}

let pending = null;
let walletPassword = "";
let walletUnlocked = false;

refreshDesk();
refreshSetup();
refreshTee();
setInterval(refreshSetup, 8000);

unlockForm.addEventListener("submit", async (event) => {
  event.preventDefault();
  const password = passwordInput.value;
  unlockButton.disabled = true;
  const response = await fetch("/api/wallet/unlock", {
    method: "POST",
    headers: { "content-type": "application/json" },
    body: JSON.stringify({ password }),
  });
  const data = await response.json();
  unlockButton.disabled = false;
  passwordInput.value = "";
  if (!data.ok) {
    walletPassword = "";
    walletUnlocked = false;
    walletDetail.textContent = data.reason || "Could not unlock the human wallet.";
    return;
  }
  walletPassword = password;
  walletUnlocked = true;
  await refreshDesk();
});

createWalletButton.addEventListener("click", async () => {
  const password = passwordInput.value;
  if (!password) return;
  createWalletButton.disabled = true;
  const response = await fetch("/api/wallet/create", {
    method: "POST",
    headers: { "content-type": "application/json" },
    body: JSON.stringify({ password }),
  });
  const data = await response.json();
  createWalletButton.disabled = false;
  passwordInput.value = "";
  if (!data.ok) {
    walletPassword = "";
    walletUnlocked = false;
    walletDetail.textContent = data.reason || "Could not create the wallet.";
    return;
  }
  walletPassword = password;
  walletUnlocked = true;
  await refreshDesk();
  walletDetail.textContent = `${data.walletName || "The new wallet"} is unlocked. Open Nozy and write down its 24 words. Lowo and Wallet 1 are still on this computer.`;
});

lockButton.addEventListener("click", () => {
  walletPassword = "";
  walletUnlocked = false;
  lockButton.hidden = true;
  unlockButton.hidden = false;
  passwordInput.hidden = false;
  humanState.textContent = "Locked";
    walletDetail.textContent = "The human wallet is locked. NEAR stakes still use nozy-agent.near.";
});

async function refreshDesk() {
  const response = await fetch("/api/desk");
  const desk = await response.json();
  if (nymState) nymState.textContent = desk.nym || "Required off-box";
  if (!desk.companion) {
    humanState.textContent = "Companion offline";
    walletDetail.textContent = "Start the Nozy companion on this computer, then unlock the human wallet.";
    return;
  }
  if (!desk.exists) {
    humanState.textContent = "No wallet yet";
    walletDetail.textContent = "Create the shielded wallet in Nozy first. This desk will not invent one.";
    return;
  }
  const balance = desk.balanceZec == null ? "" : ` · ${desk.balanceZec} ZEC`;
  const role = desk.role ? ` · ${desk.role}` : "";
  const walletName = desk.walletName || "Human wallet";
  if (walletUnlocked) {
    humanState.textContent = "Unlocked";
    walletDetail.textContent = `${walletName} is unlocked${role}${balance}. It pays invoices. It does not sign NEAR.`;
    unlockButton.hidden = true;
    passwordInput.hidden = true;
    lockButton.hidden = false;
  } else if (desk.hasPassword === false) {
    humanState.textContent = "No password";
    walletDetail.textContent = `${walletName} has no password on this file. Leave the box blank and press Unlock.`;
    passwordInput.placeholder = "Leave blank";
  } else {
    humanState.textContent = "Locked";
    walletDetail.textContent = `${walletName} is on this computer${role}${balance}. Unlock it with that wallet's password.`;
    passwordInput.placeholder = "Wallet password";
  }
}

document.querySelectorAll("[data-kind]").forEach((button) => {
  button.addEventListener("click", () => {
    const body = {
      kind: button.dataset.kind,
      amount: button.dataset.amount,
      to: button.dataset.to,
      from: button.dataset.from,
      network: button.dataset.network,
      confidentiality: button.dataset.confidentiality,
      memo: "Human pays from the shielded wallet",
    };
    requestInput.value = button.textContent.trim();
    pending = body;
    submit(body, false);
  });
});

form.addEventListener("submit", (event) => {
  event.preventDefault();
  const body = { text: requestInput.value };
  pending = body;
  submit(body, false);
});

async function submit(body, confirmed) {
  setAgent("checking", "Checking");
  const response = await fetch("/api/act", {
    method: "POST",
    headers: { "content-type": "application/json" },
    body: JSON.stringify({
      ...body,
      confirmed,
      password:
        walletUnlocked &&
        (body.kind === "invoice" ||
          body.kind === "api-request" ||
          /invoice|zcash|\bzec\b|api request/i.test(body.text ?? ""))
          ? walletPassword
          : undefined,
    }),
  });
  show(await response.json(), body);
}

function show(data, body) {
  result.className = "result";
  if (data.needsConfirm) setAgent("waiting", "Waiting for confirmation");
  else if (data.ok === false) setAgent("refused", "Refused");
  else if (data.ok) setAgent("allowed", "Proposal ready");
  else setAgent("idle", "Idle");
  const steps = ledgerHtml(stepsFor(data, body));
  if (data.role === "earn" && data.invoice) {
    const zcash = data.invoice.asset === "ZEC";
    result.classList.add("draft");
    result.innerHTML = `
      <p class="result-kicker">Earn</p>
      <h2>${zcash ? "Shielded invoice" : "NEAR invoice"}</h2>
      <p class="quiet">${zcash
        ? "The Zcash agent can be paid on a shielded invoice. It cannot sign this, and the payment does not go through NEAR Intents."
        : "Pay nozy-agent.near in NEAR. This desk has not signed anything."}</p>
      ${facts([
        ["Amount", `${data.invoice.amount} ${data.invoice.asset}`],
        ["Purpose", data.invoice.purpose || data.purpose || ""],
        ["Pay to", data.invoice.payTo || "human Nozy wallet"],
        ["Agent may sign", "No"],
      ].filter((row) => row[1]))}
      ${steps}
    `;
    reveal();
    return;
  }
  if (data.frost) {
    result.classList.add(data.ok ? "allowed" : data.needsConfirm ? "waiting" : "refused");
    const confirm = data.needsConfirm
      ? confirmCard({
          title: "Confirm the shielded spend?",
          rows: [
            ["Amount", data.amount ? `${data.amount} ZEC` : ""],
            ["Threshold", String(data.frost.threshold ?? 2)],
            ["This desk holds a spend share", "No"],
          ],
          confirmLabel: "Confirm",
          note: "A spoken yes is not enough. Two FROST signers still have to authorize it. This desk holds no spend share.",
        })
      : "";
    result.innerHTML = `
      <p class="result-kicker">${data.ok ? "Ready" : "Waiting"}</p>
      <h2>${escapeHtml(data.reason ?? "Shielded FROST spend")}</h2>
      <p class="quiet">${data.broadcast ? "Broadcast was requested." : "Nothing was broadcast."}</p>
      ${facts([
        ["Rail", data.rail || "zcash"],
        ["Threshold", String(data.frost.threshold ?? 2)],
        ["Agent holds a spend share", data.frost.agentHoldsShare ? "Yes" : "No"],
        ["Amount", data.amount ? `${data.amount} ZEC` : ""],
      ].filter((row) => row[1]))}
      ${steps}
      ${confirm}
    `;
    bindConfirm(result, () => submit(pending, true));
    reveal();
    return;
  }
  if (data.invoice) {
    result.classList.add("draft");
    const apiRequest = data.purpose === "api";
    result.innerHTML = `
      <p class="result-kicker">${apiRequest ? "Closed" : "Draft"}</p>
      <h2>${apiRequest ? "Orchard invoice, result closed" : "Shielded invoice, waiting on the human"}</h2>
      <p class="quiet">${escapeHtml(data.invoice.settlement || "")}</p>
      <p class="quiet invoice-watch">${apiRequest ? "API result closed until the Orchard note is confirmed." : "Open. Waiting for a shielded payment."}</p>
      <p class="quiet api-result" ${apiRequest ? "" : "hidden"}></p>
      ${facts([
        ["Amount", `${data.invoice.amount_zec} ZEC`],
        ["Payer", data.invoice.payer],
        ["Payer account", apiRequest ? "None" : ""],
        ["Pool", apiRequest ? "Orchard" : ""],
        ["Agent may sign", "No"],
        ["Payment address", data.invoice.payment_address || "Created when the human pays"],
        ["Invoice", data.invoice.invoice_id || "Draft"],
      ])}
      ${data.invoice.zcash_uri ? `<details><summary>Payment link</summary><pre>${escapeHtml(data.invoice.zcash_uri)}</pre></details>` : ""}
      ${steps}
    `;
    reveal();
    if (data.invoice.invoice_id) watchInvoice(data.invoice.invoice_id);
    return;
  }
  if (data.ok && data.quote) {
    result.classList.add("draft");
    const deposit = data.quote.depositAddress
      ? `Deposit address ${data.quote.depositAddress}. Nothing has been sent from this computer.`
      : "Dry quote. No deposit address was created, and nothing was sent.";
    const confirm = data.quote.dry
      ? confirmCard({
          title: "Get the deposit address?",
          rows: [
            ["Pair", `${data.from || "NEAR"} to ${data.to || "USDC"}`],
            ["Account", data.account || "nozy-agent.near"],
          ],
          confirmLabel: "Get the deposit address",
          note: "This still does not send funds. nozy-agent.near must exist first.",
        })
      : "";
    result.innerHTML = `
      <p class="result-kicker">Quote</p>
      <h2>${escapeHtml(data.from || "NEAR")} to ${escapeHtml(data.to || "USDC")}</h2>
      <p class="quiet">${escapeHtml(deposit)} The quote left on clearnet, not through Nym.</p>
      ${facts([
        ["Out", data.quote.amountOut || "Waiting on solvers"],
        ["In", data.quote.amountIn || body?.amount || ""],
        ["Payee", data.payee || ""],
        ["Purpose", data.purpose || ""],
        ["Account", data.account || "nozy-agent.near"],
        ["Confidentiality", data.confidentiality && data.confidentiality !== "public" ? data.confidentiality : ""],
      ].filter((row) => row[1]))}
      ${steps}
      ${confirm}
    `;
    bindConfirm(result, () => submit({ ...body, live: true }, true));
    reveal();
    return;
  }
  if (data.ok && data.tx) {
    const action = data.tx.actions[0];
    const method = action.params.methodName ?? "Transfer";
    result.classList.add("allowed");
    result.innerHTML = `
      <p class="result-kicker">Allowed</p>
      <h2>Unsigned transaction</h2>
      <p class="quiet">The NEAR agent may sign this with its rNEAR key. This window has not signed it.</p>
      ${facts([
        ["Signer", data.tx.signerId],
        ["Receiver", data.tx.receiverId],
        ["Method", method],
        ["Attached", body?.amount ? `${body.amount} NEAR` : "see deposit"],
        ["Mainnet account", data.mainnetAccount === false ? "nozy-agent.near is not created" : ""],
      ].filter((row) => row[1]))}
      ${steps}
      <details>
        <summary>Transaction details</summary>
        <pre>${escapeHtml(JSON.stringify(data.tx, null, 2))}</pre>
      </details>
    `;
    reveal();
    return;
  }

  result.classList.add(data.needsConfirm ? "waiting" : "refused");
  const spoken = String(body?.text || "");
  const spokenAmount = body?.amount || spoken.match(/(\d+(?:\.\d+)?)/)?.[1] || "";
  const amount = spokenAmount ? `${spokenAmount} NEAR` : "";
  const network = body?.network || (spoken ? (/\btestnet\b/i.test(spoken) ? "testnet" : "mainnet") : "testnet");
  const contract = network === "mainnet" ? "lst.rhealab.near" : "lst.ref-dev.testnet";
  const kind = body?.kind || "";
  const fullExit = kind.endsWith("_all") || /\b(stake|unstake|withdraw)\s+all\b/i.test(spoken);
  const swap = kind === "swap" || (!kind && /\bswap\b/i.test(spoken));
  const stake = kind === "stake" || (!kind && /\bstake\b/i.test(spoken) && !fullExit);
  const confirm = data.needsConfirm
    ? confirmCard({
        title: swap
          ? `Confirm ${spokenAmount || "this"} ${body?.from || "NEAR"}?`
          : fullExit
            ? "Confirm the full exit?"
            : stake && amount
              ? `Confirm stake of ${amount}?`
              : amount
                ? `Confirm ${amount}?`
                : "Confirm this action?",
        rows: swap
          ? [
              ["From", body.from || "NEAR"],
              ["To", body.to || ""],
              ["Cap", "5 NEAR"],
            ]
          : [
              ["Amount", amount],
              ["Action", fullExit ? body.kind : ""],
              ["Contract", contract],
              ["Cap", fullExit ? "" : "5 NEAR"],
            ],
        confirmLabel: "Confirm",
        note: "A spoken yes is not enough. Press Confirm. Nothing is signed on this page.",
      })
    : "";
  result.innerHTML = `
    <p class="result-kicker">${data.needsConfirm ? "Waiting" : "Refused"}</p>
    <h2>${escapeHtml(data.reason ?? "Refused")}</h2>
    <p class="quiet">No transaction was signed.</p>
    ${steps}
    ${confirm}
  `;
  bindConfirm(result, () => submit(pending, true));
  reveal();
}

function stepsFor(data, body) {
  const steps = [{ name: "Request received", ok: true }];
  if (data.needsConfirm && data.frost) {
    steps.push({ name: "Policy evaluated", ok: true, detail: "This desk holds no spend share" });
    steps.push({ name: "Awaiting confirmation", ok: null, detail: data.reason });
    return steps;
  }
  if (data.needsConfirm) {
    steps.push({ name: "Policy evaluated", ok: true });
    steps.push({ name: "Cap check", ok: null, detail: data.reason || "Waiting for confirmation" });
    steps.push({ name: "Awaiting confirmation", ok: null });
    return steps;
  }
  if (data.ok && data.tx) {
    const attached = body?.amount ? `${body.amount} NEAR` : "Within the cap";
    steps.push({ name: "Policy evaluated", ok: true });
    steps.push({ name: "Cap check", ok: true, detail: attached });
    steps.push({ name: "Unsigned proposal built", ok: true });
    steps.push({ name: "Nothing signed", ok: true });
    return steps;
  }
  if (data.ok && data.quote) {
    steps.push({ name: "Policy evaluated", ok: true });
    steps.push({
      name: data.quote.dry ? "Dry quote built" : "Quote returned",
      ok: true,
      detail: data.quote.dry ? "No deposit address" : "Nothing sent from this computer",
    });
    if (data.quote.dry) {
      steps.push({ name: "Deposit address", ok: null, detail: "Needs confirmation. Nothing is sent." });
    }
    return steps;
  }
  if (data.ok && (data.invoice || data.role === "earn")) {
    steps.push({ name: "Policy evaluated", ok: true });
    steps.push({ name: "Agent may sign", ok: true, detail: "No" });
    return steps;
  }
  if (data.ok && data.frost) {
    steps.push({ name: "Policy evaluated", ok: true, detail: "This desk holds no spend share" });
    steps.push({ name: "Broadcast", ok: true, detail: "Not sent" });
    return steps;
  }
  steps.push({ name: "Policy evaluated", ok: false, detail: data.reason || "Refused" });
  steps.push({ name: "Nothing signed", ok: true });
  return steps;
}

function ledgerHtml(items) {
  return `<ol class="ledger">${items.map((step, index) => {
    const state = step.ok === true ? "pass" : step.ok === false ? "fail" : "wait";
    const mark = step.ok === true ? "✓" : step.ok === false ? "✗" : "·";
    const detail = step.detail ? `<span class="ledger-detail">${escapeHtml(step.detail)}</span>` : "";
    return `<li class="${state}"><span class="ledger-n">${index + 1}</span><span><span class="ledger-name">${escapeHtml(step.name)}</span>${detail}</span><span class="ledger-mark">${mark}</span></li>`;
  }).join("")}</ol>`;
}

function confirmCard({ title, rows, confirmLabel, note }) {
  return `
    <div class="confirm-card">
      <p class="label">Confirm</p>
      <h3>${escapeHtml(title)}</h3>
      ${facts(rows.filter((row) => row[1]))}
      <div class="confirm-actions">
        <button type="button" class="confirm-go">${escapeHtml(confirmLabel)}</button>
        <button type="button" class="confirm-stop ghost">Cancel</button>
      </div>
      <p class="quiet">${escapeHtml(note)}</p>
    </div>
  `;
}

function bindConfirm(root, onConfirm) {
  const confirmButton = root.querySelector(".confirm-go");
  if (confirmButton) confirmButton.addEventListener("click", onConfirm);
  const cancelButton = root.querySelector(".confirm-stop");
  if (cancelButton) {
    cancelButton.addEventListener("click", () => {
      pending = null;
      setAgent("idle", "Idle");
      result.className = "result empty";
      result.innerHTML = `
        <p class="result-kicker">Waiting</p>
        <h2>Ask the agent to stake, pay, or draft an invoice.</h2>
        <p class="quiet">The agent proposes. This window does not sign or broadcast.</p>
      `;
    });
  }
}

let watchTimer = null;

function watchInvoice(id) {
  if (watchTimer) clearInterval(watchTimer);
  const tick = async () => {
    const response = await fetch(`/api/invoices/${encodeURIComponent(id)}`);
    const data = await response.json();
    const watch = result.querySelector(".invoice-watch");
    const headline = result.querySelector("h2");
    if (!watch || !headline) return;
    if (!data.ok) {
      watch.textContent = data.reason || "Waiting on the companion.";
      return;
    }
    const invoice = data.invoice;
    const apiResult = result.querySelector(".api-result");
    if (invoice.release) {
      headline.textContent = data.result ? "API result released." : "Paid. One release.";
      watch.textContent = invoice.confirmed_txid
        ? `Confirmed ${invoice.confirmed_txid}`
        : "The companion confirmed this invoice.";
      if (apiResult && data.result) {
        apiResult.hidden = false;
        apiResult.textContent = `Request ${data.result.requestId} is released.`;
      }
      clearInterval(watchTimer);
      watchTimer = null;
      return;
    }
    const waiting = {
      open: "Open. Waiting for a shielded payment.",
      detected: "Payment detected. Waiting for confirmation.",
      expired: "Expired. Nothing was released.",
      cancelled: "Cancelled. Nothing was released.",
    };
    watch.textContent = waiting[invoice.status] || `${invoice.status}. Nothing was released.`;
    if (invoice.status === "expired" || invoice.status === "cancelled") {
      clearInterval(watchTimer);
      watchTimer = null;
    }
  };
  tick();
  watchTimer = setInterval(tick, 5000);
}

const zcashAddress = document.querySelector("#zcash-address");
const copyZcash = document.querySelector("#copy-zcash");
const zcashFacts = document.querySelector("#zcash-facts");
const zcashDestination = document.querySelector("#zcash-destination");
const shieldButton = document.querySelector("#shield-button");
const shieldLive = document.querySelector("#shield-live");
const nearAddress = document.querySelector("#near-address");
const copyNear = document.querySelector("#copy-near");
const nearFacts = document.querySelector("#near-facts");

function shortAddress(value) {
  const text = String(value || "");
  if (text.length <= 22) return text;
  return `${text.slice(0, 12)}…${text.slice(-8)}`;
}

function setAddress(node, copyButton, full, emptyLabel) {
  const address = String(full || "");
  node.textContent = address ? shortAddress(address) : emptyLabel;
  node.title = address;
  node.dataset.full = address;
  if (copyButton) copyButton.disabled = !address;
}

async function copyAddress(button, node) {
  const full = node?.dataset.full || node?.title || node?.textContent || "";
  if (!full) return;
  try {
    await navigator.clipboard.writeText(full);
    const previous = button.textContent;
    button.textContent = "Copied";
    setTimeout(() => { button.textContent = previous; }, 1200);
  } catch {
    button.textContent = "Copy failed";
  }
}

copyZcash.addEventListener("click", () => copyAddress(copyZcash, zcashAddress));
copyNear.addEventListener("click", () => copyAddress(copyNear, nearAddress));
let shieldPoll = null;
let lastSetup = null;
let awaitingConfirm = false;

function factRows(pairs) {
  return pairs
    .filter(([, value]) => value != null && value !== "")
    .map(([name, value]) => `<div><dt>${escapeHtml(name)}</dt><dd>${escapeHtml(value)}</dd></div>`)
    .join("");
}

const teePanel = document.querySelector("#tee-panel");
const teeStatus = document.querySelector("#tee-status");
const teeChecks = document.querySelector("#tee-checks");

function paintTee(data) {
  const connected = Boolean(data.ok);
  const verified = Boolean(data.verified);
  const state = !connected ? "offline" : verified ? "verified" : "unverified";
  const label = !connected ? "Not connected" : verified ? "Verified" : "Unverified";
  if (teePanel) teePanel.dataset.tee = state;
  if (agentTee) {
    agentTee.dataset.tee = state;
    agentTee.textContent = `TEE: ${label}`;
  }
  if (teeStatus) teeStatus.textContent = !connected ? (data.reason || "Not connected") : label.toUpperCase();
  if (!teeChecks) return;
  teeChecks.innerHTML = (data.checks ?? []).map((check) => {
    const detail = check.detail ? `<span>${escapeHtml(check.detail)}</span>` : "";
    return `<li class="${check.ok ? "pass" : "fail"}"><span class="mark">${check.ok ? "✓" : "✗"}</span><span><strong>${escapeHtml(check.name)}</strong>${detail}</span></li>`;
  }).join("");
}

async function refreshTee() {
  try {
    const response = await fetch("/api/tee");
    paintTee(await response.json());
  } catch {
    paintTee({ ok: false, reason: "NEAR AI is not connected on this machine.", checks: [] });
  }
}

async function refreshSetup() {
  const response = await fetch("/api/setup");
  const setup = await response.json();
  lastSetup = setup;
  if (nymState && setup.nym) nymState.textContent = setup.nym;
  const zcash = setup.zcash ?? {};
  setAddress(zcashAddress, copyZcash, zcash.address, "Key file not found");
  zcashFacts.innerHTML = factRows([
    ["Balance", zcash.balanceZec ? `${zcash.balanceZec} ZEC` : ""],
    ["Zebra", zcash.up ? `Up at ${zcash.height}` : "Down"],
    ["Fee", zcash.balanceZec ? `${zcash.feeZec} ZEC` : ""],
  ]);
  const destination = setup.human?.destination;
  if (destination) {
    zcashDestination.textContent = `Notes land at ${shortAddress(destination)}`;
    zcashDestination.title = destination;
  } else {
    zcashDestination.textContent = "Unlock Nozy to show where the note lands.";
    zcashDestination.removeAttribute("title");
  }
  const ready = Boolean(zcash.attached && zcash.up && zcash.balanceZec && zcash.balanceZec !== "0.00000000" && destination);
  const phase = setup.shield?.phase;
  const busy = phase === "reading" || phase === "proving" || phase === "built" || phase === "broadcast";
  shieldButton.disabled = !ready || busy;
  shieldButton.textContent = busy ? "Shielding" : "Shield into Nozy";
  if (setup.shield?.line && !awaitingConfirm) shieldLive.textContent = setup.shield.line;
  if (busy && !shieldPoll) {
    shieldPoll = setInterval(refreshShield, 2000);
  }
  if (!busy && shieldPoll && (phase === "done" || phase === "error" || phase === "idle")) {
    clearInterval(shieldPoll);
    shieldPoll = null;
  }
  const near = setup.near ?? {};
  nearFacts.innerHTML = factRows([
    ["NEAR", near.near || "—"],
    ["rNEAR", near.rnear || "—"],
    ["RHEA", near.rheaToken || "—"],
    ["Stake", near.rhea || "lst.rhealab.near"],
  ]);
}

async function refreshShield() {
  const response = await fetch("/api/shield");
  const data = await response.json();
  if (data.shield?.line) shieldLive.textContent = data.shield.line;
  if (data.shield?.phase === "done" || data.shield?.phase === "error") {
    if (shieldPoll) clearInterval(shieldPoll);
    shieldPoll = null;
    refreshSetup();
  }
}

shieldButton.addEventListener("click", () => {
  if (awaitingConfirm) return;
  awaitingConfirm = true;
  setAgent("waiting", "Waiting for confirmation");
  const amount = lastSetup?.zcash?.balanceZec ?? "";
  const fee = lastSetup?.zcash?.feeZec ?? "0.00150000";
  shieldLive.textContent = `Shield ${amount || "the transparent"} ZEC into the Nozy wallet.`;
  shieldCard.innerHTML = confirmCard({
    title: amount ? `Shield ${amount} ZEC?` : "Shield the transparent coin?",
    rows: [
      ["Amount", amount ? `${amount} ZEC` : ""],
      ["Fee", `${fee} ZEC`],
    ],
    confirmLabel: "Confirm shield",
    note: "The coin stays on the transparent address until this card is pressed.",
  });
  document.querySelector("#shield-card .confirm-go").addEventListener("click", async () => {
    awaitingConfirm = false;
    shieldCard.innerHTML = "";
    shieldButton.disabled = true;
    setAgent("checking", "Checking");
    shieldLive.textContent = "Reading the transparent coin.";
    const response = await fetch("/api/shield", {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({ confirmed: true }),
    });
    const data = await response.json();
    shieldLive.textContent = data.shield?.line || "Shield started.";
    setAgent("allowed", "Shield started");
    if (!shieldPoll) shieldPoll = setInterval(refreshShield, 2000);
  });
  document.querySelector("#shield-card .confirm-stop").addEventListener("click", () => {
    awaitingConfirm = false;
    shieldCard.innerHTML = "";
    setAgent("idle", "Idle");
    shieldLive.textContent = "The shield waits for a confirm card.";
  });
});

function reveal() {
  showView("ask");
  result.scrollIntoView({ block: "nearest", behavior: "smooth" });
}

const walletPlanes = document.querySelector("#wallet-planes");
const views = ["desk", "wallets", "ask", "privacy", "shield"];

function showView(name) {
  const view = views.includes(name) ? name : "desk";
  document.querySelectorAll(".view").forEach((panel) => {
    const on = panel.dataset.view === view;
    panel.hidden = !on;
    panel.classList.toggle("is-on", on);
  });
  document.querySelectorAll(".rail button").forEach((button) => {
    if (button.dataset.view === view) button.setAttribute("aria-current", "page");
    else button.removeAttribute("aria-current");
  });
  const slot = document.querySelector(view === "wallets" ? "#slot-wallets" : "#slot-desk");
  if (walletPlanes && slot && (view === "desk" || view === "wallets")) {
    slot.append(walletPlanes);
    walletPlanes.classList.toggle("deep", view === "desk");
  }
  if (location.hash !== `#${view}`) history.replaceState(null, "", `#${view}`);
}

document.querySelectorAll(".rail button").forEach((button) => {
  button.addEventListener("click", () => showView(button.dataset.view));
});
window.addEventListener("hashchange", () => showView(location.hash.slice(1)));
showView(location.hash.slice(1) || "desk");

function facts(rows) {
  const items = rows
    .map(([name, value]) => `<div><dt>${escapeHtml(name)}</dt><dd>${escapeHtml(value)}</dd></div>`)
    .join("");
  return `<dl class="facts">${items}</dl>`;
}

function escapeHtml(value) {
  return String(value)
    .replaceAll("&", "&amp;")
    .replaceAll("<", "&lt;")
    .replaceAll(">", "&gt;")
    .replaceAll('"', "&quot;");
}
