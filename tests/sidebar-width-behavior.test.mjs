import { describe, it } from "node:test";
import assert from "node:assert/strict";
import {
  SIDEBAR_WIDTH_DEFAULT,
  SIDEBAR_WIDTH_MAX,
  SIDEBAR_WIDTH_MIN,
  clampSidebarWidth,
  getSidebarMaxWidth,
} from "../src/hooks/sidebarWidthMath.ts";

describe("Resizable sidebar width clamping & bounds", () => {
  it("falls back to default for missing or invalid persisted values", () => {
    for (const bad of [null, undefined, "", "   ", "abc", Number.NaN, -50, 0]) {
      assert.strictEqual(clampSidebarWidth(bad, 1280), SIDEBAR_WIDTH_DEFAULT);
    }
  });

  it("clamps values cleanly between min and max bounds", () => {
    assert.strictEqual(clampSidebarWidth(100, 1440), SIDEBAR_WIDTH_MIN);
    assert.strictEqual(clampSidebarWidth(295.4, 1440), 295);
    assert.strictEqual(clampSidebarWidth("320", 1440), 320);
    assert.strictEqual(clampSidebarWidth(900, 1440), SIDEBAR_WIDTH_MAX);
  });

  it("shrinks max width gracefully on narrow viewports so the editor keeps space", () => {
    assert.strictEqual(getSidebarMaxWidth(800), 360);
    assert.strictEqual(clampSidebarWidth(500, 800), 360);
    assert.strictEqual(getSidebarMaxWidth(400), SIDEBAR_WIDTH_MIN);
    assert.strictEqual(getSidebarMaxWidth(1600), SIDEBAR_WIDTH_MAX);
  });
});
