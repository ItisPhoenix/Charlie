import { Stack, useLocalSearchParams, useRouter } from "expo-router";
import { useState } from "react";
import { GoalReviewForm } from "../components/goal-views";
import { rpc } from "../lib/api";
import { invalidateGoalQueries } from "../lib/goals-cache";
import { useI18n } from "../lib/i18n";
import { useGoalSpace } from "../lib/use-goal-space";
import { errorText } from "../lib/user-error";

/** Explicit owner verification: the server rechecks evidence completeness and digest. */
export default function GoalReview() {
  const { t } = useI18n();
  const router = useRouter();
  const {
    goalId = "",
    nodeKey = "",
    runId = "",
    spaceId,
  } = useLocalSearchParams<{
    goalId?: string;
    nodeKey?: string;
    runId?: string;
    spaceId?: string;
  }>();
  const ready = useGoalSpace(spaceId);
  const [summary, setSummary] = useState("");
  const [inspected, setInspected] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  async function submit() {
    if (!ready || !inspected || summary.trim().length < 80) return;
    setBusy(true);
    setError(null);
    try {
      await rpc("charlieGoals/ownerReview", { goalId, nodeKey, runId, evidenceSummary: summary });
      void invalidateGoalQueries();
      router.back();
    } catch (cause) {
      setError(errorText(cause, t("Owner verification could not be saved.")));
    } finally {
      setBusy(false);
    }
  }

  return (
    <>
      <Stack.Screen options={{ title: t("Review evidence") }} />
      <GoalReviewForm
        busy={busy}
        summary={summary}
        inspected={inspected}
        error={error}
        onSummary={setSummary}
        onInspected={setInspected}
        onSubmit={() => void submit()}
      />
    </>
  );
}
