import { createHash, createHmac } from "node:crypto";
import { readFileSync } from "node:fs";
import type { AdapterContext } from "@rakazo/adapter-kit";

type Identity = {
  runId: string;
  threadId: string;
  runBotId: string;
  botId: string;
  botSpaceId: string;
  context: AdapterContext;
  ownerStartedRun: boolean;
  trigger: string;
  groupId: string | null;
};

type Result =
  | { ok: true; path: string; revision: number }
  | { error: string };

const BASE =
  (process.env.CHARLIE_MEM0_GATEWAY_URL?.trim() || "http://gateway:18744")
    .replace(/\/+$/, "");
const SECRET_FILE = "/run/secrets/charlie-mem0-gateway";

function encode(value: unknown): string {
  return Buffer.from(JSON.stringify(value)).toString("base64url");
}

function signedToken(
  context: AdapterContext,
  botId: string,
  write: boolean,
): string {
  if (
    !botId ||
    !context.botId ||
    !context.spaceId ||
    context.botId !== botId
  ) {
    throw new Error("Mem0 authenticated agent identity is unavailable");
  }

  const key = readFileSync(SECRET_FILE, "utf8").trim();
  if (!/^[0-9a-f]{64}$/i.test(key)) {
    throw new Error("Mem0 signing secret unavailable");
  }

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
      shared_write: write,
    }),
  ].join(".");

  const signature = createHmac(
    "sha256",
    Buffer.from(key, "hex"),
  ).update(message).digest("base64url");

  return message + "." + signature;
}

async function documentCall(
  endpoint: "/v1/document/read" | "/v1/document/save",
  body: Record<string, unknown>,
  identity: Identity,
): Promise<{ status: number; value: Record<string, unknown> }> {
  const response = await fetch(BASE + endpoint, {
    method: "POST",
    headers: {
      "Content-Type": "application/json",
      Authorization: "Bearer " + signedToken(
        identity.context,
        identity.botId,
        endpoint === "/v1/document/save",
      ),
    },
    body: JSON.stringify(body),
    redirect: "error",
    signal: AbortSignal.any([
      identity.context.signal,
      AbortSignal.timeout(30000),
    ]),
  });

  const parsed: unknown = await response.json();
  if (!parsed || typeof parsed !== "object" || Array.isArray(parsed)) {
    throw new Error("Invalid Mem0 document response");
  }

  return {
    status: response.status,
    value: parsed as Record<string, unknown>,
  };
}

export async function mem0SaveSharedDocument(
  identity: Identity,
  path: string,
  content: string,
): Promise<Result> {
  // Require owner-originated, non-group execution.
  // This is worker-side defense in depth; gateway-side
  // independent authority remains a separate deployment gate.
  if (
    identity.ownerStartedRun !== true ||
    (identity.trigger !== "user" &&
     identity.trigger !== "follow_up") ||
    identity.groupId !== null
  ) {
    return { error: "Shared memory write requires a direct owner run" };
  }

  // All identifiers originate from the trusted Rakazo run,
  // never from model-authored tool arguments.
  if (
    !identity.runId ||
    !identity.threadId ||
    identity.runBotId !== identity.botId ||
    identity.botSpaceId !== identity.context.spaceId ||
    !identity.botId ||
    !identity.context.botId ||
    !identity.context.spaceId ||
    identity.context.botId !== identity.botId
  ) {
    return { error: "Mem0 run identity mismatch" };
  }

  if (
    !/^[A-Za-z0-9_./-]{1,512}$/.test(path) ||
    path.split("/").some((part) => !part || part === "." || part === "..")
  ) {
    return { error: "Invalid shared memory path" };
  }

  if (content.length > 20000) {
    return { error: "Shared document exceeds the current per-write limit" };
  }

  try {
    const previous = await documentCall(
      "/v1/document/read", { path }, identity,
    );

    let revision = 0;

    if (previous.status === 200 && previous.value.ok === true) {
      if (
        typeof previous.value.revision !== "number" ||
        !Number.isSafeInteger(previous.value.revision) ||
        previous.value.revision < 1 ||
        typeof previous.value.content !== "string"
      ) {
        throw new Error("Invalid document revision or content");
      }

      revision = previous.value.revision;

      // Repeated writes of identical content are already satisfied.
      if (previous.value.content === content) {
        return { ok: true, path, revision };
      }
    } else if (previous.status !== 404) {
      return { error: "Mem0 document read refused or unavailable" };
    }

    // Deterministic operation key for exact request retries.
    const operationId = createHash("sha256")
      .update(JSON.stringify([
        identity.runId,
        identity.threadId,
        identity.botId,
        path,
        content,
        revision,
      ]))
      .digest("hex");

    const written = await documentCall(
      "/v1/document/save",
      {
        path,
        content,
        expected_revision: revision,
        operation_id: operationId,
      },
      identity,
    );

    if (written.status === 409) {
      return { error: "Shared memory revision conflict; retry the operation" };
    }

    if (
      written.status !== 200 ||
      written.value.ok !== true ||
      typeof written.value.revision !== "number" ||
      !Number.isSafeInteger(written.value.revision)
    ) {
      return { error: "Mem0 document write failed; no legacy fallback" };
    }

    return {
      ok: true,
      path,
      revision: written.value.revision,
    };
  } catch {
    return { error: "Mem0 document gateway unavailable; no legacy fallback" };
  }
}
