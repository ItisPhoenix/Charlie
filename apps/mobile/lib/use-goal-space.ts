import { useFocusEffect } from "expo-router";
import { useCallback, useState } from "react";
import { selectedSpaceId } from "./api";
import { selectSpaceAcrossOrganizations } from "./organizations";

/**
 * A goal notification carries its Space id. Never render a goal from another
 * Space as if it were in the one currently selected: switch first, then show
 * it. The RPC itself is also pinned to that Space by `rpcQuery`.
 */
export function useGoalSpace(spaceId?: string) {
  const [ready, setReady] = useState(!spaceId || spaceId === selectedSpaceId());
  useFocusEffect(
    useCallback(() => {
      if (!spaceId || spaceId === selectedSpaceId()) {
        setReady(true);
        return;
      }
      let cancelled = false;
      setReady(false);
      void selectSpaceAcrossOrganizations(spaceId).then((switched) => {
        if (cancelled) return;
        setReady(switched && selectedSpaceId() === spaceId);
      });
      return () => {
        cancelled = true;
      };
    }, [spaceId]),
  );
  return ready;
}
