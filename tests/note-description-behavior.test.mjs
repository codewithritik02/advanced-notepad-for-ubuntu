import { describe, it } from "node:test";
import assert from "node:assert/strict";
import {
  countWords,
  MAX_NOTE_DESCRIPTION_WORDS,
  validateNoteDescription,
} from "../src/services/storage/limits.ts";

describe("Note description word counter & 500-word limit", () => {
  it("counts words accurately across whitespace, newlines, tabs, and NBSP", () => {
    assert.strictEqual(countWords(""), 0);
    assert.strictEqual(countWords("   \n\t\u00a0  "), 0);
    assert.strictEqual(countWords("hello"), 1);
    assert.strictEqual(countWords("  one   two\nthree\tfour\u00a0five "), 5);
  });

  it("allows empty, null, undefined, and up to exactly 500 words", () => {
    assert.strictEqual(validateNoteDescription(undefined), null);
    assert.strictEqual(validateNoteDescription(null), null);
    assert.strictEqual(validateNoteDescription(""), null);
    const words500 = Array.from({ length: MAX_NOTE_DESCRIPTION_WORDS }, (_, i) => `w${i}`).join(" ");
    assert.strictEqual(countWords(words500), 500);
    assert.strictEqual(validateNoteDescription(words500), null);
  });

  it("rejects descriptions over 500 words with an actionable message", () => {
    const words501 = Array.from({ length: MAX_NOTE_DESCRIPTION_WORDS + 1 }, (_, i) => `w${i}`).join(" ");
    const err = validateNoteDescription(words501);
    assert.ok(err && err.includes("500") && err.includes("501"), `Expected limit error, got: ${err}`);
  });
});
