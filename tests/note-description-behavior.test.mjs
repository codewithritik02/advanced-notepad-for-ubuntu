import { describe, it } from "node:test";
import assert from "node:assert/strict";
import fs from "node:fs";
import path from "node:path";
import {
  countWords,
  MAX_NOTE_DESCRIPTION_BYTES,
  MAX_NOTE_DESCRIPTION_WORDS,
  validateNoteDescription,
} from "../src/services/storage/limits.ts";
import {
  countDescriptionWords,
  descriptionToEditorHtml,
  plainTextToDescriptionHtml,
  sanitizeDescriptionHtml,
  stripDescriptionHtmlToText,
} from "../src/utils/descriptionHtml.ts";

describe("Note description word counter, sanitizer & 500-word limit", () => {
  it("counts words accurately across whitespace, newlines, tabs, and NBSP", () => {
    assert.strictEqual(countWords(""), 0);
    assert.strictEqual(countWords("   \n\t\u00a0  "), 0);
    assert.strictEqual(countWords("hello"), 1);
    assert.strictEqual(countWords("  one   two\nthree\tfour\u00a0five "), 5);
  });

  it("ignores HTML formatting tags, comments, and dropped containers when counting words", () => {
    assert.strictEqual(countDescriptionWords(""), 0);
    assert.strictEqual(countDescriptionWords("<br><div><br></div><p>&nbsp;</p>"), 0);
    assert.strictEqual(countDescriptionWords("<b>hello</b> <u>world</u>"), 2);
    assert.strictEqual(countDescriptionWords("<ul><li>one</li><li>two</li><li>three</li></ul>"), 3);
    assert.strictEqual(countDescriptionWords("<div>one</div><div>two</div>"), 2);
    assert.strictEqual(countDescriptionWords("one<br>two"), 2);
    assert.strictEqual(countDescriptionWords("x < 5 and y > 2"), 7);
    assert.strictEqual(countDescriptionWords("<script>alert(1)</script>safe"), 1);
    assert.strictEqual(countDescriptionWords("<!-- comment -->visible"), 1);
    assert.strictEqual(countDescriptionWords("foo&nbsp;bar"), 2);
    assert.strictEqual(countDescriptionWords("<b>foo</b>bar"), 1);
    assert.strictEqual(countDescriptionWords("a&amp;b"), 1);
    assert.strictEqual(stripDescriptionHtmlToText("<ul><li>a</li><li>b</li></ul>").trim().replace(/\s+/g, " "), "a b");
  });

  it("allows empty, null, undefined, and up to exactly 500 formatted words", () => {
    assert.strictEqual(validateNoteDescription(undefined), null);
    assert.strictEqual(validateNoteDescription(null), null);
    assert.strictEqual(validateNoteDescription(""), null);
    const words500 = Array.from({ length: MAX_NOTE_DESCRIPTION_WORDS }, (_, i) => `w${i}`).join(" ");
    assert.strictEqual(countWords(words500), 500);
    assert.strictEqual(validateNoteDescription(words500), null);

    const html500 = `<ul>${Array.from({ length: MAX_NOTE_DESCRIPTION_WORDS }, (_, i) => `<li><b>w${i}</b></li>`).join("")}</ul>`;
    assert.strictEqual(countDescriptionWords(html500), 500);
    assert.strictEqual(validateNoteDescription(html500), null);
  });

  it("rejects descriptions over 500 words or 64 KiB tag floods with actionable messages", () => {
    const html501 = `<ul>${Array.from({ length: MAX_NOTE_DESCRIPTION_WORDS + 1 }, (_, i) => `<li><u>w${i}</u></li>`).join("")}</ul>`;
    const err = validateNoteDescription(html501);
    assert.ok(err && err.includes("500") && err.includes("501"), `Expected limit error, got: ${err}`);

    const tagFlood = "<b></b>".repeat(Math.ceil(MAX_NOTE_DESCRIPTION_BYTES / 7) + 10);
    const sizeErr = validateNoteDescription(tagFlood);
    assert.ok(sizeErr && sizeErr.includes("64 KiB"), `Expected byte limit error, got: ${sizeErr}`);
  });

  it("sanitizes unsafe HTML, strips attributes, canonicalizes aliases, and stays idempotent", () => {
    assert.strictEqual(sanitizeDescriptionHtml(""), "");
    assert.strictEqual(sanitizeDescriptionHtml("<br><div><br></div><p>&nbsp;</p>"), "");

    const dirty =
      `<script>alert('xss')</script>` +
      `<style>body{display:none}</style>` +
      `<svg onload="evil()"><path d="M0 0"/></svg>` +
      `<iframe src="https://evil.test"></iframe>` +
      `<strong class="x" style="color:red" onclick="boom()">Bold</strong> ` +
      `<em>Italic</em> <u>Under</u> <strike>Old</strike> <del>Del</del>` +
      `<a href="javascript:alert(1)">Link</a>` +
      `<img src="x" onerror="alert(1)">` +
      `<ul><li data-id="1">Item 1</li><li>Item 2</li></ul>`;

    const clean = sanitizeDescriptionHtml(dirty);
    assert.strictEqual(
      clean,
      "<b>Bold</b> <i>Italic</i> <u>Under</u> <s>Old</s> <s>Del</s>Link<ul><li>Item 1</li><li>Item 2</li></ul>"
    );
    // Strict idempotency
    assert.strictEqual(sanitizeDescriptionHtml(clean), clean);
    // No attributes or forbidden tags survive
    assert.ok(!/script|style|svg|iframe|onclick|onerror|javascript:|href=|class=|data-/i.test(clean));
  });

  it("balances misnested/unclosed tags and preserves literal comparisons", () => {
    assert.strictEqual(sanitizeDescriptionHtml("<b><i>hi</b></i>"), "<b><i>hi</i></b>");
    assert.strictEqual(sanitizeDescriptionHtml("<b>open"), "<b>open</b>");
    assert.strictEqual(sanitizeDescriptionHtml("x < 5 and y > 2"), "x &lt; 5 and y &gt; 2");
    assert.strictEqual(sanitizeDescriptionHtml(sanitizeDescriptionHtml("x < 5 and y > 2")), "x &lt; 5 and y &gt; 2");
  });

  it("converts legacy plain text descriptions with newlines without mutating HTML descriptions", () => {
    assert.strictEqual(plainTextToDescriptionHtml("a & b\nc < d\r\ne"), "a &amp; b<br>c &lt; d<br>e");
    assert.strictEqual(descriptionToEditorHtml("Line 1\nLine 2"), "Line 1<br>Line 2");
    assert.strictEqual(
      descriptionToEditorHtml("<ul><li>One</li><li>Two</li></ul>"),
      "<ul><li>One</li><li>Two</li></ul>"
    );
    assert.strictEqual(descriptionToEditorHtml(""), "");
  });

  it("separates inline close tags from following disallowed block tags", () => {
    assert.strictEqual(sanitizeDescriptionHtml("<b>End</b><h1>Next</h1>"), "<b>End</b><br>Next");
  });

  it("wires DescriptionEditor cleanly and removes dead textarea description CSS", () => {
    const root = path.resolve(import.meta.dirname, "..");
    const editorTsx = fs.readFileSync(path.join(root, "src/features/notes/components/Editor/NoteEditor.tsx"), "utf8");
    const editorCss = fs.readFileSync(path.join(root, "src/features/notes/components/Editor/EditorPlaceholder.css"), "utf8");
    assert.ok(editorTsx.includes("<DescriptionEditor"), "NoteEditor should render DescriptionEditor");
    assert.ok(!editorTsx.includes("descriptionRef"), "NoteEditor should not retain dead descriptionRef");
    assert.ok(!editorCss.includes(".editor-description-"), "EditorPlaceholder.css should not retain dead description CSS");
  });
});
