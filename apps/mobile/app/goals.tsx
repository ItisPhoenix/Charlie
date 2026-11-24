import { useQuery } from "@tanstack/react-query";
import { Stack, useFocusEffect, useLocalSearchParams, useRouter } from "expo-router";
import { useCallback } from "react";
import { GoalListContent } from "../components/goal-views";
import { useI18n } from "../lib/i18n";
import { queryClient, rpcQuery } from "../lib/query";
import { useGoalSpace } from "../lib/use-goal-space";
import { errorText } from "../lib/user-error";

/** Native owner-facing goal index. The RPC client pins every read to the Space. */
export default function Goals() {
  const { t } = useI18n();
  const router = useRouter();
  const { spaceId } = useLocalSearchParams<{ spaceId?: string }>();
  const ready = useGoalSpace(spaceId);
  const list = useQuery(
    {
      ...rpcQuery("charlieGoals/list", undefined, spaceId),
      enabled: ready,
      refetchInterval: 15_000,
    },
    queryClient,
  );
  useFocusEffect(
    useCallback(() => {
      if (ready) void list.refetch();
    }, [list.refetch, ready]),
  );
  const error = list.error ? errorText(list.error, t("Goals are unavailable.")) : null;
  return (
    <>
      <Stack.Screen options={{ title: t("Goals") }} />
      <GoalListContent
        goals={list.data?.goals ?? []}
        busy={!ready || list.isFetching}
        error={error}
        onRefresh={() => void list.refetch()}
        onOpen={(goalId) =>
          router.push({
            pathname: "/goal",
            params: { goalId, ...(spaceId ? { spaceId } : {}) },
          })
        }
      />
    </>
  );
}
