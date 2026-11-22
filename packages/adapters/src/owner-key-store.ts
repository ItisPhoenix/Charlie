/** Trusted store for enrolled owner-authorization public keys (no TOFU). */
import { lstatSync, readFileSync } from "node:fs";
import { dirname } from "node:path";

/** Fixed production stores; process.env must never redirect them. */
export const DEFAULT_OWNER_KEYS_PATH = "/etc/charlie/owner-authority-keys.json";
export const DEFAULT_OWNER_SESSION_KEYS_PATH = "/etc/charlie/owner-session-keys.json";

export interface TrustStoreStat {
  isSymbolicLink: boolean;
  isFile: boolean;
  isDirectory: boolean;
  groupOrWorldWritable: boolean;
}

/** Injectable fs surface so isolated tests need no real protected path. */
export interface TrustStoreFs {
  stat(path: string): TrustStoreStat;
  readFileUtf8(path: string): string;
}

const hostFs: TrustStoreFs = {
  stat(path) {
    const st = lstatSync(path);
    return {
      isSymbolicLink: st.isSymbolicLink(),
      isFile: st.isFile(),
      isDirectory: st.isDirectory(),
      // Windows ACLs are not represented in POSIX mode bits.
      groupOrWorldWritable: process.platform !== "win32" && (st.mode & 0o022) !== 0,
    };
  },
  readFileUtf8: (path) => readFileSync(path, "utf8"),
};

/** Reject symlinks and group/world-writable path components before trusting a store. */
function assertSafeStorePath(path: string, fs: TrustStoreFs): void {
  const file = fs.stat(path);
  if (file.isSymbolicLink || !file.isFile || file.groupOrWorldWritable) {
    throw new Error("unsafe owner trust store file");
  }
  let dir = dirname(path);
  for (;;) {
    const entry = fs.stat(dir);
    if (entry.isSymbolicLink || !entry.isDirectory || entry.groupOrWorldWritable) {
      throw new Error("unsafe owner trust store directory");
    }
    const parent = dirname(dir);
    if (parent === dir) break;
    dir = parent;
  }
}

function parseKeyMap(raw: string): Record<string, string> {
  const data = JSON.parse(raw) as { keys?: Record<string, unknown> };
  const keys = data?.keys;
  if (!keys || typeof keys !== "object" || Array.isArray(keys)) return {};
  return Object.fromEntries(
    Object.entries(keys).filter((entry): entry is [string, string] =>
      typeof entry[0] === "string" && typeof entry[1] === "string" && Boolean(entry[1])),
  );
}

/** Test-only explicit path reader; production callers use the fixed-path loaders. */
export function loadEnrolledOwnerKeysFromPath(path: string, fs: TrustStoreFs = hostFs): Record<string, string> {
  try {
    assertSafeStorePath(path, fs);
    return parseKeyMap(fs.readFileUtf8(path));
  } catch {
    return {};
  }
}

export interface OwnerTrustStoreDeps {
  /** Test-only fs injection; never sourced from process.env. */
  fs?: TrustStoreFs;
}

/** Missing or malformed stores fail closed (empty map); issuer metadata is not a verification input. */
export function loadEnrolledOwnerKeys(deps: OwnerTrustStoreDeps = {}): Record<string, string> {
  return loadEnrolledOwnerKeysFromPath(DEFAULT_OWNER_KEYS_PATH, deps.fs ?? hostFs);
}

/** Enrolled owner-run session keys as a flat `{kid: publicKey}` map (fail closed). */
export function loadEnrolledOwnerSessionKeys(deps: OwnerTrustStoreDeps = {}): Record<string, string> {
  return loadEnrolledOwnerKeysFromPath(DEFAULT_OWNER_SESSION_KEYS_PATH, deps.fs ?? hostFs);
}

/** Caller-supplied key maps are development-only; production uses the enrolled store. */
export function allowCallerSuppliedKeys(env: NodeJS.ProcessEnv = process.env): boolean {
  return env.NODE_ENV === "development" && env.CHARLIE_ENV !== "production";
}
