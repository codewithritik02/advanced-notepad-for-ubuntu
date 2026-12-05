import { test } from 'node:test';
import assert from 'node:assert/strict';
import { applyInlineFormat, applyLineFormat } from '../src/features/notes/utils/inlineFormat.ts';
import { parseInline, markdownToPlainText, parseFormatOnly, stripFormatTags } from '../src/utils/markdown.ts';

const fmt = (content, text, format, mode) => {
  const start = content.indexOf(text);
  return applyInlineFormat(content, start, start + text.length, format, mode);
};

test('strikethrough wraps the selection and toggles back off', () => {
  const on = fmt('buy milk today', 'milk', { kind: 'del' });
  assert.equal(on.content, 'buy ~~milk~~ today');
  assert.equal(on.content.slice(on.selectionStart, on.selectionEnd), '~~milk~~');
  const off = applyInlineFormat(on.content, on.selectionStart, on.selectionEnd, { kind: 'del' });
  assert.equal(off.content, 'buy milk today');
});

test('selection whitespace is trimmed and an empty selection does nothing', () => {
  assert.equal(fmt('a  word  b', ' word ', { kind: 'del' }).content, 'a  ~~word~~  b');
  assert.equal(applyInlineFormat('abc', 1, 1, { kind: 'del' }), null);
  assert.equal(applyInlineFormat('a   b', 1, 4, { kind: 'del' }), null);
});

test('highlight, colour and size produce allowlisted tags that the preview parser reads', () => {
  const hl = fmt('see this', 'this', { kind: 'highlight', color: '#ffe066' }).content;
  assert.equal(hl, 'see <mark style="background-color:#ffe066">this</mark>');
  const node = parseInline(hl).find((n) => n.t === 'fmt');
  assert.deepEqual([node.tag, node.bg], ['mark', '#ffe066']);

  const col = parseInline(fmt('x red y', 'red', { kind: 'color', color: '#e03131' }).content).find((n) => n.t === 'fmt');
  assert.deepEqual([col.tag, col.color], ['span', '#e03131']);

  const size = parseInline(fmt('big', 'big', { kind: 'size', size: '1.5em' }).content).find((n) => n.t === 'fmt');
  assert.equal(size.size, '1.5em');
});

test('choosing another colour replaces the old one instead of nesting', () => {
  const a = fmt('word', 'word', { kind: 'highlight', color: '#ffe066' });
  const b = applyInlineFormat(a.content, a.selectionStart, a.selectionEnd, { kind: 'highlight', color: '#a5d8ff' });
  assert.equal(b.content, '<mark style="background-color:#a5d8ff">word</mark>');
  const c = applyInlineFormat(b.content, b.selectionStart, b.selectionEnd, { kind: 'highlight', color: '#a5d8ff' });
  assert.equal(c.content, 'word');
});

test('selecting only the inner text of a wrapped phrase still toggles it off', () => {
  const content = 'a <u>under</u> b';
  const start = content.indexOf('under');
  assert.equal(applyInlineFormat(content, start, start + 5, { kind: 'u' }).content, 'a under b');
});

test('each line is wrapped separately and list markers stay outside', () => {
  const content = '- one\n- two\n\nthree';
  const r = applyInlineFormat(content, 0, content.length, { kind: 'del' });
  assert.equal(r.content, '- ~~one~~\n- ~~two~~\n\n~~three~~');
  assert.equal(applyInlineFormat(r.content, 0, r.content.length, { kind: 'del' }).content, content);
});

test('clear formatting strips every supported tag', () => {
  const content = 'x <mark style="background-color:#ffe066"><span style="color:#e03131">~~hi~~</span></mark> y';
  const start = content.indexOf('~~hi~~');
  const r = applyInlineFormat(content, start, start + 6, { kind: 'clear' });
  assert.equal(r.content, 'x hi y');
});

test('parser keeps unknown or unsafe tags as plain text', () => {
  const flat = (s) => JSON.stringify(parseInline(s));
  for (const src of [
    '<span style="color:red;position:fixed">x</span>',
    '<span style="background:url(http://evil)">x</span>',
    '<span onclick="x()">x</span>',
    '<span>x</span>',
    '<mark onmouseover="x">x</mark>',
    '<u style="color:#fff">x</u>',
    '<span style="font-size:99em">x</span>',
    '<mark>unclosed',
  ]) {
    assert.ok(!parseInline(src).some((n) => n.t === 'fmt'), src);
    assert.ok(flat(src).includes('"t":"text"'), src);
  }
});

test('del/s tags, nesting and plain-text previews', () => {
  assert.equal(parseInline('<del>a</del> <s>b</s>').filter((n) => n.t === 'del').length, 2);
  const nested = parseInline('<mark><mark>a</mark> b</mark> c');
  assert.equal(nested[0].t, 'fmt');
  assert.equal(markdownToPlainText('<mark style="background-color:#ffe066">hello</mark> ~~old~~ new'), 'hello old new');
});

test('plain-text notes: strikethrough uses <del> and toggles off', () => {
  const on = fmt('buy milk today', 'milk', { kind: 'del' }, 'txt');
  assert.equal(on.content, 'buy <del>milk</del> today');
  assert.equal(applyInlineFormat(on.content, on.selectionStart, on.selectionEnd, { kind: 'del' }, 'txt').content, 'buy milk today');
});

test('plain-text parser only reads formatting tags; markdown syntax stays as typed', () => {
  const nodes = parseFormatOnly('*star* # not heading ~~x~~ <mark style="background-color:#ffe066">hi</mark> <div>b</div>');
  assert.equal(nodes.filter((n) => n.t === 'fmt').length, 1);
  assert.equal(nodes[0].t, 'text');
  assert.ok(nodes[0].v.startsWith('*star* # not heading ~~x~~ '));
  assert.equal(stripFormatTags('a <u>b</u>\n<del>c</del> <div>d</div>'), 'a b\nc <div>d</div>');
  assert.equal(parseFormatOnly('no tags here').length, 1);
});

test('bold, italic and code: markdown syntax in md notes, tags in txt notes', () => {
  assert.equal(fmt('a word b', 'word', { kind: 'bold' }).content, 'a **word** b');
  assert.equal(fmt('a word b', 'word', { kind: 'italic' }).content, 'a _word_ b');
  assert.equal(fmt('a word b', 'word', { kind: 'code' }).content, 'a `word` b');
  assert.equal(fmt('a word b', 'word', { kind: 'bold' }, 'txt').content, 'a <b>word</b> b');
  assert.equal(fmt('a word b', 'word', { kind: 'italic' }, 'txt').content, 'a <i>word</i> b');
  assert.equal(fmt('a word b', 'word', { kind: 'code' }, 'txt').content, 'a <code>word</code> b');
  const on = fmt('a word b', 'word', { kind: 'bold' });
  assert.equal(applyInlineFormat(on.content, on.selectionStart, on.selectionEnd, { kind: 'bold' }).content, 'a word b');
});

test('multi-line code selection becomes a fenced block and toggles back', () => {
  const content = 'x\nline1\nline2\ny';
  const start = content.indexOf('line1');
  const on = applyInlineFormat(content, start, start + 11, { kind: 'code' });
  assert.equal(on.content, 'x\n```\nline1\nline2\n```\ny');
  const off = applyInlineFormat(on.content, on.selectionStart, on.selectionEnd, { kind: 'code' });
  assert.equal(off.content, content);
});

test('lists, checklist and quote toggle per line and switch kinds without stacking', () => {
  const text = 'one\ntwo';
  const list = applyLineFormat(text, 0, text.length, { kind: 'list' });
  assert.equal(list.content, '- one\n- two');
  assert.equal(applyLineFormat(list.content, 0, list.content.length, { kind: 'list' }).content, text);
  assert.equal(applyLineFormat(list.content, 0, list.content.length, { kind: 'numbered' }).content, '1. one\n2. two');
  assert.equal(applyLineFormat(text, 0, 0, { kind: 'task' }).content, '- [ ] one\ntwo');
  assert.equal(applyLineFormat('a\nb', 2, 2, { kind: 'quote' }).content, 'a\n> b');
  assert.equal(applyLineFormat('', 0, 0, { kind: 'list' }).content, '- ');
});

test('heading cycles # ## ### none in md and is bold+large in txt', () => {
  let c = 'Title';
  const seen = [];
  for (let i = 0; i < 4; i++) {
    c = applyLineFormat(c, 0, 0, { kind: 'heading' }).content;
    seen.push(c);
  }
  assert.deepEqual(seen, ['# Title', '## Title', '### Title', 'Title']);
  const t = applyLineFormat('Title', 0, 0, { kind: 'heading' }, 'txt').content;
  assert.equal(t, '<b><span style="font-size:1.5em">Title</span></b>');
  assert.equal(applyLineFormat(t, 0, 0, { kind: 'heading' }, 'txt').content, 'Title');
});

test('<b>/<i>/<code> tags render in plain-text notes only; markdown notes keep them as text', () => {
  assert.deepEqual(parseFormatOnly('<b>x</b> <i>y</i> <code>z</code>').map((n) => n.t).filter((t) => t !== 'text'), ['strong', 'em', 'code']);
  assert.ok(!parseInline('<b>x</b>').some((n) => n.t === 'strong'));
  assert.equal(stripFormatTags('<b>x</b> and <code>z</code>'), 'x and z');
});

test('clear formatting removes md pairs but keeps stray markers', () => {
  const r = fmt('**bold** and _it_ a*b snake_case', '**bold** and _it_ a*b snake_case', { kind: 'clear' });
  assert.equal(r.content, 'bold and it a*b snake_case');
});

test('list snippets drop formatting tags, even one cut in half by truncation', async () => {
  const { stripFormatMarkup } = await import('../src/utils/markdown.ts');
  assert.equal(stripFormatMarkup('a <mark style="background-color:#ffe066">b</mark> c <mark style="back', 'md'), 'a b c ');
  assert.equal(stripFormatMarkup('x <b>y</b> <section>z</section>', 'md'), 'x <b>y</b> <section>z</section>');
  assert.equal(stripFormatMarkup('x <b>y</b> <i>z', 'txt'), 'x y z');
});

test('markdown headings have no underline rule; only --- draws a line', async () => {
  const fs = await import('node:fs');
  const css = fs.readFileSync('src/features/notes/components/Links/RenderedMarkdown.css', 'utf8');
  const rule = (sel) => css.slice(css.indexOf(`${sel} {`), css.indexOf('}', css.indexOf(`${sel} {`)));
  assert.ok(!/border-bottom/.test(rule('.md-h1')) && !/border-bottom/.test(rule('.md-h2')));
  assert.match(rule('.md-hr'), /border/);
});

test('single list button cycles bullets -> numbers -> off', () => {
  const run = (text) => {
    const r = applyLineFormat(text, 0, text.length, { kind: 'listcycle' });
    return r.content;
  };
  const one = run('a\nb');
  assert.equal(one, '- a\n- b');
  const two = run(one);
  assert.equal(two, '1. a\n2. b');
  assert.equal(run(two), 'a\nb');
  assert.equal(run('- [ ] task'), '- task');
});

import { detectFormats } from '../src/features/notes/utils/inlineFormat.ts';

test('remove strips a highlight, colour or size without touching other styles', () => {
  const src = '# <mark style="background-color:#ffe066">4/12/26</mark>';
  const r = applyInlineFormat(src, 0, src.length, { kind: 'remove', target: 'highlight' }, 'md');
  assert.equal(r.content, '# 4/12/26');
  assert.equal(r.content.slice(r.selectionStart, r.selectionEnd), '# 4/12/26');

  const both = '<span style="color:#e03131"><mark style="background-color:#ffe066">hi</mark></span>';
  const noMark = applyInlineFormat(both, 0, both.length, { kind: 'remove', target: 'highlight' }, 'md');
  assert.equal(noMark.content, '<span style="color:#e03131">hi</span>');
  const noColor = applyInlineFormat(both, 0, both.length, { kind: 'remove', target: 'color' }, 'md');
  assert.equal(noColor.content, '<mark style="background-color:#ffe066">hi</mark>');

  // colour and size share </span>: removing one keeps the other balanced
  const nested = '<span style="color:#e03131"><span style="font-size:2em">big</span></span>';
  assert.equal(applyInlineFormat(nested, 0, nested.length, { kind: 'remove', target: 'size' }, 'md').content, '<span style="color:#e03131">big</span>');
  assert.equal(applyInlineFormat(nested, 0, nested.length, { kind: 'remove', target: 'color' }, 'md').content, '<span style="font-size:2em">big</span>');
});

test('remove works when only part of the styled text is selected, and across lines', () => {
  const src = '<mark style="background-color:#ffe066">hello world</mark>';
  const start = src.indexOf('world');
  assert.equal(applyInlineFormat(src, start, start + 5, { kind: 'remove', target: 'highlight' }, 'md').content, 'hello world');
  const multi = '<mark style="background-color:#ffe066">a</mark>\n<mark style="background-color:#b2f2bb">b</mark>\nplain';
  assert.equal(applyInlineFormat(multi, 0, multi.length, { kind: 'remove', target: 'highlight' }, 'md').content, 'a\nb\nplain');
  // nothing to remove -> null (no pointless edit)
  assert.equal(applyInlineFormat('plain', 0, 5, { kind: 'remove', target: 'color' }, 'md'), null);
});

test('detectFormats reports the styles a selection already has', () => {
  const src = '# <mark style="background-color:#ffe066">4/12/26</mark>';
  const d = detectFormats(src, 0, src.length, 'md');
  assert.equal(d.highlight?.full, true);
  assert.equal(d.highlight?.value, '#ffe066');
  assert.equal(d.color, undefined);

  const partial = 'plain <u>under</u>';
  assert.equal(detectFormats(partial, 0, partial.length, 'md').u?.full, false);
  assert.equal(detectFormats(partial, 0, partial.length, 'md').u?.any, true);

  const md = '**bold** and ~~gone~~';
  assert.equal(detectFormats('**bold**', 0, 8, 'md').bold?.full, true);
  assert.equal(detectFormats('plain', 0, 5, 'md').bold, undefined);
  assert.deepEqual(detectFormats('anything', 3, 3, 'md'), {});
  assert.equal(detectFormats('<span style="font-size:2em">x</span>', 0, 36, 'txt').size?.value, '2em');
  void md;
});

test('a caret inside a styled run is detected and can remove or change that style', () => {
  const src = 'a <mark style="background-color:#ffe066">hello world</mark> b';
  const caret = src.indexOf('world') + 2;
  assert.equal(detectFormats(src, caret, caret, 'md').highlight?.value, '#ffe066');
  assert.equal(detectFormats(src, 0, 0, 'md').highlight, undefined);
  assert.equal(applyInlineFormat(src, caret, caret, { kind: 'remove', target: 'highlight' }, 'md').content, 'a hello world b');
  const recolor = applyInlineFormat(src, caret, caret, { kind: 'highlight', color: '#b2f2bb' }, 'md').content;
  assert.ok(recolor.includes('#b2f2bb') && !recolor.includes('#ffe066'));
  // outside any style a caret does nothing
  assert.equal(applyInlineFormat('plain text', 3, 3, { kind: 'highlight', color: '#ffe066' }, 'md'), null);
  // very long lines are not analysed on every caret move
  assert.deepEqual(detectFormats('x'.repeat(50000), 100, 100, 'md'), {});
});
