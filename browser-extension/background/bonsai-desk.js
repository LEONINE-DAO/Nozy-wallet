/**
 * Mainnet Bonsai desk for the extension.
 * The signer is the separate nozy-bonsai WASM. This file scans and broadcasts.
 */

import {
  bytesToHex,
  listRawTransactions,
  mainnetInfo,
  submitRawTransaction
} from "./bonsai-grpc.js";

const SPENDABLE_CONFIRMATIONS = 6;

let bonsaiReady;

async function bonsaiWasm() {
  if (!bonsaiReady) {
    bonsaiReady = (async () => {
      const mod = await import("../wasm-bonsai/pkg/nozy_bonsai.js");
      await mod.default();
      return mod;
    })().catch((err) => {
      bonsaiReady = null;
      const message = err instanceof Error ? err.message : String(err);
      throw new Error(
        message.includes("Failed to fetch") || message.includes("nozy_bonsai")
          ? "The Bonsai signer is not built yet. Rebuild the extension WASM."
          : message
      );
    });
  }
  return bonsaiReady;
}

function confirmations(mined, tip) {
  if (!mined || mined > tip) return 0;
  return tip - mined + 1;
}

function zec(zatoshis) {
  return (Number(zatoshis) / 100_000_000).toFixed(8);
}

async function paymentsFor(wasm, phrase, fork) {
  const address = String(wasm.bonsai_address(phrase, fork.nu8Height) || "").trim();
  if (!address.startsWith("tu1")) {
    throw new Error("the Bonsai signer did not return a mainnet tu address");
  }
  let listed;
  try {
    listed = await listRawTransactions(address, fork.scanStart, fork.tip);
  } catch (err) {
    const message = err instanceof Error ? err.message : String(err);
    return {
      address,
      payments: [],
      scanError: `the mainnet server could not list this tu address: ${message}`
    };
  }
  const received = [];
  const spent = new Set();
  for (const item of listed) {
    if (!item.raw?.length) continue;
    const watched = JSON.parse(wasm.bonsai_watch(phrase, fork.nu8Height, bytesToHex(item.raw)));
    for (const input of watched.spent ?? []) {
      if (input?.outpoint) spent.add(String(input.outpoint));
    }
    for (const output of watched.received ?? []) {
      received.push({
        txid: String(output.txid ?? ""),
        zatoshis: Number(output.zatoshis ?? 0),
        confirmations: confirmations(item.height, fork.tip),
        outpoint: String(output.outpoint ?? ""),
        raw: item.raw,
        spent: false
      });
    }
  }
  for (const payment of received) {
    payment.spent = spent.has(payment.outpoint);
  }
  return { address, payments: received, scanError: "" };
}

export async function bonsaiDeskStatus(phrase) {
  const wasm = await bonsaiWasm();
  const fork = await mainnetInfo();
  const seen = await paymentsFor(wasm, phrase, fork);
  const open = seen.payments.filter((payment) => !payment.spent);
  const confirmed = open
    .filter((payment) => payment.confirmations >= SPENDABLE_CONFIRMATIONS)
    .reduce((sum, payment) => sum + payment.zatoshis, 0);
  const pending = open
    .filter((payment) => payment.confirmations < SPENDABLE_CONFIRMATIONS)
    .reduce((sum, payment) => sum + payment.zatoshis, 0);
  const confirmationCount = open.reduce(
    (max, payment) => Math.max(max, payment.confirmations),
    0
  );
  const message = seen.scanError
    ? seen.scanError
    : confirmed > 0
      ? `${zec(confirmed)} ZEC is confirmed on this mainnet Bonsai address.`
      : pending > 0
        ? confirmationCount > 0
          ? `${zec(pending)} ZEC has ${confirmationCount} confirmation(s). It spends after ${SPENDABLE_CONFIRMATIONS}.`
          : `${zec(pending)} ZEC is waiting for confirmations on mainnet.`
        : "No Bonsai coins yet. Send ZEC to this tu address. The amount is public.";
  return {
    enabled: true,
    address: seen.address,
    confirmedZatoshis: confirmed,
    pendingZatoshis: pending,
    confirmations: confirmationCount,
    spendable: confirmed > 0 && !seen.scanError,
    message
  };
}

export async function bonsaiDeskPay(phrase, recipient, amountZatoshis) {
  const payTo = String(recipient ?? "").trim();
  if (!payTo.startsWith("tu1")) {
    throw new Error("Enter a mainnet Bonsai address that starts with tu1.");
  }
  const amount = String(amountZatoshis ?? "").trim();
  if (!/^[1-9]\d*$/.test(amount) && amount !== "0") {
    throw new Error("Enter an amount in zatoshis.");
  }
  const zatoshis = BigInt(amount);
  if (zatoshis <= 0n) throw new Error("Enter an amount in zatoshis.");
  const wasm = await bonsaiWasm();
  const fork = await mainnetInfo();
  const seen = await paymentsFor(wasm, phrase, fork);
  if (seen.scanError) throw new Error(seen.scanError);
  const coin = seen.payments.find(
    (payment) =>
      !payment.spent &&
      payment.confirmations >= SPENDABLE_CONFIRMATIONS &&
      BigInt(payment.zatoshis) > zatoshis
  );
  if (!coin) {
    throw new Error("No confirmed Bonsai coin is large enough for that amount and the fee.");
  }
  const signed = JSON.parse(
    wasm.bonsai_pay(
      phrase,
      fork.nu8Height,
      fork.tip + 1,
      bytesToHex(coin.raw),
      payTo,
      amount
    )
  );
  const raw = String(signed.rawHex ?? "");
  if (!raw) throw new Error("the signed Bonsai transaction was empty");
  await submitRawTransaction(Uint8Array.from(raw.match(/../g).map((byte) => Number.parseInt(byte, 16))));
  return {
    txid: String(signed.txid ?? ""),
    recipient: String(signed.recipient ?? payTo),
    paidZatoshis: Number(signed.paidZatoshis ?? 0),
    feeZatoshis: Number(signed.feeZatoshis ?? 0),
    message: "The mainnet Bonsai payment was broadcast. The amount is public."
  };
}
