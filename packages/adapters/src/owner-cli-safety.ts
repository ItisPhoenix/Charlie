/** Production safety gates for the owner-authority CLI. */
import { ownerRunOrigin } from "./owner-run-session.js";

export { ownerRunOrigin, authorizeOwnerRunOrigin } from "./owner-run-session.js";

export function assertProductionBypassDisabled(
  argv: readonly string[] = process.argv,
  env: NodeJS.ProcessEnv = process.env,
  runOrigin?: "owner" | "agent" | "background" | "channel",
): void {
  const bypass = argv.includes("--allow-unverified-owner") || env.CHARLIE_ALLOW_UNVERIFIED_OWNER === "1";
  if (!bypass) return;
  // An agent/background/channel execution may never invoke an administrative
  // bypass, even inside an explicitly development-labelled environment.
  if (runOrigin && runOrigin !== "owner") {
    throw new Error("verification bypass is forbidden for non-owner-originated execution");
  }
  // Default is production: a bypass is only legal with an explicit development
  // environment declaration. NODE_ENV unset must never fail open.
  const explicitlyDevelopment = env.NODE_ENV === "development" || env.CHARLIE_DEV_UNVERIFIED_ALLOWED === "1";
  if (!explicitlyDevelopment) {
    throw new Error("insecure owner-verification bypass is forbidden outside explicit development");
  }
}
