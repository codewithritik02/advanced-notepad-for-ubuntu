import { describe, it } from "node:test";
import assert from "node:assert/strict";
import { createSessionViewCache } from "../src/features/notes/utils/sessionViewCache.ts";
import { computeVirtualWindow } from "../src/features/notes/utils/virtualWindow.ts";
import { pickActionableBackupWarning } from "../src/features/backup/utils/backupAlertUtils.ts";

describe("Phase 10 — Bounded LRU sessionViewCache behavior", () => {
  it("evicts least-recently-used entries and refreshes order on get()", () => {
    const cache = createSessionViewCache(3);
    cache.set("n1", { cursorStart: 1, cursorEnd: 1, scrollTop: 10 });
    cache.set("n2", { cursorStart: 2, cursorEnd: 2, scrollTop: 20 });
    cache.set("n3", { cursorStart: 3, cursorEnd: 3, scrollTop: 30 });
    assert.equal(cache.size(), 3);

    // Reading n1 promotes it above n2 so n2 becomes LRU
    assert.deepEqual(cache.get("n1"), { cursorStart: 1, cursorEnd: 1, scrollTop: 10 });

    cache.set("n4", { cursorStart: 4, cursorEnd: 4, scrollTop: 40 });
    assert.equal(cache.size(), 3);
    assert.equal(cache.get("n2"), undefined);
    assert.ok(cache.get("n1"));
    assert.ok(cache.get("n3"));
    assert.ok(cache.get("n4"));
  });

  it("overwrites existing entries without growing past limit and wipes cleanly on clear()", () => {
    const cache = createSessionViewCache(2);
    cache.set("a", { cursorStart: 0, cursorEnd: 0, scrollTop: 0 });
    cache.set("b", { cursorStart: 5, cursorEnd: 5, scrollTop: 50 });
    cache.set("a", { cursorStart: 9, cursorEnd: 12, scrollTop: 120 });
    assert.equal(cache.size(), 2);
    assert.deepEqual(cache.get("a"), { cursorStart: 9, cursorEnd: 12, scrollTop: 120 });
    assert.ok(cache.get("b"));

    cache.clear();
    assert.equal(cache.size(), 0);
    assert.equal(cache.get("a"), undefined);
  });
});

describe("Phase 10 — Virtual list windowing behavior", () => {
  it("does not virtualize at or below threshold", () => {
    const res = computeVirtualWindow({
      count: 100,
      scrollTop: 500,
      viewportHeight: 600,
      threshold: 100,
      rowHeight: 128,
      overscan: 6,
    });
    assert.deepEqual(res, {
      shouldVirtualize: false,
      startIndex: 0,
      endIndex: 100,
      topSpacerPx: 0,
      bottomSpacerPx: 0,
    });
  });

  it("computes bounded visible range and spacers for large lists", () => {
    const mid = computeVirtualWindow({
      count: 500,
      scrollTop: 128 * 50,
      viewportHeight: 640,
      threshold: 100,
      rowHeight: 128,
      overscan: 6,
    });
    assert.equal(mid.shouldVirtualize, true);
    assert.equal(mid.startIndex, 44);
    assert.equal(mid.endIndex, 61);
    assert.equal(mid.topSpacerPx, 44 * 128);
    assert.equal(mid.bottomSpacerPx, (500 - 61) * 128);

    const end = computeVirtualWindow({
      count: 500,
      scrollTop: 128 * 499,
      viewportHeight: 640,
      threshold: 100,
      rowHeight: 128,
      overscan: 6,
    });
    assert.equal(end.endIndex, 500);
    assert.equal(end.bottomSpacerPx, 0);
  });

  it("handles zero viewport height and negative scroll safely", () => {
    const res = computeVirtualWindow({
      count: 150,
      scrollTop: -200,
      viewportHeight: 0,
      threshold: 100,
      rowHeight: 100,
      overscan: 3,
    });
    assert.equal(res.shouldVirtualize, true);
    assert.equal(res.startIndex, 0);
    assert.ok(res.endIndex > 0 && res.endIndex <= 150);
    assert.equal(res.topSpacerPx, 0);
  });
});

describe("Phase 10 — Backup warning selection behavior", () => {
  it("ignores info and dismissed warnings and picks the first actionable warning", () => {
    const warnings = [
      { level: "info", code: "INFO_1", message: "All good" },
      { level: "warning", code: "OLD_BACKUP", message: "Backup overdue" },
      { level: "critical", code: "DISK_LOW", message: "Low disk space" },
    ];

    assert.equal(
      pickActionableBackupWarning(warnings, new Set())?.code,
      "OLD_BACKUP"
    );
    assert.equal(
      pickActionableBackupWarning(warnings, new Set(["OLD_BACKUP"]))?.code,
      "DISK_LOW"
    );
    assert.equal(
      pickActionableBackupWarning(warnings, new Set(["OLD_BACKUP", "DISK_LOW"])),
      undefined
    );
  });
});
