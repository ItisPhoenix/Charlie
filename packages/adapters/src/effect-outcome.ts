// The shared implementation lives in @rakazo/core so database goal checks and
// adapter-side effect settlement classify results identically.

export type { EffectOutcome } from "@rakazo/core";
export {
  effectOutcome,
  replayEffectResult,
  storeEffectOutcome,
} from "@rakazo/core";
