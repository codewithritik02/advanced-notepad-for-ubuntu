import assert from "node:assert/strict";
import { describe, it } from "node:test";
import { createImageCache } from "../src/features/attachments/services/imageCache.ts";
import { parseMarkdown, parseFormatOnly } from "../src/utils/markdown.ts";

// Minimal 1x1 PNG header bytes accepted by sniffImageMime
const PNG_BYTES = new Uint8Array([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x00]);

describe("Phase 5 — Image cache clear() & lifecycle behavior", () => {
  it("deduplicates concurrent loads and immediately revokes all URLs on clear()", async () => {
    let loads = 0;
    let nextUrl = 1;
    const revoked = [];
    const cache = createImageCache({
      loadBytes: async () => {
        loads += 1;
        return PNG_BYTES;
      },
      createUrl: () => `blob:test-${nextUrl++}`,
      revokeUrl: (url) => revoked.push(url),
      releaseDelayMs: 60_000,
    });

    const h1 = cache.acquire("att-1");
    const h2 = cache.acquire("att-1");
    const h3 = cache.acquire("att-2");

    const [u1, u2, u3] = await Promise.all([h1.promise, h2.promise, h3.promise]);
    assert.equal(u1, u2, "same attachment should reuse one blob URL");
    assert.notEqual(u1, u3, "different attachments should get separate URLs");
    assert.equal(loads, 2, "concurrent acquires for att-1 should load bytes once");
    assert.equal(cache.size(), 2);

    cache.clear();
    assert.equal(cache.size(), 0, "clear() must empty the cache immediately");
    assert.deepEqual(revoked.sort(), [u1, u3].sort(), "clear() must revoke every active blob URL");

    // Releasing stale handles after clear() must be safe no-ops
    h1.release();
    h2.release();
    h3.release();
  });

  it("drops in-flight blob URL when cleared before load resolves", async () => {
    let resolveLoad;
    const revoked = [];
    const cache = createImageCache({
      loadBytes: () =>
        new Promise((resolve) => {
          resolveLoad = resolve;
        }),
      createUrl: () => "blob:late-url",
      revokeUrl: (url) => revoked.push(url),
      releaseDelayMs: 60_000,
    });

    const handle = cache.acquire("slow-att");
    cache.clear();
    resolveLoad(PNG_BYTES);

    await assert.rejects(() => handle.promise, /no longer available/i);
    assert.deepEqual(revoked, ["blob:late-url"]);
    assert.equal(cache.size(), 0);
  });
});

describe("Phase 5 — Pure context-passing markdown parser behavior", () => {
  it("keeps consecutive parses independent with no leaked scan budget state", () => {
    const hostile = "*".repeat(5_000) + "unclosed";
    const hostileBlocks = parseMarkdown(hostile);
    assert.ok(Array.isArray(hostileBlocks) && hostileBlocks.length > 0);

    const normal = parseMarkdown("# Heading\n\n**bold** and [link](https://example.com)");
    assert.ok(normal);
    assert.equal(normal[0].t, "heading");
    assert.equal(normal[2].t, "paragraph");
    assert.equal(normal[2].c[0].t, "strong");

    const fmt = parseFormatOnly("<mark>hi</mark> and <del>bye</del>");
    assert.equal(fmt[0].t, "fmt");
    assert.equal(fmt[2].t, "del");
  });
});
