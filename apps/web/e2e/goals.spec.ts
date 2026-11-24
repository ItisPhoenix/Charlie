import { expect, test } from "@playwright/test";
import { captureScreenshot, completeOnboarding, openBotPanelTab, rpc, signup } from "./helpers";

const SUMMARY =
  "The owner opened the persisted Run evidence, read the actual tool result summary and the artifact preview, compared the observed journal entry with the written verification criteria, and confirmed the reported result is fully supported.";

type SeededGoal = { goalId: string; collectRunId: string; brokenRunId: string; botId: string };
const LARGE_MARKER = "END_OF_FULL_ARTIFACT";
type DispatchedRetry = { runId: string; generation: number };
type RunEvidence = { runId: string; effects: Array<{ outcome: string }> };
type CreatedArtifact = { id: string };

async function fixture<T>(page: import("@playwright/test").Page, data: unknown): Promise<T> {
  const api = process.env.API_URL ?? "http://127.0.0.1:3110";
  const response = await page.request.post(`${api}/__e2e/goals`, { data });
  if (!response.ok())
    throw new Error(`goal fixture failed (${response.status()}): ${await response.text()}`);
  return (await response.json()) as T;
}

test("owner inspects real run evidence, verifies a node and retries a failed node", async ({
  page,
}, testInfo) => {
  const email = `goals-${Date.now()}@rakazo.test`;
  await signup(page, email, "password12", "Goals");
  await completeOnboarding(page);
  await page.goto("/app/goals");
  await expect(page.getByTestId("goal-list")).toBeVisible();
  await captureScreenshot(page, testInfo, "goals-list");

  const seeded = await fixture<SeededGoal>(page, { email, action: "seed" });
  // The artifact is created through the product's own secure upload path, then
  // tied to the synthetic Run by the test-only fixture. Bytes are synthetic.
  const artifact = await rpc<CreatedArtifact>(page, "artifacts/create", {
    botId: seeded.botId,
    name: "journal.txt",
    mimeType: "text/plain",
    contentBase64: Buffer.from("Synthetic journal line 1\nSynthetic journal line 2\n").toString(
      "base64",
    ),
  });
  const largeArtifact = await rpc<CreatedArtifact>(page, "artifacts/create", {
    botId: seeded.botId,
    name: "large-journal.txt",
    mimeType: "text/plain",
    contentBase64: Buffer.from(`${"y".repeat(70_000)}${LARGE_MARKER}`).toString("base64"),
  });
  for (const artifactId of [artifact.id, largeArtifact.id]) {
    await fixture(page, {
      email,
      action: "attachArtifact",
      goalId: seeded.goalId,
      runId: seeded.collectRunId,
      artifactId,
    });
  }
  await page.reload();
  await expect(page.getByTestId("goal-row")).toHaveCount(1);
  await page.getByTestId("goal-row").getByRole("button").click();
  await expect(page.getByTestId("goal-detail")).toBeVisible();
  await expect(page.getByTestId("goal-pause-reason")).toHaveText("terminal_node_blocker");

  // Actual persisted Run evidence is available before any review action.
  await page.getByTestId("node-evidence-open-collect").click();
  const inspected = page.getByTestId("node-run-evidence");
  await expect(inspected.getByTestId("node-run-evidence-output")).toContainText(
    "nightly job finished at 03:14 UTC",
  );
  await expect(inspected.getByTestId("node-run-evidence-tool-step")).toContainText(
    "Read synthetic journal",
  );
  await expect(inspected.getByTestId("node-run-evidence-artifact").first()).toContainText(
    "journal.txt",
  );
  await expect(inspected.getByTestId("node-run-evidence-effect")).toContainText("success");
  await expect(inspected.getByTestId("node-run-evidence-effect")).toContainText(
    "Read 42 journal lines",
  );
  await expect(inspected.getByTestId("node-run-evidence-incomplete")).toHaveCount(0);
  await inspected
    .locator(`[data-testid="node-run-evidence-artifact-preview"][data-artifact="${artifact.id}"]`)
    .click();
  await expect(inspected.getByTestId("node-run-evidence-artifact-preview-text")).toContainText(
    "Synthetic journal line 1",
  );
  await captureScreenshot(page, testInfo, "goals-run-evidence");
  await page.keyboard.press("Escape");
  await expect(inspected).toBeHidden();

  // Written summary plus an explicit confirmation; the evidence is reloaded in the dialog.
  await page.getByRole("button", { name: "Review evidence" }).click();
  const reviewEvidence = page.getByTestId("review-run-evidence");
  await expect(reviewEvidence.getByTestId("review-run-evidence-output")).toContainText(
    "nightly job finished at 03:14 UTC",
  );
  const submit = page.getByTestId("review-submit");
  await expect(submit).toBeDisabled();
  await page.getByTestId("review-summary").fill(SUMMARY);

  // A truncated preview is explicit, and confirmation stays blocked until the
  // owner opens the full artifact through the authorized full-read path.
  await reviewEvidence
    .locator(
      `[data-testid="review-run-evidence-artifact-preview"][data-artifact="${largeArtifact.id}"]`,
    )
    .click();
  await expect(
    reviewEvidence.getByTestId("review-run-evidence-artifact-preview-truncated"),
  ).toBeVisible();
  await expect(submit).toBeDisabled();
  await reviewEvidence.getByTestId("review-run-evidence-artifact-full").click();
  await expect(
    reviewEvidence.getByTestId("review-run-evidence-artifact-full-loaded"),
  ).toBeVisible();
  await expect(
    reviewEvidence.getByTestId("review-run-evidence-artifact-preview-text"),
  ).toContainText(LARGE_MARKER);

  await page.getByTestId("review-confirm-checkbox").check();
  await expect(submit).toBeEnabled();
  await submit.click();
  await expect(page.getByTestId("node-status-collect")).toHaveText("verified");
  await captureScreenshot(page, testInfo, "goals-owner-review");

  // A genuinely failed node is retried with an explicit owner confirmation.
  await page
    .getByTestId("goal-node")
    .filter({ hasText: "broken" })
    .getByRole("button", { name: "Retry task" })
    .click();
  await page.getByRole("alertdialog").getByRole("button", { name: "Retry task" }).click();
  await expect(page.getByTestId("node-status-broken")).toHaveText("pending");

  // The fixture simulates the worker's subsequent dispatch of generation 2.
  const dispatched = await fixture<DispatchedRetry>(page, {
    email,
    action: "dispatchRetry",
    goalId: seeded.goalId,
  });
  expect(dispatched.generation).toBe(2);
  expect(dispatched.runId).not.toBe(seeded.brokenRunId);

  await page.reload();
  await page.getByTestId("goal-row").getByRole("button").click();
  await expect(page.getByTestId("goal-detail")).toBeVisible();
  const retriedNode = page.getByTestId("goal-node").filter({ hasText: "broken" });
  await expect(retriedNode).toContainText("Generation 2");
  await expect(page.getByTestId("node-run-broken")).toHaveText(dispatched.runId);

  // The previous Run and its effect outcomes remain readable in history.
  const previous = await rpc<RunEvidence>(page, "charlieGoals/runEvidence", {
    goalId: seeded.goalId,
    runId: seeded.brokenRunId,
  });
  expect(previous.runId).toBe(seeded.brokenRunId);
  expect(previous.effects.some((effect) => effect.outcome === "success")).toBe(true);
  await captureScreenshot(page, testInfo, "goals-retry-generation");
});

test("Chief opens the Goals panel from chat and keeps the tab after reload", async ({
  page,
}, testInfo) => {
  const email = `goals-panel-${Date.now()}@rakazo.test`;
  await signup(page, email, "password12", "Goals Panel");
  await completeOnboarding(page);
  const seeded = await fixture<SeededGoal>(page, { email, action: "seed", chief: true });
  await page.goto(`/app/${seeded.botId}`);

  // One click from Chief's chat opens the fifth panel tab.
  await page.getByTestId("chief-goals-trigger").click();
  await expect(page.getByRole("tab", { name: "Goals" })).toHaveAttribute("aria-selected", "true");
  await expect(page.getByTestId("goals-panel")).toBeVisible();
  await expect(page.getByTestId("goals-panel").getByTestId("goal-row")).toHaveCount(1);
  await expect(page.getByTestId("goals-panel").getByTestId(/^goal-attention-/)).toBeVisible();
  await captureScreenshot(page, testInfo, "goals-chief-panel");

  // Detail opens inside the panel, without leaving the chat.
  await page.getByTestId("goals-panel").getByTestId("goal-row").getByRole("button").click();
  await expect(page.getByTestId("goals-panel").getByTestId("goal-detail")).toBeVisible();
  await expect(page.getByTestId("goals-panel").getByTestId("goal-pause-reason")).toHaveText(
    "terminal_node_blocker",
  );

  await page.reload();
  await openBotPanelTab(page, "Goals");
  await expect(page.getByTestId("goals-panel")).toBeVisible();
  await expect(page.getByTestId("goals-panel").getByTestId("goal-row")).toHaveCount(1);
});
