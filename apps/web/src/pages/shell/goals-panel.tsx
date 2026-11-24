import { useState } from "react";
import { useGoalsController } from "../../lib/goals-view";
import { GoalsView } from "../GoalsPage";

/** Chief's fifth panel tab: the same owner-scoped Goals view as the full page. */
export function GoalsPanel({ initialGoalId }: { initialGoalId?: string }) {
  const [selectedId, setSelectedId] = useState<string | null>(initialGoalId ?? null);
  const view = useGoalsController({ selectedGoalId: selectedId, onSelectGoal: setSelectedId });
  return (
    <div data-testid="goals-panel" className="min-h-0 flex-1 overflow-y-auto px-3 pb-4">
      <GoalsView {...view} />
    </div>
  );
}
