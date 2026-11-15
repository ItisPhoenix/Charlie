import { Trans } from "@lingui/react/macro";
import type { MessageBlock } from "@rakazo/contracts";
import { BookOpen, CheckCircle2 } from "lucide-react";

type SkillChangeBlock = Extract<MessageBlock, { kind: "skill_change" }>;

/** Chat-only, durable acknowledgement of a committed skill write. Never a push banner. */
export function SkillChangeCard({ block }: { block: SkillChangeBlock }) {
  return (
    <div
      data-testid="skill-change-card"
      className="w-[340px] max-w-full rounded-[18px] border border-border bg-muted px-4 py-3 text-foreground"
    >
      <div className="flex items-center gap-2 text-body-sm font-medium text-muted-foreground">
        <BookOpen aria-hidden="true" className="h-4 w-4 shrink-0" />
        {block.action === "created" ? (
          <Trans>New skill created</Trans>
        ) : (
          <Trans>Skill updated</Trans>
        )}
      </div>
      <div className="mt-2 break-words text-body-lg font-semibold" dir="auto">
        {block.name}
      </div>
      {block.description ? (
        <p className="mt-1 break-words text-body-sm text-muted-foreground" dir="auto">
          {block.description}
        </p>
      ) : null}
      <div className="mt-3 flex items-center gap-2 text-body-sm text-muted-foreground">
        <CheckCircle2 aria-hidden="true" className="h-4 w-4 shrink-0" />
        <span>
          {block.background ? (
            <Trans>Saved from background learning</Trans>
          ) : (
            <Trans>Saved in this space</Trans>
          )}
        </span>
      </div>
    </div>
  );
}
