import { spawnSync } from "node:child_process";
import { generateKeyPairSync } from "node:crypto";
import { mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { describe, expect, it } from "vitest";
import type { RevocationEventInput } from "./global-revocation-protocol.js";
import { signDirective } from "./global-revocation-protocol.js";

const gatewayRoot = resolve("infra/windows-gateway");
const verifier = join(gatewayRoot, "tests", "interop_verify_directive.py");
const python = process.env.ORDER3_PYTHON ?? "python3";

describe("cross-language Ed25519 revocation interoperability", () => {
  it("accepts the real TypeScript envelope in the real Python verifier", () => {
    const dependencyCheck = spawnSync(python, ["-c", "import cryptography"], { encoding: "utf8" });
    // Without a Python cryptography module there is nothing to verify. Set
    // ORDER3_PYTHON to a Python installation that has cryptography available.
    if (dependencyCheck.status !== 0) return;

    const { privateKey, publicKey } = generateKeyPairSync("ed25519");
    const privateKeyPem = privateKey.export({ type: "pkcs8", format: "pem" }).toString();
    const publicKeyBase64Url = publicKey.export({ type: "spki", format: "der" }).toString("base64url");
    const wrongPublicKey = generateKeyPairSync("ed25519").publicKey
      .export({ type: "spki", format: "der" }).toString("base64url");
    const now = 2000;
    const event: RevocationEventInput = {
      id: "rv-interop-abcdef123456",
      eventId: "rv-interop-abcdef123456",
      authorityId: "cc-interop-abcdef12",
      activationTxn: "txn-interop-abcdef",
      userId: "owner-interop-1",
      spaceId: "space-interop-1",
      deviceId: "device-interop-1",
      pairingId: "pairing-interop-1",
      scopes: ["computer:control"],
      origin: "ubuntu",
      nonce: "nonce-interop-abcdef1234",
      issuedAt: now,
      expiresAt: now + 300,
    };
    const envelope = signDirective(event, privateKeyPem);
    const dir = mkdtempSync(join(tmpdir(), "rev-interop-"));
    try {
      const payloadPath = join(dir, "payload.json");
      writeFileSync(payloadPath, JSON.stringify({
        envelope,
        publicKey: publicKeyBase64Url,
        wrongPublicKey,
        expected: {
          id: event.id, eventId: event.id, authorityId: event.authorityId,
          activationTxn: event.activationTxn, userId: event.userId, spaceId: event.spaceId,
          deviceId: event.deviceId, pairingId: event.pairingId, origin: event.origin,
          scopes: event.scopes, nonce: event.nonce,
        },
        now,
        expiredNow: now + 301,
      }));
      const result = spawnSync(python, [verifier, payloadPath], {
        encoding: "utf8",
        env: { ...process.env, PYTHONPATH: `${gatewayRoot}${process.env.PYTHONPATH ? `:${process.env.PYTHONPATH}` : ""}` },
      });
      expect(result.status).toBe(0);
      const results = JSON.parse(result.stdout.trim().split(/\r?\n/).at(-1) ?? "{}");
      expect(results).toEqual({
        valid: true,
        modifiedPayload: true,
        wrongKey: true,
        expired: true,
        identityMismatch: true,
      });
    } finally {
      rmSync(dir, { recursive: true, force: true });
    }
  });
});
