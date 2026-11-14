import type { AdapterContext } from "@rakazo/adapter-kit";
import { afterEach, describe, expect, it, vi } from "vitest";
import { Mem0MemoryProvider } from "./mem0-memory-provider.js";

// Use a test-only signing key. Never mount or read a production Mem0 secret.
vi.mock("node:fs", async (importOriginal) => {
  const fs = await importOriginal<typeof import("node:fs")>();
  return {
    ...fs,
    readFileSync: (path: string, ...args: unknown[]) =>
      path === "/run/secrets/charlie-mem0-gateway"
        ? "a".repeat(64)
        : (fs.readFileSync as (...parameters: unknown[]) => unknown)(path, ...args),
  };
});

const context: AdapterContext = {
  operationId: "mem0-test-op",
  traceId: "mem0-test-trace",
  userId: "owner",
  spaceId: "space-1",
  botId: "bot-1",
  signal: new AbortController().signal,
};

const provider = new Mem0MemoryProvider();
const recall = {
  query: "How did we resolve the issue?",
  scope: "isolated" as const,
  botId: "bot-1",
  limit: 5,
};
const durable = {
  content: "Verified reusable outcome",
  scope: "isolated" as const,
  botId: "bot-1",
  source: { kind: "durable" as const },
};

afterEach(() => {
  vi.unstubAllGlobals();
  vi.clearAllMocks();
});

describe("Mem0MemoryProvider isolated gateway integration", () => {
  it("rejects empty and oversized queries without contacting the gateway", async () => {
    const fetchMock = vi.fn();
    vi.stubGlobal("fetch", fetchMock);
    await expect(provider.recall({ ...recall, query: " " }, context)).resolves.toMatchObject({
      ok: false,
    });
    await expect(
      provider.recall({ ...recall, query: "x".repeat(3001) }, context),
    ).resolves.toMatchObject({ ok: false });
    expect(fetchMock).not.toHaveBeenCalled();
  });

  it("fails closed when authenticated bot identity differs from the requested bot", async () => {
    const fetchMock = vi.fn();
    vi.stubGlobal("fetch", fetchMock);
    const result = await provider.recall({ ...recall, botId: "another-bot" }, context);
    expect(result).toMatchObject({
      ok: false,
      error: expect.stringMatching(/identity unavailable/),
    });
    expect(fetchMock).not.toHaveBeenCalled();
  });

  it("sends private reads with a signed scoped identity, no shared-write grant", async () => {
    const fetchMock = vi.fn(async (_url: string | URL | Request, _init: RequestInit) =>
      Response.json({
        ok: true,
        results: [{ id: "fact-1", memory: "Use a bounded retry", score: 0.9 }],
      }),
    );
    vi.stubGlobal("fetch", fetchMock);
    const result = await provider.recall(recall, context);
    expect(result).toMatchObject({
      ok: true,
      value: [{ id: "fact-1", memory: "Use a bounded retry", entity: "bot-bot-1" }],
    });
    expect(fetchMock).toHaveBeenCalledTimes(1);
    const [url, init] = fetchMock.mock.calls[0]!;
    expect(String(url)).toMatch(/\/v1\/memory\/recall$/);
    expect(init.method).toBe("POST");
    expect(init.redirect).toBe("error");
    expect(JSON.parse(String(init.body))).toEqual({ query: recall.query, scope: "private" });
    const bearer = String((init.headers as Record<string, string>).Authorization);
    expect(bearer.startsWith("Bearer ")).toBe(true);
    const claims = JSON.parse(
      Buffer.from(bearer.slice(7).split(".")[1]!, "base64url").toString("utf8"),
    );
    expect(claims).toMatchObject({
      sid: context.spaceId,
      bid: context.botId,
      aud: "charlie-mem0",
      shared_read: true,
      shared_write: false,
    });
    expect(typeof claims.exp).toBe("number");
  });

  it("reads private and shared scopes, sorts and deduplicates recalled IDs", async () => {
    const fetchMock = vi.fn(async (_url: unknown, init: RequestInit) => {
      const scope = JSON.parse(String(init.body)).scope;
      return Response.json({
        ok: true,
        results:
          scope === "private"
            ? [{ id: "a", memory: "private", score: 0.5 }]
            : [
                { id: "a", memory: "duplicate", score: 0.99 },
                { id: "b", memory: "shared", score: 0.8 },
              ],
      });
    });
    vi.stubGlobal("fetch", fetchMock);
    const result = await provider.recall({ ...recall, scope: "shared", limit: 1 }, context);
    expect(result).toMatchObject({
      ok: true,
      value: [{ id: "b", memory: "shared", entity: "rakazo-shared" }],
    });
    expect(fetchMock).toHaveBeenCalledTimes(2);
  });

  it("saves private facts but refuses unauthorized shared writes", async () => {
    const fetchMock = vi.fn(async (_url: string | URL | Request, _init: RequestInit) =>
      Response.json({ ok: true }),
    );
    vi.stubGlobal("fetch", fetchMock);
    await expect(provider.save(durable, context)).resolves.toEqual({ ok: true, value: undefined });
    expect(fetchMock).toHaveBeenCalledTimes(1);
    expect(JSON.parse(String(fetchMock.mock.calls[0]![1].body))).toEqual({
      scope: "private",
      content: durable.content,
    });
    await expect(provider.save({ ...durable, scope: "shared" }, context)).resolves.toMatchObject({
      ok: false,
      error: expect.stringMatching(/verified owner authority/),
    });
    expect(fetchMock).toHaveBeenCalledTimes(1);
  });

  it("keeps history generations in Rakazo rather than duplicating them in Mem0", async () => {
    const fetchMock = vi.fn();
    vi.stubGlobal("fetch", fetchMock);
    await expect(
      provider.save(
        {
          ...durable,
          source: { kind: "history", generation: 1 },
        },
        context,
      ),
    ).resolves.toEqual({ ok: true, value: undefined });
    expect(fetchMock).not.toHaveBeenCalled();
  });

  it("refuses shared deletion without verified authority and preserves private deletion", async () => {
    const fetchMock = vi.fn(async () => Response.json({ ok: true }));
    vi.stubGlobal("fetch", fetchMock);
    await expect(
      provider.forget(
        {
          id: "fact-a",
          entity: "rakazo-shared",
          scope: "shared",
          botId: "bot-1",
        },
        context,
      ),
    ).resolves.toMatchObject({ ok: false });
    expect(fetchMock).not.toHaveBeenCalled();
    await expect(
      provider.forget(
        {
          id: "fact-a",
          entity: "bot-bot-1",
          scope: "isolated",
          botId: "bot-1",
        },
        context,
      ),
    ).resolves.toMatchObject({ ok: true, value: { expired: true } });
    expect(fetchMock).toHaveBeenCalledTimes(1);
  });

  it("fails closed on gateway errors and malformed replies without legacy fallback", async () => {
    const fetchMock = vi
      .fn()
      .mockResolvedValueOnce(Response.json({ ok: false }, { status: 503 }))
      .mockResolvedValueOnce(Response.json({ unexpected: true }))
      .mockRejectedValueOnce(new Error("gateway offline"));
    vi.stubGlobal("fetch", fetchMock);
    for (let i = 0; i < 3; i++) {
      await expect(provider.recall(recall, context)).resolves.toMatchObject({ ok: false });
    }
    expect(fetchMock).toHaveBeenCalledTimes(3);
  });
});
