import { test } from 'node:test';
import assert from 'node:assert/strict';
import {
  findMatches,
  matchIndexFrom,
  stepIndex,
  replaceMatch,
  replaceAllMatches,
} from '../src/features/notes/utils/findInNote.ts';

test('find is case-insensitive by default and can be case-sensitive', () => {
  assert.deepEqual(findMatches('Foo foo FOO', 'foo').map((m) => m.start), [0, 4, 8]);
  assert.deepEqual(findMatches('Foo foo FOO', 'foo', { caseSensitive: true }).map((m) => m.start), [4]);
});

test('empty query has no matches and matches do not overlap', () => {
  assert.deepEqual(findMatches('abc', ''), []);
  assert.deepEqual(findMatches('aaaa', 'aa').map((m) => m.start), [0, 2]);
});

test('special regex characters are searched literally', () => {
  assert.equal(findMatches('a.b a*b (x)', '.').length, 1);
  assert.equal(findMatches('a.b a*b (x)', '(x)').length, 1);
});

test('matchIndexFrom wraps and stepIndex cycles both ways', () => {
  const m = findMatches('x a x b x', 'x');
  assert.equal(matchIndexFrom(m, 3), 1);
  assert.equal(matchIndexFrom(m, 99), 0);
  assert.equal(matchIndexFrom([], 0), -1);
  assert.equal(stepIndex(2, 3, 1), 0);
  assert.equal(stepIndex(0, 3, -1), 2);
  assert.equal(stepIndex(-1, 3, -1), 2);
  assert.equal(stepIndex(-1, 0, 1), -1);
});

test('replace one match and replace all', () => {
  const m = findMatches('cat cat', 'cat');
  const one = replaceMatch('cat cat', m[1], 'dog');
  assert.deepEqual([one.content, one.cursor], ['cat dog', 7]);
  assert.deepEqual(replaceAllMatches('Cat cat', 'cat', 'x'), { content: 'x x', count: 2 });
  assert.deepEqual(replaceAllMatches('abc', 'z', 'x'), { content: 'abc', count: 0 });
});

import { normalizeWebUrl, insertWebLink } from '../src/features/notes/utils/webLink.ts';

test('web links: url normalising only allows http, https and mailto', () => {
  assert.equal(normalizeWebUrl('example.com/a'), 'https://example.com/a');
  assert.equal(normalizeWebUrl(' http://x.org '), 'http://x.org');
  assert.equal(normalizeWebUrl('me@x.com'), 'mailto:me@x.com');
  assert.equal(normalizeWebUrl('javascript:alert(1)'), null);
  assert.equal(normalizeWebUrl('two words'), null);
  assert.equal(normalizeWebUrl(''), null);
});

test('web links: markdown gets [text](url), plain text gets text (url)', () => {
  const md = insertWebLink('see docs now', 4, 8, 'https://a.com/x(1)', 'docs', 'md');
  assert.equal(md.content, 'see [docs](https://a.com/x%281%29) now');
  assert.equal(insertWebLink('', 0, 0, 'https://a.com', '', 'md').content, '[https://a.com](https://a.com)');
  assert.equal(insertWebLink('go', 0, 2, 'https://a.com', 'go', 'txt').content, 'go (https://a.com)');
  assert.equal(insertWebLink('', 0, 0, 'https://a.com', '', 'txt').content, 'https://a.com');
});
