import { test } from 'node:test';
import assert from 'node:assert/strict';
import { parseMarkdown, parseInline, parseFormatOnly } from '../src/utils/markdown.ts';
import { validateNoteContent, MAX_NOTE_CONTENT_BYTES } from '../src/services/storage/limits.ts';

/** A pathological note must never freeze the preview: every case below took 1-80 s before the scan budget. */
function timed(fn) {
  const start = performance.now();
  const result = fn();
  return { result, ms: performance.now() - start };
}

test('preview parsing stays fast when delimiters are never closed', () => {
  for (const unit of ['**a ', '*a ', '~~a ', '_a ', '<u>a', '<mark>', '[a']) {
    const para = unit.repeat(Math.floor(19_000 / unit.length));
    const doc = Array(26).fill(para).join('\n\n');
    const { result, ms } = timed(() => parseMarkdown(doc));
    assert.ok(result !== null, `parsed ${JSON.stringify(unit)}`);
    assert.ok(ms < 5000, `${JSON.stringify(unit)} took ${ms.toFixed(0)}ms`);
  }
});

test('plain-text tag parsing stays fast on a huge note of unclosed tags', () => {
  for (const unit of ['<u>a', '<b>', '<mark>']) {
    const doc = unit.repeat(Math.floor(399_000 / unit.length));
    const { ms } = timed(() => parseFormatOnly(doc));
    assert.ok(ms < 5000, `${JSON.stringify(unit)} took ${ms.toFixed(0)}ms`);
  }
});

test('the scan budget does not change how normal text is parsed', () => {
  const nodes = parseInline('a **b _c_ d** ~~e~~ `f` [g](https://x.com) <u>u</u> snake_case_name');
  const kinds = nodes.map((n) => n.t);
  assert.deepEqual(kinds, ['text', 'strong', 'text', 'del', 'text', 'code', 'text', 'link', 'text', 'fmt', 'text']);
  // Long but well-formed text keeps all its formatting (20k chars of closed pairs).
  const long = '**b** '.repeat(3000);
  assert.equal(parseInline(long).filter((n) => n.t === 'strong').length, 3000);
});

test('note size validation counts bytes, not characters', () => {
  assert.equal(validateNoteContent('a'.repeat(MAX_NOTE_CONTENT_BYTES)), null);
  assert.ok(validateNoteContent('a'.repeat(MAX_NOTE_CONTENT_BYTES + 1)));
  // 3.5M CJK characters is 10.5 MB in UTF-8: over the limit although short in characters.
  assert.ok(validateNoteContent('中'.repeat(3_500_000)));
  assert.equal(validateNoteContent('中'.repeat(3_000_000)), null);
  assert.ok(validateNoteContent('😀'.repeat(3_000_000)));
  assert.equal(validateNoteContent(''), null);
  assert.equal(validateNoteContent(null), null);
});
