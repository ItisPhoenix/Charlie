import { useQuery } from "@tanstack/react-query";
import { Stack, useFocusEffect, useLocalSearchParams, useRouter } from "expo-router";
import { useCallback } from "react";
import { Alert, StyleSheet, Text, View } from "react-native";
import { GlassIconButton } from "../components/glass-icon-button";
import { GoalDetailContent } from "../components/goal-views";
import { NativeActionButton } from "../components/native-action-button";
import { rpc } from "../lib/api";
import type { GoalNode } from "../lib/goals";
import { invalidateGoalQueries } from "../lib/goals-cache";
import { useI18n } from "../lib/i18n";
import { native, useThemedStyles } from "../lib/native";
import { queryClient, rpcQuery } from "../lib/query";
import { useGoalSpace } from "../lib/use-goal-space";
import { errorText } from "../lib/user-error";

/** One durable goal: progress, tasks, dependencies, history and owner controls. */
export default function GoalDetail() {
  const { t } = useI18n();
  const router = useRouter();
  const styles = useThemedStyles(createStyles);
  const { goalId = "", spaceId } = useLocalSearchParams<{ goalId?: string; spaceId?: string }>();
  const ready = useGoalSpace(spaceId) && Boolean(goalId);
  const detail = useQuery(
    {
      ...rpcQuery("charlieGoals/get", { goalId }, spaceId),
      enabled: ready,
      refetchInterval: 15_000,
    },
    queryClient,
  );
  useFocusEffect(
    useCallback(() => {
      if (ready) void detail.refetch();
    }, [detail.refetch, ready]),
  );

  const refresh = () => void detail.refetch();
  const navigate = (pathname: string, params: Record<string, string>) =>
    router.push({ pathname, params: { ...params, ...(spaceId ? { spaceId } : {}) } });

  async function mutate(proc: "pause" | "resume" | "cancel", title: string) {
    try {
      if (proc === "pause") await rpc("charlieGoals/pause", { goalId });
      else if (proc === "resume") await rpc("charlieGoals/resume", { goalId });
      else await rpc("charlieGoals/cancel", { goalId });
      void invalidateGoalQueries();
      refresh();
    } catch (cause) {
      Alert.alert(title, errorText(cause, t("Try again.")));
    }
  }

  function confirm(proc: "pause" | "resume" | "cancel") {
    const title = t("{action} goal?", {
      action: t(proc === "pause" ? "Pause" : proc === "resume" ? "Resume" : "Cancel"),
    });
    const message =
      proc === "cancel"
        ? t("Cancellation stops new work and leaves in-flight effects uncertain.")
        : t("This changes dispatch for this goal only.");
    Alert.alert(title, message, [
      { text: t("Not now"), style: "cancel" },
      {
        text: t(proc === "pause" ? "Pause" : proc === "resume" ? "Resume" : "Cancel goal"),
        style: proc === "cancel" ? "destructive" : "default",
        onPress: () => void mutate(proc, t("Could not update goal")),
      },
    ]);
  }

  const actions = () =>
    Alert.alert(t("Goal actions"), detail.data?.status ?? t("Goal"), [
      { text: t("Pause"), onPress: () => confirm("pause") },
      { text: t("Resume"), onPress: () => confirm("resume") },
      { text: t("Cancel goal…"), style: "destructive", onPress: () => confirm("cancel") },
      { text: t("Close"), style: "cancel" },
    ]);

  const error = detail.error ? errorText(detail.error, t("Goal is unavailable.")) : null;
  const goal = detail.data;
  return (
    <>
      <Stack.Screen
        options={{
          headerRight: () => (
            <GlassIconButton
              accessibilityLabel={t("Goal actions")}
              ios="ellipsis"
              android="ellipsis-vertical"
              color={native.label}
              onPress={actions}
            />
          ),
        }}
      />
      {goal ? (
        <GoalDetailContent
          goal={{
            objective: goal.objective,
            status: goal.status,
            updatedAt: goal.updatedAt,
            nodes: goal.nodes as GoalNode[],
            events: goal.events.map((event) => ({
              seq: event.seq,
              type: event.type,
              createdAt: event.createdAt,
            })),
          }}
          busy={detail.isFetching}
          onRefresh={refresh}
          onOpenEvidence={(runId) => navigate("/goal-evidence", { goalId, runId })}
          onVerify={(node) =>
            navigate("/goal-review", { goalId, nodeKey: node.key, runId: node.runId ?? "" })
          }
          onRetry={(node) =>
            Alert.alert(t("Retry task?"), t("This starts a new generation of the failed task."), [
              { text: t("Not now"), style: "cancel" },
              {
                text: t("Retry task"),
                onPress: () => {
                  void rpc("charlieGoals/retryNode", { goalId, nodeKey: node.key })
                    .then(refresh)
                    .catch((cause) => Alert.alert(t("Could not retry task"), errorText(cause)));
                },
              },
            ])
          }
        />
      ) : (
        <View style={styles.state}>
          <Text accessibilityRole={error ? "alert" : undefined}>{error ?? t("Loading goal…")}</Text>
          {error ? <NativeActionButton label={t("Try again")} onPress={refresh} /> : null}
        </View>
      )}
    </>
  );
}

function createStyles() {
  return StyleSheet.create({
    state: { flex: 1, alignItems: "center", justifyContent: "center", gap: 12, padding: 24 },
  });
}
