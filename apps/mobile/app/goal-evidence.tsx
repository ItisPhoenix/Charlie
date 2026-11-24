import type { RpcOutput } from "@rakazo/contracts";
import { useQuery } from "@tanstack/react-query";
import { Stack, useLocalSearchParams, useRouter } from "expo-router";
import { useState } from "react";
import { Alert } from "react-native";
import { GoalEvidenceContent } from "../components/goal-views";
import { rpc } from "../lib/api";
import { invalidateGoalQueries } from "../lib/goals-cache";
import { useI18n } from "../lib/i18n";
import { queryClient, rpcQuery } from "../lib/query";
import { useGoalSpace } from "../lib/use-goal-space";
import { errorText } from "../lib/user-error";

type Evidence = RpcOutput<"charlieGoals/runEvidence">;

/** Read-only inspection of the persisted Run that backs one owner review. */
export default function GoalEvidence() {
  const { t } = useI18n();
  const router = useRouter();
  const {
    goalId = "",
    runId = "",
    spaceId,
  } = useLocalSearchParams<{
    goalId?: string;
    runId?: string;
    spaceId?: string;
  }>();
  const ready = useGoalSpace(spaceId) && Boolean(goalId && runId);
  const evidence = useQuery(
    { ...rpcQuery("charlieGoals/runEvidence", { goalId, runId }, spaceId), enabled: ready },
    queryClient,
  );
  const [older, setOlder] = useState<Evidence[]>([]);
  const [preview, setPreview] = useState<{
    name: string;
    text: string;
    truncated?: boolean;
  } | null>(null);
  const [busy, setBusy] = useState(false);
  const pages = evidence.data ? [evidence.data, ...older] : [];
  const last = pages.at(-1);
  const cursor = last?.cursors;
  const hasOlder = Boolean(cursor?.messages || cursor?.effects || cursor?.artifacts);

  const view = {
    status: evidence.data?.status ?? "",
    complete: pages.every((page) => page.complete),
    messages: pages.flatMap((page) => page.messages),
    effects: pages.flatMap((page) => page.effects),
    artifacts: pages.flatMap((page) => page.artifacts),
  };

  async function inspect(artifactId: string, full: boolean) {
    setBusy(true);
    try {
      if (full) {
        const result = await rpc("charlieGoals/fullArtifactEvidence", {
          goalId,
          runId,
          artifactId,
        });
        if (!result.ok) {
          Alert.alert(t("Full text unavailable"), result.reason ?? t("Unsupported artifact."));
          return;
        }
        setPreview({ name: artifactId, text: result.text });
        void invalidateGoalQueries();
        return;
      }
      const result = await rpc("charlieGoals/artifactEvidence", { goalId, runId, artifactId });
      setPreview({ name: result.name, text: result.text, truncated: result.truncated });
    } catch (cause) {
      Alert.alert(t("Could not inspect artifact"), errorText(cause));
    } finally {
      setBusy(false);
    }
  }

  async function loadOlder() {
    if (!last) return;
    setBusy(true);
    try {
      const page = await rpc("charlieGoals/runEvidence", {
        goalId,
        runId,
        ...(cursor?.messages ? { messageCursor: cursor.messages } : {}),
        ...(cursor?.effects ? { effectCursor: cursor.effects } : {}),
        ...(cursor?.artifacts ? { artifactCursor: cursor.artifacts } : {}),
      });
      setOlder((current) => [...current, page]);
    } catch (cause) {
      Alert.alert(t("Could not load older evidence"), errorText(cause));
    } finally {
      setBusy(false);
    }
  }

  const error = evidence.error ? errorText(evidence.error, t("Evidence is unavailable.")) : null;
  return (
    <>
      <Stack.Screen options={{ title: t("Run evidence") }} />
      <GoalEvidenceContent
        evidence={view}
        error={error}
        busy={busy || evidence.isFetching}
        onRefresh={() => void evidence.refetch()}
        onOlder={hasOlder ? () => void loadOlder() : undefined}
        onPreview={(artifactId) => void inspect(artifactId, false)}
        onFull={(artifactId) => void inspect(artifactId, true)}
        onReconcile={(effect) =>
          router.push({
            pathname: "/goal-refusal",
            params: {
              goalId,
              runId,
              effectId: effect.id,
              digest: effect.evidenceDigest,
              ...(spaceId ? { spaceId } : {}),
            },
          })
        }
        preview={preview}
      />
    </>
  );
}
