/**
 * Unary and streaming gRPC for mainnet lightwalletd.
 * The extension service worker may call this host. Keys are not sent.
 */

export const MAINNET_LWD = "https://rpc.fastz.cash:443";
const SERVICE = "/cash.z.wallet.sdk.rpc.CompactTxStreamer";
const MAINNET_FLOOR = 3543405;
const NU8_BRANCH = 0x42e13092;

function concat(parts) {
  const size = parts.reduce((sum, part) => sum + part.length, 0);
  const out = new Uint8Array(size);
  let offset = 0;
  for (const part of parts) {
    out.set(part, offset);
    offset += part.length;
  }
  return out;
}

function varint(value) {
  let rest = BigInt(value);
  const out = [];
  while (rest >= 128n) {
    out.push(Number((rest & 127n) | 128n));
    rest >>= 7n;
  }
  out.push(Number(rest));
  return Uint8Array.from(out);
}

function key(field, wire) {
  return varint((BigInt(field) << 3n) | BigInt(wire));
}

function bytesField(field, data) {
  const payload = typeof data === "string" ? new TextEncoder().encode(data) : data;
  return concat([key(field, 2), varint(payload.length), payload]);
}

function varintField(field, value) {
  return concat([key(field, 0), varint(value)]);
}

function frame(body) {
  const out = new Uint8Array(5 + body.length);
  const view = new DataView(out.buffer);
  view.setUint32(1, body.length, false);
  out.set(body, 5);
  return out;
}

function readVarint(buf, offset) {
  let value = 0n;
  let shift = 0n;
  let index = offset;
  while (index < buf.length && shift <= 70n) {
    const byte = buf[index++];
    value |= BigInt(byte & 0x7f) << shift;
    if ((byte & 0x80) === 0) return { value, offset: index };
    shift += 7n;
  }
  throw new Error("the lightwalletd reply was cut off");
}

function decodeFields(buf) {
  const fields = new Map();
  let offset = 0;
  while (offset < buf.length) {
    const tag = readVarint(buf, offset);
    offset = tag.offset;
    const field = Number(tag.value >> 3n);
    const wire = Number(tag.value & 7n);
    let value;
    if (wire === 0) {
      const next = readVarint(buf, offset);
      offset = next.offset;
      value = next.value;
    } else if (wire === 2) {
      const len = readVarint(buf, offset);
      offset = len.offset;
      const size = Number(len.value);
      if (offset + size > buf.length) throw new Error("the lightwalletd reply was cut off");
      value = buf.slice(offset, offset + size);
      offset += size;
    } else if (wire === 5) {
      offset += 4;
      continue;
    } else if (wire === 1) {
      offset += 8;
      continue;
    } else {
      throw new Error("the lightwalletd reply used an unknown field");
    }
    const list = fields.get(field) ?? [];
    list.push(value);
    fields.set(field, list);
  }
  return fields;
}

function textField(fields, number) {
  const value = fields.get(number)?.[0];
  return value instanceof Uint8Array ? new TextDecoder().decode(value) : "";
}

function numberField(fields, number) {
  const value = fields.get(number)?.[0];
  return typeof value === "bigint" ? value : 0n;
}

function readFrames(buf) {
  const frames = [];
  let offset = 0;
  while (offset + 5 <= buf.length) {
    const flag = buf[offset];
    const view = new DataView(buf.buffer, buf.byteOffset + offset + 1, 4);
    const length = view.getUint32(0, false);
    offset += 5;
    if (offset + length > buf.length) break;
    const payload = buf.slice(offset, offset + length);
    offset += length;
    if (flag === 0) frames.push(payload);
  }
  return frames;
}

async function grpc(method, body) {
  const response = await fetch(`${MAINNET_LWD}${SERVICE}/${method}`, {
    method: "POST",
    headers: {
      "content-type": "application/grpc",
      te: "trailers"
    },
    body: frame(body),
    cache: "no-store"
  });
  if (!response.ok) {
    throw new Error(`${method} returned HTTP ${response.status}`);
  }
  const grpcStatus = response.headers.get("grpc-status");
  if (grpcStatus && grpcStatus !== "0") {
    const raw = response.headers.get("grpc-message") || "";
    let message = raw;
    try {
      message = decodeURIComponent(raw.replace(/\+/g, " "));
    } catch {
      message = raw;
    }
    throw new Error(message || `${method} failed`);
  }
  const bytes = new Uint8Array(await response.arrayBuffer());
  return readFrames(bytes);
}

export async function mainnetInfo() {
  const frames = await grpc("GetLightdInfo", new Uint8Array());
  if (frames.length === 0) throw new Error("mainnet lightwalletd did not report the chain");
  const fields = decodeFields(frames[0]);
  const chainName = textField(fields, 4);
  const chain = chainName.trim().toLowerCase();
  if (chain !== "main" && chain !== "mainnet") {
    throw new Error("the lightwalletd server is not mainnet");
  }
  const upgradeName = textField(fields, 16);
  const upgradeHeight = numberField(fields, 17);
  const blockHeight = numberField(fields, 7);
  const branch = textField(fields, 6).trim().replace(/^0x/i, "");
  const branchId = branch ? Number.parseInt(branch, 16) : Number.NaN;
  let nu8Height = 0;
  if (upgradeName.trim().toLowerCase() === "nu8" && upgradeHeight > BigInt(MAINNET_FLOOR)) {
    nu8Height = Number(upgradeHeight);
  } else if (branchId === NU8_BRANCH && blockHeight > BigInt(MAINNET_FLOOR)) {
    nu8Height = Number(blockHeight);
  }
  const tip = Number(blockHeight);
  if (!Number.isSafeInteger(tip) || tip <= MAINNET_FLOOR) {
    throw new Error("mainnet lightwalletd did not report the chain tip");
  }
  // The live server reports the NU8 branch at the tip and does not repeat the
  // activation height. The signer only needs a height where NU8 is active.
  // The scan starts at the previous upgrade so earlier tu payments are included.
  if (!Number.isSafeInteger(nu8Height) || nu8Height <= MAINNET_FLOOR) {
    if (branchId !== NU8_BRANCH) {
      throw new Error("mainnet lightwalletd has not listed an NU8 height");
    }
    nu8Height = tip;
  }
  const scanStart = Math.min(nu8Height, MAINNET_FLOOR + 1);
  return { nu8Height, tip, scanStart };
}

function blockId(height) {
  return varintField(1, height);
}

function blockRange(start, end) {
  return concat([bytesField(1, blockId(start)), bytesField(2, blockId(end))]);
}

export async function listRawTransactions(address, startHeight, endHeight) {
  const filter = concat([
    bytesField(1, address),
    bytesField(2, blockRange(startHeight, endHeight))
  ]);
  const frames = await grpc("GetTaddressTxids", filter);
  return frames.map((frameBytes) => {
    const fields = decodeFields(frameBytes);
    const data = fields.get(1)?.[0];
    return {
      raw: data instanceof Uint8Array ? data : new Uint8Array(),
      height: Number(numberField(fields, 2))
    };
  });
}

export async function submitRawTransaction(raw) {
  const frames = await grpc("SendTransaction", bytesField(1, raw));
  if (frames.length === 0) return;
  const fields = decodeFields(frames[0]);
  const code = Number(numberField(fields, 1));
  if (code !== 0) {
    const message = textField(fields, 2);
    throw new Error(message || "mainnet rejected the Bonsai payment");
  }
}

export function bytesToHex(bytes) {
  return [...bytes].map((byte) => byte.toString(16).padStart(2, "0")).join("");
}
