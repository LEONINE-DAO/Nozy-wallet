import { describe, expect, it } from "vitest";
import {
  classifyRecipientInput,
  formatCheckingZnsLabel,
  formatUnresolvedZnsLabel,
  formatValidAddressLabel,
  formatValidZnsLabel,
  isLikelyZnsName,
  normalizeZnsNameInput
} from "./zns";

describe("normalizeZnsNameInput", () => {
  it("strips optional .zec and .zcash suffixes", () => {
    expect(normalizeZnsNameInput("nozywallet.zec")).toBe("nozywallet");
    expect(normalizeZnsNameInput("NozyWallet.zcash")).toBe("nozywallet");
    expect(normalizeZnsNameInput("alice")).toBe("alice");
  });
});

describe("isLikelyZnsName", () => {
  it("accepts bare names and optional suffixes", () => {
    expect(isLikelyZnsName("nozywallet")).toBe(true);
    expect(isLikelyZnsName("nozywallet.zec")).toBe(true);
    expect(isLikelyZnsName("nozywallet.zcash")).toBe(true);
  });

  it("rejects incomplete unified and transparent addresses", () => {
    expect(isLikelyZnsName("u1abc")).toBe(false);
    expect(isLikelyZnsName("t1abc")).toBe(false);
    expect(isLikelyZnsName("zs1abc")).toBe(false);
  });
});

describe("classifyRecipientInput", () => {
  const UA = "u1" + "a".repeat(76);

  it("marks empty input", () => {
    expect(classifyRecipientInput("").kind).toBe("empty");
    expect(classifyRecipientInput("   ").kind).toBe("empty");
  });

  it("marks a full unified address as valid", () => {
    const r = classifyRecipientInput(UA);
    expect(r).toEqual({ kind: "valid_address", address: UA });
  });

  it("marks incomplete UA as invalid", () => {
    const r = classifyRecipientInput("u1short");
    expect(r.kind).toBe("invalid");
    if (r.kind === "invalid") {
      expect(r.message).toMatch(/Incomplete or invalid/i);
    }
  });

  it("classifies nozywallet.zec as a likely name", () => {
    const r = classifyRecipientInput("nozywallet.zec");
    expect(r).toEqual({
      kind: "likely_name",
      name: "nozywallet",
      display: "nozywallet.zec"
    });
  });

  it("classifies garbage as invalid", () => {
    const r = classifyRecipientInput("not an address!!!");
    expect(r.kind).toBe("invalid");
  });

  it("accepts a revision 2 unified address", () => {
    const zu = "zu1" + "q".repeat(80);
    const r = classifyRecipientInput(zu, "mainnet");
    expect(r.kind).toBe("valid_address");
    const zutest = "zutest1" + "q".repeat(80);
    const testnet = classifyRecipientInput(zutest, "testnet");
    expect(testnet.kind).toBe("valid_address");
    const wrongNet = classifyRecipientInput(zutest, "mainnet");
    expect(wrongNet.kind).toBe("invalid");
  });

  it("refuses a Sapling recipient", () => {
    const r = classifyRecipientInput("zs1exampleaddress");
    expect(r.kind).toBe("invalid");
    if (r.kind === "invalid") {
      expect(r.message).toMatch(/withdrawal-only/i);
    }
    const testnet = classifyRecipientInput("ztestsaplingexample");
    expect(testnet.kind).toBe("invalid");
  });

  it("rejects testnet UA on mainnet", () => {
    const testUa = "utest1" + "b".repeat(72);
    const r = classifyRecipientInput(testUa, "mainnet");
    expect(r.kind).toBe("invalid");
  });
});

describe("status labels", () => {
  it("uses shared Valid / Valid ZNS / Invalid copy", () => {
    expect(formatValidAddressLabel()).toBe("Valid address");
    expect(formatCheckingZnsLabel()).toBe("Checking Zcash name…");
    expect(formatValidZnsLabel("nozywallet", "u1abcdefghijklmnop")).toBe(
      "Valid ZNS · nozywallet → u1abcdefghijklmn…"
    );
    expect(formatUnresolvedZnsLabel("missing")).toBe(
      "Invalid · No Zcash name registered for “missing”."
    );
  });
});
