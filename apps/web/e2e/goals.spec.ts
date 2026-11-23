import { expect, test } from "@playwright/test";
import { captureScreenshot, completeOnboarding, signup } from "./helpers";

test("goals screen opens for an owner", async ({ page }, testInfo) => {
  const stamp = Date.now();
  await signup(page, `goals-${stamp}@rakazo.test`, "password12", "Goals");
  await completeOnboarding(page);
  await page.goto("/app/goals");
  await expect(page.getByTestId("goal-list")).toBeVisible();
  await captureScreenshot(page, testInfo, "goals-list");
});
