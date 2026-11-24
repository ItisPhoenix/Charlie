import { Stack, useLocalSearchParams, useRouter } from "expo-router";
import { useState } from "react";
import { GoalRefusalForm } from "../components/goal-views";
import { rpc } from "../lib/api";
import { invalidateGoalQueries } from "../lib/goals-cache";
import { useI18n } from "../lib/i18n";
import { useGoalSpace } from "../lib/use-goal-space";
import { errorText } from "../lib/user-error";

/** Audited refusal reconciliation, bound to the evidence digest the owner inspected. */
export default function GoalRefusal() {
  const { t } = useI18n();
  const router = useRouter();
  const {
    goalId = "",
    runId = "",
    effectId = "",
    digest = "",
    spaceId,
  } = useLocalSearchParams<{
    goalId?: string;
    runId?: string;
    effectId?: string;
    digest?: string;
    spaceId?: string;
  }>();
  const ready = useGoalSpace(spaceId);
  const [note, setNote] = useState("");
  const [confirmed, setConfirmed] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  async function submit() {
    if (!ready || !confirmed || note.trim().length < 20 || !/^[a-f0-9]{64}$/.test(digest)) return;
    setBusy(true);
    setError(null);
    try {
      await rpc("charlieGoals/reconcileRefusal", {
        goalId,
        runId,
        effectId,
        evidenceDigest: digest,
        note,
        confirmed: true,
      });
      void invalidateGoalQueries();
      router.back();
    } catch (cause) {
      setError(errorText(cause, t("The refusal could not be reconciled.")));
    } finally {
      setBusy(false);
    }
  }

  return (
    <>
      <Stack.Screen options={{ title: t("Reconcile refusal") }} />
      <GoalRefusalForm
        busy={busy}
        note={note}
        confirmed={confirmed}
        error={error}
        onNote={setNote}
        onConfirmed={setConfirmed}
        onSubmit={() => void submit()}
      />
    </>
  );
}
