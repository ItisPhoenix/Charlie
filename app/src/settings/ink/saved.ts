import { createContext, useContext } from "react";

/** Settings pages call this after a change is saved so the shell can flash the Saved tick. */
export const SavedContext = createContext<() => void>(() => undefined);

export function useSaved(): () => void {
  return useContext(SavedContext);
}
