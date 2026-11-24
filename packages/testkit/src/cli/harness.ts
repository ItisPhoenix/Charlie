import { execSync } from "node:child_process";
import { randomUUID } from "node:crypto";
import { globSync } from "node:fs";
import { mkdir, writeFile } from "node:fs/promises";
import path from "node:path";
import type { createApp } from "@rakazo/api/app";
import { loadRootEnv } from "@rakazo/core/node/load-root-env";
import type { runAsSystem as RunAsSystem } from "@rakazo/db";
import { createModelConnectionFixtureFetch } from "../model-connection-fixture.js";
import { PluginMarketplaceFixture } from "../plugin-marketplace-fixture.js";
import { startPostgres } from "./postgres.js";
import { runProcess } from "./process.js";

loadRootEnv();

const integration = process.argv.includes("--integration");
const e2e = process.argv.includes("--e2e");
const sandboxArg = process.argv.find((arg) => arg.startsWith("--sandbox="));
const specArg = process.argv.find((arg) => arg.startsWith("--spec="));
const grepArg = process.argv.find((arg) => arg.startsWith("--grep="));
const shardArg = process.argv.find((arg) => arg.startsWith("--shard="));
const runtimeArg = process.argv.find((arg) => arg.startsWith("--runtime="));
const sandboxProvider = sandboxArg?.slice("--sandbox=".length) ?? "fake";
const e2eSpec = specArg?.slice("--spec=".length);
const e2eGrep = grepArg?.slice("--grep=".length);
const shard = shardArg?.slice("--shard=".length);
const agentRuntime = runtimeArg?.slice("--runtime=".length) ?? "scripted";

if (Number(integration) + Number(e2e) !== 1) {
  throw new Error("Pass exactly one of --integration or --e2e");
}
if (!["fake", "e2b", "novita", "daytona", "boat", "boxd"].includes(sandboxProvider)) {
  throw new Error('Sandbox must be "fake", "e2b", "novita", "daytona", "boat", or "boxd"');
}
if (integration && sandboxProvider !== "fake") {
  throw new Error("Integration tests only support the fake sandbox");
}
if (agentRuntime !== "pi" && agentRuntime !== "scripted") {
  throw new Error('Runtime must be "pi" or "scripted"');
}
if (sandboxProvider === "e2b" && !process.env.E2B_API_KEY) {
  throw new Error("E2B_API_KEY is required when --sandbox=e2b");
}
if (sandboxProvider === "novita" && !process.env.NOVITA_API_KEY) {
  throw new Error("NOVITA_API_KEY is required when --sandbox=novita");
}
if (sandboxProvider === "daytona" && !process.env.DAYTONA_API_KEY) {
  throw new Error("DAYTONA_API_KEY is required when --sandbox=daytona");
}
if (sandboxProvider === "boat" && !process.env.BOAT_API_KEY) {
  throw new Error("BOAT_API_KEY is required when --sandbox=boat");
}
if (sandboxProvider === "boxd" && !process.env.BOXD_API_KEY) {
  throw new Error("BOXD_API_KEY is required when --sandbox=boxd");
}

async function main() {
  const mode = integration ? "integration" : "e2e";
  const reportDir = path.resolve("test-report", mode);
  await mkdir(reportDir, { recursive: true });
  const container = await startPostgres();
  try {
    // Migrations run as the container superuser and the e2e API connects as the
    // runtime login, so row-level security is enforced as in a deployment.
    // Test code that seeds or inspects rows directly connects as the owner.
    const migrationUrl = container.getConnectionUri();
    const runtimeUrl = new URL(migrationUrl);
    runtimeUrl.username = "rakazo_app";
    runtimeUrl.password = "rakazo-test-runtime";
    const databaseUrl = runtimeUrl.toString();
    const apiPort = Number(process.env.API_PORT ?? 3110);
    const webPort = Number(process.env.WEB_PORT ?? 5180);
    const webOrigin = `http://127.0.0.1:${webPort}`;

    process.env.DATABASE_URL = databaseUrl;
    process.env.DATABASE_MIGRATION_URL = migrationUrl;
    process.env.REALTIME_DATABASE_URL = databaseUrl;
    process.env.VERIFY_DATABASE = "1";
    process.env.WAKEUP_DRIVER = "memory";
    process.env.SANDBOX_PROVIDER = sandboxProvider;
    process.env.AGENT_RUNTIME = agentRuntime;
    process.env.RAKAZO_LIVE_MODEL_CATALOG = "off";
    if (!integration) {
      process.env.TICKET_BOARD_ENABLED = "true";
      process.env.PHONE_CALLS_ENABLED = "true";
      process.env.INBOUND_EMAIL_DOMAIN = "bots.rakazo.test";
      process.env.INBOUND_EMAIL_SECRET = "test-inbound-email-secret-test-32chars";
      // Goals APIs are available in the disposable E2E stack; the fixture below
      // uses synthetic Runs and effects only, never a real dispatch or host action.
      process.env.CHARLIE_GOALS_DRAFT_ENABLED = "true";
      process.env.CHARLIE_GOALS_DISPATCH_ENABLED = "true";
      // The offline wallet, so Settings shows Wallet and sign-in completes without a provider.
      process.env.PAYMENT_WALLET_PROVIDER = "emulator";
      process.env.RAKAZO_NAV_LINKS = JSON.stringify([
        { id: "clients", label: "Clients", path: "/ext/clients/" },
      ]);
    }
    // Playwright/E2E force the offline cloud-agent emulator; clear Cursor keys so cards never hit a live VM.
    process.env.CLOUD_AGENT_PROVIDER = "emulator";
    delete process.env.CURSOR_API_KEY;
    process.env.COMPOSIO_API_KEY = "";
    process.env.BETTER_AUTH_SECRET = "test-secret-test-secret-32chars!";
    process.env.ENCRYPTION_KEY = "test-encryption-key-test-encryption-key";
    process.env.SANDBOX_SUPERVISOR_TOKEN = "test-supervisor-token-test-32chars";
    process.env.SCREEN_PROXY_SECRET = "test-screen-proxy-secret-test-32chars";
    process.env.BETTER_AUTH_URL = webOrigin;
    process.env.WEB_ORIGIN = webOrigin;
    process.env.API_PORT = String(apiPort);
    process.env.API_URL = `http://127.0.0.1:${apiPort}`;
    process.env.API_PROXY_TARGET = `http://127.0.0.1:${apiPort}`;
    process.env.WEB_PORT = String(webPort);
    process.env.PLAYWRIGHT_BASE_URL = webOrigin;
    process.env.DATA_DIR = path.join(reportDir, "data");
    process.env.SIGNUPS_ENABLED = "true";
    process.env.SIGNUP_ALLOWLIST = "";
    // Model and speech fixtures listen on loopback, and most test accounts are not the owner.
    process.env.MCP_ALLOW_PRIVATE_ENDPOINT = "true";
    if (!integration) {
      // The scripted bot registers a stdio server, and the MCP settings offer stdio.
      process.env.MCP_STDIO_ENABLED = "true";
      process.env.MCP_STDIO_ALLOWED_COMMANDS = "echo";
    }
    process.env.CI = "1";

    execSync("pnpm --filter @rakazo/db generate", { stdio: "inherit", env: process.env });
    execSync("pnpm db:migrate", { stdio: "inherit", env: process.env });

    if (integration) {
      // Every *.postgres.test.ts file runs here, so a new one cannot be left out;
      // the other suites need the database too but carry no suffix.
      const suites = [
        ...globSync("{apps,packages}/*/src/**/*.postgres.test.ts").sort(),
        "packages/testkit/src/journeys.test.ts",
        "packages/testkit/src/authorization.test.ts",
        "packages/testkit/src/attachments.test.ts",
        "packages/testkit/src/voice.test.ts",
        "packages/testkit/src/search.test.ts",
        "packages/testkit/src/executor-lifecycle.test.ts",
        "packages/testkit/src/connections.test.ts",
        "packages/testkit/src/bot-secrets.test.ts",
      ];
      // --spec=<part of a path> runs only the matching suites.
      const selected = e2eSpec ? suites.filter((suite) => suite.includes(e2eSpec)) : suites;
      if (!selected.length) throw new Error(`No integration suite matches ${e2eSpec}`);
      // Files run in parallel, each on its own copy of the migrated database (pin-test-env.ts).
      await runProcess(
        "pnpm",
        ["exec", "vitest", "run", ...(shard ? ["--shard", shard] : []), ...selected],
        {
          ...process.env,
          COPY_TEST_DATABASE: "1",
          OPENROUTER_API_KEY: "",
          MODEL_API_KEY: "",
          // A developer .env may say development, which changes defaults such as encryption.
          NODE_ENV: "test",
        },
      );
      await writeSummary(reportDir, {
        ok: true,
        mode,
        sandbox: process.env.SANDBOX_PROVIDER,
        runtime: process.env.AGENT_RUNTIME,
      });
      return;
    }

    const [
      {
        ComposioConnector,
        FakeComposioClient,
        listPiCatalog,
        DestinationEmulator,
        EmailEmulator,
        PipedreamConnector,
        ThirdPartyConnectorEmulator,
        UserDeviceEmulator,
      },
      { createApp },
      { activateGoalDraft, createGoalDraft, drainUnscopedDatabaseAccess, runAsSystem },
    ] = await Promise.all([
      import("@rakazo/adapters"),
      import("@rakazo/api/app"),
      import("@rakazo/db"),
    ]);
    const { serve } = await import("@hono/node-server");
    const thirdParties = new ThirdPartyConnectorEmulator();
    const marketplace = new PluginMarketplaceFixture(thirdParties.fetch);
    const pipedream = new PipedreamConnector(
      {
        clientId: "fake-client-id",
        clientSecret: "fake-client-secret",
        projectId: "fake-project-id",
        environment: "development",
        identitySecret: process.env.ENCRYPTION_KEY,
      },
      { fetch: thirdParties.fetch, resolveHostname: thirdParties.resolveHostname },
    );
    const email = new EmailEmulator();
    // Scripted runs only: a real model would see a computer it could use in every spec.
    const userDevices = agentRuntime === "scripted" ? new UserDeviceEmulator() : undefined;
    const handles = await createApp({
      databaseUrl,
      modelConnectionFetch: createModelConnectionFixtureFetch(listPiCatalog()),
      prisma: undefined,
      composio: new ComposioConnector({ client: new FakeComposioClient() }),
      connectors: [new DestinationEmulator()],
      pipedream,
      email,
      remoteConnectors: {
        fetch: marketplace.fetch,
        resolveHostname: thirdParties.resolveHostname,
      },
      pluginRepoFetcher: marketplace.repo,
      pluginMarketplaceRead: marketplace.index,
      integrationsCatalogUrl: "https://catalog.example.test/",
      userDevices,
    });
    /** Disposable, synthetic goal evidence. Creates no Run execution or host effect. */
    async function goalFixture(body: {
      email: string;
      action: "seed" | "dispatchRetry" | "attachArtifact";
      goalId?: string;
      runId?: string;
      artifactId?: string;
    }) {
      if (
        !e2e ||
        (body.action !== "seed" &&
          body.action !== "dispatchRetry" &&
          body.action !== "attachArtifact")
      ) {
        return Response.json({ error: "unsupported fixture" }, { status: 400 });
      }
      try {
        return await runAsSystem("e2e synthetic goal fixture", async () => {
          const user = await handles.prisma.user.findFirst({
            where: { email: body.email },
            select: { id: true },
          });
          const membership = user
            ? await handles.prisma.spaceMember.findFirst({
                where: { userId: user.id, role: "owner" },
                select: { spaceId: true },
              })
            : null;
          if (!user || !membership) {
            return Response.json({ error: "fixture owner missing" }, { status: 404 });
          }
          const spaceId = membership.spaceId;
          const userId = user.id;
          const bot = await handles.prisma.bot.findFirst({
            where: { spaceId, userId, thread: { isNot: null } },
            select: { id: true, thread: { select: { id: true } } },
          });
          if (!bot?.thread) {
            return Response.json({ error: "fixture specialist missing" }, { status: 404 });
          }
          // Only this synthetic goal fixture marks its bot as the configured
          // Chief, so panel visibility can be tested without a production id.
          if (body.chief === true) process.env.CHARLIE_OWNER_CHIEF_BOT_ID = bot.id;
          const threadId = bot.thread.id;

          const append = async (goalId: string, type: string, payload: object) => {
            const last = await handles.prisma.charlieGoalEvent.findFirst({
              where: { goalId },
              orderBy: { seq: "desc" },
              select: { seq: true },
            });
            await handles.prisma.charlieGoalEvent.create({
              data: {
                goalId,
                spaceId,
                userId,
                seq: (last?.seq ?? 0) + 1,
                type,
                payload,
              },
            });
          };
          const createSyntheticRun = async (
            goalId: string,
            nodeKey: string,
            generation: number,
          ) => {
            const task = await handles.prisma.task.create({
              data: {
                spaceId,
                userId,
                botId: bot.id,
                threadId,
                prompt: `Synthetic goal task ${nodeKey}`,
                status: "completed",
              },
            });
            return await handles.prisma.run.create({
              data: {
                spaceId,
                userId,
                botId: bot.id,
                threadId,
                taskId: task.id,
                status: "queued",
                trigger: "routine",
                clientNonce: `charlie-goal:${goalId}:${nodeKey}:g${generation}`,
              },
            });
          };

          if (body.action === "dispatchRetry") {
            if (!body.goalId) {
              return Response.json({ error: "goalId required" }, { status: 400 });
            }
            const node = await handles.prisma.charlieGoalNode.findFirst({
              where: { goalId: body.goalId, key: "broken" },
              select: { id: true, generation: true },
            });
            if (!node) {
              return Response.json({ error: "retry node missing" }, { status: 404 });
            }
            const run = await createSyntheticRun(body.goalId, "broken", node.generation);
            await handles.prisma.charlieGoalNode.update({
              where: { id: node.id },
              data: { status: "running", runId: run.id, attemptCount: { increment: 1 } },
            });
            await append(body.goalId, "goal.node.dispatched", {
              key: "broken",
              runId: run.id,
              assigneeBotId: bot.id,
            });
            return Response.json({ runId: run.id, generation: node.generation });
          }

          if (body.action === "attachArtifact") {
            if (!body.runId || !body.artifactId) {
              return Response.json({ error: "runId and artifactId required" }, { status: 400 });
            }
            const artifact = await handles.prisma.artifact.updateMany({
              where: { id: body.artifactId, spaceId, userId },
              data: { runId: body.runId },
            });
            if (artifact.count !== 1) {
              return Response.json({ error: "artifact not found" }, { status: 404 });
            }
            return Response.json({ artifactId: body.artifactId, runId: body.runId });
          }

          const draft = await createGoalDraft(
            handles.prisma,
            { spaceId, userId },
            {
              objective: "Owner reviews synthetic backup evidence before the goal continues",
              requestKey: `e2e-goal-${randomUUID()}`,
              nodes: [
                {
                  key: "collect",
                  prompt: "Collect synthetic backup evidence without touching a host",
                  dependsOn: [],
                  verification: {
                    mode: "owner",
                    criteria: "Owner checked the synthetic journal entry",
                  },
                  assigneeBotId: bot.id,
                },
                {
                  key: "broken",
                  prompt: "Fail once under synthetic test conditions",
                  dependsOn: [],
                  verification: { mode: "owner", criteria: "Owner checked the synthetic failure" },
                  assigneeBotId: bot.id,
                },
              ],
            },
          );
          await activateGoalDraft(handles.prisma, { spaceId, userId }, draft.id);
          const collectRun = await createSyntheticRun(draft.id, "collect", 1);
          const brokenRun = await createSyntheticRun(draft.id, "broken", 1);
          await handles.prisma.run.update({
            where: { id: collectRun.id },
            data: { status: "completed", completedAt: new Date() },
          });
          await handles.prisma.run.update({
            where: { id: brokenRun.id },
            data: { status: "failed", completedAt: new Date() },
          });
          for (const [key, runId] of [
            ["collect", collectRun.id],
            ["broken", brokenRun.id],
          ] as const) {
            await handles.prisma.charlieGoalNode.update({
              where: { goalId_key: { goalId: draft.id, key } },
              data: { runId, status: key === "collect" ? "awaiting_verification" : "failed" },
            });
            await handles.prisma.externalEffect.create({
              data: {
                spaceId,
                runId,
                kind: "fixture_read",
                idempotencyKey: `e2e-effect-${randomUUID()}`,
                status: "completed",
                request: { operation: "synthetic fixture evidence; no host effect executed" },
                result: {
                  outcome: "success",
                  status: "completed",
                  name: "journal.txt",
                  summary: "Read 42 journal lines from the synthetic backup",
                  count: 42,
                },
              },
            });
            await append(draft.id, "goal.node.dispatched", {
              key,
              runId,
              assigneeBotId: bot.id,
            });
            await append(draft.id, "goal.node.run_terminal", {
              key,
              runId,
              outcome: key === "collect" ? "awaiting_verification" : "failed",
            });
          }
          await append(draft.id, "goal.paused", {
            reason: "terminal_node_blocker",
            blockers: [{ nodeKey: "broken", status: "failed" }],
          });
          await handles.prisma.charlieGoal.update({
            where: { id: draft.id },
            data: { status: "paused" },
          });
          const lastMessage = await handles.prisma.message.findFirst({
            where: { threadId },
            orderBy: { seq: "desc" },
            select: { seq: true },
          });
          await handles.prisma.message.create({
            data: {
              threadId,
              seq: (lastMessage?.seq ?? 0) + 1,
              role: "bot",
              botId: bot.id,
              runId: collectRun.id,
              blocks: [
                {
                  kind: "text",
                  text: "Synthetic backup evidence: the nightly job finished at 03:14 UTC with 42 journal lines.",
                },
                {
                  kind: "steps",
                  steps: [
                    { label: "Read synthetic journal", count: 1, outcomes: { succeeded: 1 } },
                  ],
                },
              ],
            },
          });
          return Response.json({
            goalId: draft.id,
            collectRunId: collectRun.id,
            brokenRunId: brokenRun.id,
            botId: bot.id,
          });
        });
      } catch (error) {
        return Response.json(
          { error: error instanceof Error ? error.message : "failed" },
          { status: 500 },
        );
      }
    }

    let activeRequests = 0;
    const requestWaiters = new Set<() => void>();
    const server = serve({
      fetch: async (request) => {
        if (new URL(request.url).pathname === "/__e2e/emails") {
          return Response.json(email.sent, { headers: { "cache-control": "no-store" } });
        }
        if (new URL(request.url).pathname === "/__e2e/user-device-requests") {
          return Response.json(userDevices?.requests ?? [], {
            headers: { "cache-control": "no-store" },
          });
        }
        if (new URL(request.url).pathname === "/__e2e/goals") {
          return await goalFixture(await request.json());
        }
        activeRequests += 1;
        try {
          return await handles.app.fetch(request);
        } finally {
          activeRequests -= 1;
          if (activeRequests === 0) {
            for (const resolve of requestWaiters) resolve();
            requestWaiters.clear();
          }
        }
      },
      port: apiPort,
      hostname: "127.0.0.1",
    });
    await waitForHealth(`http://127.0.0.1:${apiPort}/health`, 15_000);

    try {
      try {
        await runProcess(
          "pnpm",
          [
            "--filter",
            "@rakazo/web",
            "exec",
            "playwright",
            "test",
            ...(e2eSpec ? [e2eSpec] : []),
            ...(e2eGrep ? ["--grep", e2eGrep] : []),
            ...(shard ? ["--shard", shard] : []),
          ],
          {
            ...process.env,
            CI: "1",
            DATABASE_URL: migrationUrl,
            // Pin English so e2e selectors match source messages regardless of runner locale.
            VITE_DEFAULT_UI_LOCALE: "en",
          },
        );
      } catch (error) {
        const failedRuns = await runAsSystem("inspect failed agent runs after E2E failure", () =>
          handles.prisma.run.findMany({
            where: { status: "failed" },
            select: { id: true, error: true },
          }),
        );
        if (failedRuns.length) console.error("Failed agent runs:", failedRuns);
        throw error;
      }
      // The API connects as the runtime login, where such a call returns nothing.
      const unscoped = drainUnscopedDatabaseAccess();
      if (unscoped.length) {
        throw new Error(
          `Database access without a tenant or system context:\n\n${unscoped.join("\n\n")}`,
        );
      }
      await writeSummary(reportDir, {
        ok: true,
        mode,
        sandbox: process.env.SANDBOX_PROVIDER,
        runtime: process.env.AGENT_RUNTIME,
        apiPort,
        webPort,
      });
    } finally {
      const cleanupErrors: unknown[] = [];
      const computers = await managedComputers(handles, runAsSystem).catch((error) => {
        cleanupErrors.push(error);
        return [];
      });
      await new Promise<void>((resolve) => server.close(() => resolve()));
      if (activeRequests > 0) {
        await new Promise<void>((resolve) => requestWaiters.add(resolve));
      }
      await handles.stop().catch(() => undefined);
      for (let index = 0; index < computers.length; index += 4) {
        const results = await Promise.allSettled(
          computers.slice(index, index + 4).map((computer) =>
            handles.sandbox.destroy(
              {
                id: computer.providerRef!,
                botId: computer.homeKey,
                kind: computer.kind as "e2b" | "novita" | "daytona" | "boat" | "boxd",
                providerRef: computer.providerRef!,
              },
              {
                operationId: "e2e-cleanup",
                traceId: "e2e-cleanup",
                spaceId: computer.spaceId,
                userId: computer.userId,
                signal: new AbortController().signal,
              },
            ),
          ),
        );
        for (const result of results) {
          if (result.status === "rejected") cleanupErrors.push(result.reason);
        }
      }
      if (cleanupErrors.length) {
        console.error(
          new AggregateError(cleanupErrors, "Could not destroy every managed test sandbox"),
        );
        process.exitCode = 1;
      }
    }
  } finally {
    await container.stop().catch(() => undefined);
  }
}

type AppHandles = Awaited<ReturnType<typeof createApp>>;

async function managedComputers(handles: AppHandles, runAsSystem: typeof RunAsSystem) {
  if (!["e2b", "novita", "daytona", "boat", "boxd"].includes(sandboxProvider)) return [];
  // Outside a tenant or system context the runtime login reads no rows, and nothing is destroyed.
  return runAsSystem("e2e cleanup of real test sandboxes", () =>
    handles.prisma.computer.findMany({
      where: { providerRef: { not: null } },
      select: { homeKey: true, kind: true, providerRef: true, userId: true, spaceId: true },
    }),
  );
}

async function writeSummary(reportDir: string, summary: Record<string, unknown>) {
  await writeFile(
    path.join(reportDir, "summary.json"),
    JSON.stringify({ ...summary, at: new Date().toISOString() }, null, 2),
  );
}

async function waitForHealth(url: string, ms: number) {
  const start = Date.now();
  let last = "";
  while (Date.now() - start < ms) {
    try {
      const res = await fetch(url);
      if (res.ok) return;
      last = `${res.status}`;
    } catch (error) {
      last = error instanceof Error ? error.message : String(error);
    }
    await new Promise((r) => setTimeout(r, 200));
  }
  throw new Error(`API health check failed for ${url}: ${last}`);
}

main().then(
  () => process.exit(process.exitCode ?? 0),
  (error) => {
    console.error(error);
    process.exit(1);
  },
);
