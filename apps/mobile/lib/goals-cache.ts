import { queryClient } from "./query";

/** Goal reads are keyed by server, session and Space before the RPC path. */
export function invalidateGoalQueries() {
  return queryClient.invalidateQueries({
    predicate: (query) => {
      const proc = query.queryKey[3];
      return typeof proc === "string" && proc.startsWith("charlieGoals/");
    },
  });
}
