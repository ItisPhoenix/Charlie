import { afterAll, beforeAll, describe, expect, it } from "vitest";
import { createDb } from "./client.js";
import { provisionRuntimeRole, RUNTIME_ROLE } from "./database-access.js";

// Needs DATABASE_URL as the runtime login and DATABASE_MIGRATION_URL as the
// owner, as `pnpm test:integration` provides after `pnpm db:migrate`.
const runtimeUrl = process.env.DATABASE_URL;
const migrationUrl = process.env.DATABASE_MIGRATION_URL;
const describePostgres =
  process.env.VERIFY_DATABASE && runtimeUrl && migrationUrl && runtimeUrl !== migrationUrl
    ? describe
    : describe.skip;

describePostgres("database-access (PostgreSQL)", () => {
  let owner: ReturnType<typeof createDb>;

  beforeAll(() => {
    owner = createDb(migrationUrl!);
  });

  afterAll(async () => {
    await owner.prisma.$disconnect();
  });

  /** Whether the runtime role holds `priv` on `table` in the public schema. */
  const hasPrivilege = async (table: string, priv: string) => {
    const [row] = await owner.prisma.$queryRaw<Array<{ has: boolean }>>`
      SELECT has_table_privilege(${RUNTIME_ROLE}, ${`public.${table}`}, ${priv}) AS has`;
    return row?.has === true;
  };

  it("keeps goal artifact inspections append-only across repeated provisioning", async () => {
    await provisionRuntimeRole(migrationUrl!, runtimeUrl!);
    await provisionRuntimeRole(migrationUrl!, runtimeUrl!);
    const table = "charlie_goal_artifact_inspections";
    expect(await hasPrivilege(table, "SELECT")).toBe(true);
    expect(await hasPrivilege(table, "INSERT")).toBe(true);
    expect(await hasPrivilege(table, "UPDATE")).toBe(false);
    expect(await hasPrivilege(table, "DELETE")).toBe(false);
  });

  it("keeps the goal notification ledger append-only across repeated provisioning", async () => {
    await provisionRuntimeRole(migrationUrl!, runtimeUrl!);
    await provisionRuntimeRole(migrationUrl!, runtimeUrl!);
    const table = "charlie_goal_notifications";
    expect(await hasPrivilege(table, "SELECT")).toBe(true);
    expect(await hasPrivilege(table, "INSERT")).toBe(true);
    expect(await hasPrivilege(table, "UPDATE")).toBe(true);
    expect(await hasPrivilege(table, "DELETE")).toBe(false);
    // Reprovisioning must also repair a broad grant, not merely preserve the
    // current state. The guarded block runs even when the table exists.
    await owner.prisma.$executeRawUnsafe(
      `GRANT SELECT, INSERT, UPDATE, DELETE ON TABLE public.${table} TO ${RUNTIME_ROLE}`,
    );
    expect(await hasPrivilege(table, "DELETE")).toBe(true);
    await provisionRuntimeRole(migrationUrl!, runtimeUrl!);
    expect(await hasPrivilege(table, "DELETE")).toBe(false);
    expect(await hasPrivilege(table, "UPDATE")).toBe(true);
  });

  it("still protects charlie_goal_events as append-only", async () => {
    await provisionRuntimeRole(migrationUrl!, runtimeUrl!);
    expect(await hasPrivilege("charlie_goal_events", "SELECT")).toBe(true);
    expect(await hasPrivilege("charlie_goal_events", "INSERT")).toBe(true);
    expect(await hasPrivilege("charlie_goal_events", "UPDATE")).toBe(false);
    expect(await hasPrivilege("charlie_goal_events", "DELETE")).toBe(false);
  });
});
