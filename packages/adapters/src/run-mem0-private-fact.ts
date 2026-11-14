
import { createHash, createHmac } from "node:crypto";
import { readFileSync } from "node:fs";
import type { RunContext } from "./run-context.js";
import type { ToolCall } from "./run-tool-gate.js";

const GATEWAY =
  (process.env.CHARLIE_MEM0_GATEWAY_URL?.trim() || "http://gateway:18744")
    .replace(/\/+$/, "");
const SECRET_FILE = "/run/secrets/charlie-mem0-gateway";
const MAX_FACT_CHARS = 10000;

type Fact = {
  id: string;
  content: string;
  revision: number;
};

type Reply = Record<string, unknown>;

const digest = (value: string) =>
  createHash("sha256").update(value).digest("hex");

function identityToken(ctx: RunContext): string {
  const { run, bot, context, runId } = ctx;

  if (
    !runId ||
    !run.spaceId ||
    !run.botId ||
    !bot.id ||
    !bot.spaceId ||
    run.botId !== bot.id ||
    bot.spaceId !== run.spaceId ||
    context.spaceId !== run.spaceId ||
    context.botId !== bot.id
  ) {
    throw new Error("Mem0 private-memory run identity mismatch");
  }

  const secret = readFileSync(SECRET_FILE, "utf8").trim();

  if (!/^[0-9a-f]{64}$/i.test(secret)) {
    throw new Error("Mem0 signing secret unavailable");
  }

  const encode = (value: unknown) =>
    Buffer.from(JSON.stringify(value)).toString("base64url");

  const now = Math.floor(Date.now() / 1000);
  const message = [
    encode({ alg: "HS256", typ: "JWT" }),
    encode({
      iss: "charlie-runtime",
      aud: "charlie-mem0",
      sid: run.spaceId,
      bid: bot.id,
      iat: now,
      exp: now + 120,
      shared_read: false,
      shared_write: false,
    }),
  ].join(".");

  const signature = createHmac(
    "sha256",
    Buffer.from(secret, "hex"),
  ).update(message).digest("base64url");

  return `${message}.${signature}`;
}

async function request(
  ctx: RunContext,
  endpoint: string,
  body: Reply,
): Promise<{ status: number; value: Reply }> {
  const token = identityToken(ctx);

  const response = await fetch(GATEWAY + endpoint, {
    method: "POST",
    headers: {
      Authorization: `Bearer ${token}`,
      "Content-Type": "application/json",
    },
    body: JSON.stringify(body),
    signal: ctx.context.signal,
  });

  const text = await response.text();

  if (text.length > 1_048_576) {
    throw new Error("Mem0 private-memory response too large");
  }

  const value: unknown = JSON.parse(text);

  if (
    typeof value !== "object" ||
    value === null ||
    Array.isArray(value)
  ) {
    throw new Error("Invalid Mem0 private-memory response");
  }

  return { status: response.status, value: value as Reply };
}

function parsedFact(value: unknown): Fact {
  if (
    typeof value !== "object" ||
    value === null ||
    Array.isArray(value)
  ) {
    throw new Error("Invalid private-memory record");
  }

  const row = value as Reply;

  if (
    typeof row.id !== "string" ||
    !/^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/i.test(row.id) ||
    typeof row.content !== "string" ||
    typeof row.revision !== "number" ||
    !Number.isSafeInteger(row.revision) ||
    row.revision < 1
  ) {
    throw new Error("Invalid private-memory record");
  }

  return {
    id: row.id,
    content: row.content,
    revision: row.revision,
  };
}

async function findMatchingFact(
  ctx: RunContext,
  oldText: string,
): Promise<{ matches: Fact[]; count: number }> {
  const matches: Fact[] = [];
  let after: string | null = null;
  let count = 0;

  while (true) {
    const response = await request(
      ctx,
      "/v1/private-facts/list",
      { after, limit: 50 },
    );

    if (response.status !== 200) {
      throw new Error("Mem0 private-memory listing unavailable");
    }

    const { facts, has_more, next_after } = response.value;

    if (!Array.isArray(facts) || typeof has_more !== "boolean") {
      throw new Error("Invalid private-memory page");
    }

    for (const item of facts) {
      const fact = parsedFact(item);
      count++;

      const normalized = fact.content.replace(/\r\n/g, "\n");
      if (normalized.includes(oldText)) matches.push(fact);

      if (matches.length > 1) return { matches, count };
    }

    if (!has_more) return { matches, count };

    if (
      typeof next_after !== "string" ||
      (after !== null && next_after <= after)
    ) {
      throw new Error("Invalid private-memory pagination cursor");
    }

    after = next_after;
  }
}

function generatedId(ctx: RunContext, call: ToolCall): string {
  if (!call.effectKey) {
    throw new Error("Mem0 memory effect identity missing");
  }

  const value = digest(
    `${ctx.runId}\u0000${call.effectKey}\u0000${ctx.bot.id}`,
  );

  return [
    value.slice(0, 8),
    value.slice(8, 12),
    "5" + value.slice(13, 16),
    "8" + value.slice(17, 20),
    value.slice(20, 32),
  ].join("-");
}

function effectOperationId(
  ctx: RunContext,
  call: ToolCall,
): string {
  if (!call.effectKey) {
    throw new Error("Private memory tool effect identity missing");
  }

  return digest(JSON.stringify([
    "charlie-private-memory-effect-v2",
    ctx.runId,
    ctx.bot.id,
    call.effectKey,
  ]));
}

async function writeFact(
  ctx: RunContext,
  call: ToolCall,
  action: "add" | "replace" | "delete",
  factId: string,
  content: string | null,
  revision: number,
): Promise<{ status: number; value: Reply }> {
  const operationId = effectOperationId(ctx, call);

  return request(ctx, "/v1/private-facts/write", {
    action,
    fact_id: factId,
    content,
    expected_revision: revision,
    operation_id: operationId,
  });
}

function validResult(
  result: { status: number; value: Reply },
): Reply {
  const { value } = result;

  if (
    result.status !== 200 ||
    value.ok !== true ||
    typeof value.id !== "string" ||
    typeof value.revision !== "number" ||
    !Number.isSafeInteger(value.revision) ||
    value.revision < 1 ||
    typeof value.outcome !== "string"
  ) {
    throw new Error(
      result.status === 403
        ? "Mem0 private-memory access denied"
        : `Mem0 private-memory write failed (HTTP ${result.status})`,
    );
  }

  return {
    ok: true,
    id: value.id,
    revision: value.revision,
    outcome: value.outcome,
    semantic_sync: value.semantic_sync,
  };
}

export async function mem0RememberPrivateFact(
  ctx: RunContext,
  call: ToolCall,
): Promise<unknown> {
  try {
    if (
      typeof call.args.content !== "string" ||
      (call.args.old_text != null &&
        typeof call.args.old_text !== "string")
    ) {
      return call.finish({ error: "Invalid memory arguments" });
    }

    const content = call.args.content.trim().replace(/\r\n/g, "\n");
    const oldText = String(call.args.old_text ?? "")
      .trim()
      .replace(/\r\n/g, "\n");

    if (content.length > MAX_FACT_CHARS) {
      return call.finish({
        error: "One memory fact exceeds 10000 characters; split it into facts.",
      });
    }

    if (!content && !oldText) {
      return call.finish({ error: "Memory fact is empty" });
    }

    // Identity is checked before reading any private records.
    identityToken(ctx);

    // Recover committed effects before attempting another edit.
    const prior = await request(
      ctx,
      "/v1/private-facts/operation",
      { operation_id: effectOperationId(ctx, call) },
    );

    if (
      prior.status !== 200 ||
      prior.value.ok !== true ||
      typeof prior.value.found !== "boolean"
    ) {
      throw new Error("Private memory effect recovery unavailable");
    }

    if (prior.value.found) {
      const { id, revision, outcome } = prior.value;

      if (
        typeof id !== "string" ||
        typeof revision !== "number" ||
        !Number.isSafeInteger(revision) ||
        revision < 1 ||
        typeof outcome !== "string"
      ) {
        throw new Error("Invalid private memory effect receipt");
      }

      return call.finish({
        ok: true,
        id,
        revision,
        outcome,
        replay: true,
      });
    }

    if (!oldText) {
      const result = await writeFact(
        ctx, call, "add", generatedId(ctx, call), content, 0,
      );

      return call.finish(validResult(result));
    }

    for (let attempt = 0; attempt < 3; attempt++) {
      const { matches } = await findMatchingFact(ctx, oldText);

      if (matches.length === 0) {
        return call.finish({
          error: "No private memory fact contains old_text.",
        });
      }

      if (matches.length !== 1) {
        return call.finish({
          error: "old_text matches multiple facts. Supply a more specific value.",
        });
      }

      const match = matches[0]!;
      const original = match.content.replace(/\r\n/g, "\n");
      const first = original.indexOf(oldText);

      if (first === -1 || original.indexOf(
        oldText, first + oldText.length,
      ) !== -1) {
        return call.finish({
          error: "old_text is ambiguous within the selected fact.",
        });
      }

      const next = (
        original.slice(0, first) +
        content +
        original.slice(first + oldText.length)
      ).trim();

      if (next.length > MAX_FACT_CHARS) {
        return call.finish({
          error: "Edited fact exceeds 10000 characters.",
        });
      }

      if (next === original) {
        return call.finish({ ok: true, outcome: "unchanged" });
      }

      const result = await writeFact(
        ctx,
        call,
        next ? "replace" : "delete",
        match.id,
        next || null,
        match.revision,
      );

      if (result.status === 409 && attempt < 3) {
        return call.finish({
          error: "Memory revision or effect conflict; no automatic retargeting",
        });
      }

      return call.finish(validResult(result));
    }

    return call.finish({
      error: "Private memory changed concurrently; retry the request.",
    });
  } catch (error) {
    return call.finish({
      error: error instanceof Error
        ? error.message
        : "Mem0 private-memory operation failed",
    });
  }
}
