import { describe, it } from "node:test";
import assert from "node:assert/strict";
import {
  clampMenuPosition,
  getNextEnabledIndex,
} from "../src/components/ui/ContextMenu/position.ts";

describe("Shared ContextMenu geometry & keyboard navigation", () => {
  it("keeps menu at requested coordinates when inside viewport bounds", () => {
    assert.deepStrictEqual(clampMenuPosition(120, 140, 200, 180, 1280, 800), {
      left: 120,
      top: 140,
    });
  });

  it("flips left and up near right/bottom viewport edges", () => {
    assert.deepStrictEqual(clampMenuPosition(1250, 770, 200, 180, 1280, 800), {
      left: 1050,
      top: 590,
    });
  });

  it("never places menu off-screen on tiny viewports", () => {
    assert.deepStrictEqual(clampMenuPosition(20, 20, 220, 200, 240, 220), {
      left: 8,
      top: 8,
    });
  });

  it("skips separators and disabled items and wraps around", () => {
    const items = [
      { type: "item" },
      { type: "separator" },
      { type: "item", disabled: true },
      { type: "item" },
    ];
    assert.strictEqual(getNextEnabledIndex(items, -1, 1), 0);
    assert.strictEqual(getNextEnabledIndex(items, 0, 1), 3);
    assert.strictEqual(getNextEnabledIndex(items, 3, 1), 0);
    assert.strictEqual(getNextEnabledIndex(items, 0, -1), 3);
    assert.strictEqual(getNextEnabledIndex(items, 3, -1), 0);
  });

  it("returns -1 when no enabled items exist", () => {
    assert.strictEqual(getNextEnabledIndex([], -1, 1), -1);
    assert.strictEqual(
      getNextEnabledIndex([{ type: "separator" }, { type: "item", disabled: true }], -1, 1),
      -1,
    );
  });
});
