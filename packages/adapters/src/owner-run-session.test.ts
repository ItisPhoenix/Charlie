import { generateKeyPairSync } from "node:crypto";
import { describe, expect, it } from "vitest";
import {
  createOwnerRunSessionProof,
  OWNER_SESSION_KEYS_ENV,
  OWNER_SESSION_PROOF_ENV,
  verifiedOwnerRunContext,
} from "./owner-run-session.js";
import { assertProductionBypassDisabled, ownerRunOrigin } from "./owner-cli-safety.js";

const OWNER = "user-owner-1";
const SPACE = "space-1";
const NONCE = "session-nonce-abcdef123456";

function sessionEnv(now = Math.floor(Date.now() / 1000)) {
  const { privateKey, publicKey } = generateKeyPairSync("ed25519");
  const keyId = publicKey.export({ type: "spki", format: "der" }).toString("base64url").slice(0, 16);
  const publicKeyB64 = publicKey.export({ type: "spki", format: "der" }).toString("base64url");
  const proof = createOwnerRunSessionProof({
    owner: OWNER,
    spaceId: SPACE,
    nonce: NONCE,
    privatePem: privateKey.export({ type: "pkcs8", format: "pem" }).toString(),
    keyId,
    now,
  });
  return {
    [OWNER_SESSION_PROOF_ENV]: proof,
    [OWNER_SESSION_KEYS_ENV]: JSON.stringify({
      [keyId]: { publicKey: publicKeyB64, issuer: "ubuntu-owner-session" },
    }),
  };
}

describe("owner identity from signed session", () => {
  it("never derives owner origin from env values alone", () => {
    expect(ownerRunOrigin(OWNER, SPACE, {
      CHARLIE_AUTHENTICATED_OWNER_PRINCIPAL: OWNER,
      CHARLIE_AUTHENTICATED_SPACE_ID: SPACE,
    })).toBe("agent");
  });

  it("accepts a valid signed session matching the requested scope", () => {
    const env = sessionEnv();
    expect(verifiedOwnerRunContext(env)?.nonce).toBe(NONCE);
    expect(ownerRunOrigin(OWNER, SPACE, env)).toBe("owner");
  });

  it("rejects scope mismatch, tampering and expiry", () => {
    const env = sessionEnv();
    expect(ownerRunOrigin("attacker", SPACE, env)).toBe("agent");
    expect(ownerRunOrigin(OWNER, "other-space", env)).toBe("agent");
    const tampered = env[OWNER_SESSION_PROOF_ENV]!.slice(0, -4) + "AAAA";
    expect(ownerRunOrigin(OWNER, SPACE, { ...env, [OWNER_SESSION_PROOF_ENV]: tampered })).toBe("agent");
    const now = Math.floor(Date.now() / 1000);
    expect(ownerRunOrigin(OWNER, SPACE, sessionEnv(now - 400), now)).toBe("agent");
  });

  it("forbids an agent-originated administrative bypass", () => {
    expect(() => assertProductionBypassDisabled(
      ["node", "owner-authority.ts", "grant", "--allow-unverified-owner"],
      { NODE_ENV: "development" },
      "agent",
    )).toThrow(/non-owner-originated/);
    expect(() => assertProductionBypassDisabled(
      ["node", "owner-authority.ts", "grant", "--allow-unverified-owner"],
      { NODE_ENV: "development" },
      "owner",
    )).not.toThrow();
  });
});
