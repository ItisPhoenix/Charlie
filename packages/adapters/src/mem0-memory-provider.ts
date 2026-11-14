import { createHmac } from "node:crypto";
import { readFileSync } from "node:fs";
import type {
  AdapterContext,
  SemanticMemoryProvider,
  SemanticMemoryRecallRequest,
  SemanticMemorySaveRequest,
  SemanticMemoryForgetRequest,
  SemanticMemoryPurgeHistoryRequest,
  SemanticMemoryResponse,
  SemanticMemoryResult,
} from "@rakazo/adapter-kit";

type Scope = "private" | "shared";
type Operation = "save" | "recall" | "delete";

type GatewayReply = {
  ok: boolean;
  error?: string;
  results?: unknown[];
};

const SECRET_FILE = "/run/secrets/charlie-mem0-gateway";
const GATEWAY =
  (process.env.CHARLIE_MEM0_GATEWAY_URL?.trim() || "http://gateway:18744")
    .replace(/\/+$/, "") + "/v1/memory/";

function sign(
  context: AdapterContext,
  botId: string,
  sharedWrite: boolean,
): string {
  // A bot identity cannot be supplied by model-authored arguments.
  if (!context.botId || context.botId !== botId) {
    throw new Error("Mem0 authenticated agent identity is unavailable");
  }

  const secret = readFileSync(SECRET_FILE, "utf8").trim();
  if (!/^[0-9a-fA-F]{64}$/.test(secret)) {
    throw new Error("Mem0 signing secret missing or invalid");
  }

  const encode = (value: unknown) =>
    Buffer.from(JSON.stringify(value)).toString("base64url");

  const now = Math.floor(Date.now() / 1000);
  const message = [
    encode({ alg: "HS256", typ: "JWT" }),
    encode({
      iss: "charlie-runtime",
      aud: "charlie-mem0",
      sid: context.spaceId,
      bid: botId,
      iat: now,
      exp: now + 120,
      shared_read: true,
      shared_write: sharedWrite,
    }),
  ].join(".");

  const signature = createHmac(
    "sha256",
    Buffer.from(secret, "hex"),
  ).update(message).digest("base64url");

  return message + "." + signature;
}

async function gatewayRequest(
  operation: Operation,
  payload: Record<string, unknown>,
  botId: string,
  context: AdapterContext,
  sharedWrite = false,
): Promise<SemanticMemoryResponse<GatewayReply>> {
  try {
    const token = sign(context, botId, sharedWrite);

    const response = await fetch(GATEWAY + operation, {
      method: "POST",
      headers: {
        Authorization: `Bearer ${token}`,
        "Content-Type": "application/json",
      },
      body: JSON.stringify(payload),
      redirect: "error",
      signal: AbortSignal.any([
        context.signal,
        AbortSignal.timeout(30_000),
      ]),
    });

    const result: unknown = await response.json();

    if (!result || typeof result !== "object" || Array.isArray(result)) {
      return { ok: false, error: "Invalid Mem0 gateway response" };
    }

    const body = result as GatewayReply;

    if (!response.ok || body.ok !== true) {
      return {
        ok: false,
        error: `Mem0 gateway rejected request (HTTP ${response.status})`,
      };
    }

    return { ok: true, value: body };
  } catch {
    return {
      ok: false,
      error: "Mem0 gateway or authenticated identity unavailable; no fallback",
    };
  }
}

export class Mem0MemoryProvider implements SemanticMemoryProvider {
  describe() {
    return {
      id: "mem0",
      contractVersion: "1",
      adapterVersion: "0.1.0",
      capabilities: {
        recall: true as const,
        save: true as const,
        purgeHistory: true as const,
        sharedScope: true as const,
      },
    };
  }

  async recall(
    request: SemanticMemoryRecallRequest,
    context: AdapterContext,
  ): Promise<SemanticMemoryResponse<SemanticMemoryResult[]>> {
    const query = request.query.trim();
    if (!query || query.length > 3000) {
      return { ok: false, error: "Invalid Mem0 query" };
    }

    const scopes: Scope[] =
      request.scope === "shared" ? ["private", "shared"] : ["private"];

    const records: SemanticMemoryResult[] = [];
    const seen = new Set<string>();

    for (const scope of scopes) {
      const reply = await gatewayRequest(
        "recall", { query, scope }, request.botId, context
      );

      if (!reply.ok) return reply;
      if (!Array.isArray(reply.value.results)) {
        return { ok: false, error: "Invalid Mem0 recall result" };
      }

      for (const raw of reply.value.results) {
        if (!raw || typeof raw !== "object" || Array.isArray(raw)) {
          continue;
        }

        const item = raw as Record<string, unknown>;
        if (
          typeof item.memory !== "string" ||
          typeof item.id !== "string" ||
          seen.has(item.id)
        ) continue;

        seen.add(item.id);
        records.push({
          id: item.id,
          memory: item.memory,
          score: typeof item.score === "number" ? item.score : 0,
          provenance: "mem0",
          entity: scope === "shared"
            ? "rakazo-shared" : `bot-${request.botId}`,
        });
      }
    }

    records.sort((a, b) => b.score - a.score);

    return {
      ok: true,
      value: records.slice(0, Math.max(0, request.limit)),
    };
  }

  async save(
    request: SemanticMemorySaveRequest,
    context: AdapterContext,
  ): Promise<SemanticMemoryResponse> {
    // Compaction history remains in Rakazo's history system.
    if (request.source.kind === "history") {
      return { ok: true, value: undefined };
    }

    const scope: Scope =
      request.scope === "shared" ? "shared" : "private";

    if (scope === "shared") {
      return {
        ok: false,
        error: "Shared semantic writes require verified owner authority",
      };
    }

    const response = await gatewayRequest(
      "save",
      { scope, content: request.content },
      request.botId,
      context,
      false, // Shared writes are rejected above; never mint a shared-write grant.
    );

    return response.ok
      ? { ok: true, value: undefined }
      : response;
  }

  async forget(
    request: SemanticMemoryForgetRequest,
    context: AdapterContext,
  ): Promise<SemanticMemoryResponse<{
    id: string;
    expired: boolean;
    reason: string | null;
  }>> {
    const privateEntity = `bot-${request.botId}`;

    if (
      request.entity &&
      request.entity !== privateEntity &&
      request.entity !== "rakazo-shared"
    ) {
      return { ok: false, error: "Invalid memory namespace" };
    }

    const scope: Scope =
      request.entity === "rakazo-shared" ? "shared" : "private";

    if (scope === "shared" && request.scope !== "shared") {
      return { ok: false, error: "Shared deletion not authorized" };
    }

    if (scope === "shared") {
      return {
        ok: false,
        error: "Shared semantic deletion requires verified owner authority",
      };
    }

    const response = await gatewayRequest(
      "delete",
      { scope, id: request.id },
      request.botId,
      context,
      false, // Shared writes are rejected above; never mint a shared-write grant.
    );

    return response.ok
      ? {
          ok: true,
          value: {
            id: request.id,
            expired: true,
            reason: request.reason ?? null,
          },
        }
      : response;
  }

  async purgeHistory(
    _request: SemanticMemoryPurgeHistoryRequest,
    _context: AdapterContext,
  ): Promise<SemanticMemoryResponse> {
    // This provider does not persist history generations.
    return { ok: true, value: undefined };
  }
}
