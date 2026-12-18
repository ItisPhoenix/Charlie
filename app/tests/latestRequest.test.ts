import { describe, expect, it } from "vitest";
import { invalidateRequest, isLatestRequest, startRequest } from "../src/ui/latestRequest";

describe("latest request guard", () => {
  it("stale_model_list_is_ignored", async () => {
    const sequence = { current: 0 };
    const applied: string[][] = [];
    let finishOld: (list: string[]) => void = () => undefined;
    let finishNew: (list: string[]) => void = () => undefined;

    const oldToken = startRequest(sequence);
    const oldResponse = new Promise<void>((resolve) => {
      finishOld = (list) => {
        if (isLatestRequest(sequence, oldToken)) applied.push(list);
        resolve();
      };
    });
    const newToken = startRequest(sequence);
    const newResponse = new Promise<void>((resolve) => {
      finishNew = (list) => {
        if (isLatestRequest(sequence, newToken)) applied.push(list);
        resolve();
      };
    });

    finishNew(["new model"]);
    await newResponse;
    finishOld(["old model"]);
    await oldResponse;
    expect(applied).toEqual([["new model"]]);
  });

  it("drops a response after its inputs changed", () => {
    const sequence = { current: 0 };
    const token = startRequest(sequence);
    invalidateRequest(sequence);
    expect(isLatestRequest(sequence, token)).toBe(false);
  });
});
