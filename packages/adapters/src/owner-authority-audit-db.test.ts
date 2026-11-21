import { mkdtempSync, readFileSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { describe, expect, it } from "vitest";
import { DatabaseAuthorityAudit } from "./owner-authority-audit-db.js";

class FileBackedAuditDb {
  private rows: Record<string, unknown>[];

  constructor(private readonly file: string) {
    this.rows = [];
    if (existsSyncLocal(file)) {
      this.rows = JSON.parse(readFileSync(file, "utf8")) as Record<string, unknown>[];
    }
  }

  readonly auditEvent = {
    create: async ({ data }: { data: Record<string, unknown> }) => {
      if (this.rows.some((row) => row.id === data.id)) throw new Error("unique constraint");
      this.rows.push(data);
      writeFileSync(this.file, JSON.stringify(this.rows), "utf8");
      return data;
    },
    findUnique: async ({ where }: { where: { id: string } }) =>
      this.rows.find((row) => row.id === where.id) ?? null,
  };

  all(): Record<string, unknown>[] {
    return this.rows;
  }
}

function existsSyncLocal(path: string): boolean {
  try {
    readFileSync(path);
    return true;
  } catch {
    return false;
  }
}

const event = (overrides: Record<string, unknown> = {}) => ({
  event: "attestation_verification" as const,
  eventId: "evt-abcdef123456",
  timestamp: "2026-11-21T10:00:00.000Z",
  actor: "user-owner-1",
  deviceId: "cmwnr2muf002i07pivtbk1oej",
  spaceId: "space-1",
  authorityId: "cc-123",
  activationTxn: "txn-123",
  outcome: "allowed" as const,
  reason: "verified",
  signature: "MUST-NOT-PERSIST",
  ownerProof: "MUST-NOT-PERSIST",
  challenge: "MUST-NOT-PERSIST",
  ...overrides,
});

describe("DatabaseAuthorityAudit", () => {
  it("persists redacted events and ignores duplicates across process restarts", async () => {
    const dir = mkdtempSync(join(tmpdir(), "phase54-audit-"));
    const file = join(dir, "audit.json");
    const db1 = new FileBackedAuditDb(file);
    const sink1 = new DatabaseAuthorityAudit(db1, "org-1");
    await sink1.append(event());
    await sink1.append(event());
    expect(db1.all()).toHaveLength(1);

    // Simulate a new process reloading the isolated database.
    const db2 = new FileBackedAuditDb(file);
    const sink2 = new DatabaseAuthorityAudit(db2, "org-1");
    await sink2.append(event({ eventId: "evt-second-123456", outcome: "denied" as const }));
    expect(db2.all()).toHaveLength(2);

    const raw = JSON.stringify(db2.all());
    expect(raw).not.toContain("MUST-NOT-PERSIST");
    expect(raw).toContain("owner_authority.attestation_verification");
  });
});
