/**
 * Inline text formatting for Markdown notes: strikethrough, underline, highlighter, text colour
 * and text size. Formatting is stored in the note text itself as standard Markdown (`~~x~~`) or
 * small inline HTML tags (`<mark>`, `<u>`, `<span style="color:#e03131">`), so it survives export
 * to `.md` and shows up in other Markdown viewers. The Preview parser (utils/markdown.ts) only
 * understands this allowlist.
 */

export type InlineFormat =
  | { kind: "del" }
  | { kind: "u" }
  | { kind: "bold" }
  | { kind: "italic" }
  | { kind: "code" }
  | { kind: "highlight"; color: string }
  | { kind: "color"; color: string }
  | { kind: "size"; size: string }
  /** Removes one tag style (highlight, colour, size) from the selection, leaving other styles alone. */
  | { kind: "remove"; target: TagStyle }
  | { kind: "clear" };

export type TagStyle = "highlight" | "color" | "size";

/** Markdown notes use `~~x~~` for strikethrough; plain-text notes use `<del>x</del>` so `~~` stays literal. */
export type NoteTextMode = "md" | "txt";

export interface InlineFormatResult {
  content: string;
  selectionStart: number;
  selectionEnd: number;
}

export const HIGHLIGHT_COLORS = [
  { name: "Yellow", value: "#ffe066" },
  { name: "Green", value: "#b2f2bb" },
  { name: "Blue", value: "#a5d8ff" },
  { name: "Pink", value: "#ffc9de" },
  { name: "Orange", value: "#ffd8a8" },
  { name: "Purple", value: "#d0bfff" },
] as const;

export const TEXT_COLORS = [
  { name: "Red", value: "#e03131" },
  { name: "Orange", value: "#e8590c" },
  { name: "Green", value: "#2f9e44" },
  { name: "Blue", value: "#1c7ed6" },
  { name: "Purple", value: "#9c36b5" },
  { name: "Gray", value: "#868e96" },
] as const;

export const TEXT_SIZES = [
  { name: "Small", value: "0.85em" },
  { name: "Large", value: "1.25em" },
  { name: "Extra large", value: "1.5em" },
  { name: "Huge", value: "2em" },
] as const;

type FamilyName =
  | "bold"
  | "boldTag"
  | "italic"
  | "italicTag"
  | "code"
  | "codeTag"
  | "del"
  | "delTag"
  | "u" | "highlight" | "color" | "size";

interface Family {
  open: RegExp;
  close: RegExp;
}

const FAMILIES: Record<FamilyName, Family> = {
  bold: { open: /\*\*/, close: /\*\*/ },
  boldTag: { open: /<b>/i, close: /<\/b>/i },
  italic: { open: /_/, close: /_/ },
  italicTag: { open: /<i>/i, close: /<\/i>/i },
  code: { open: /`/, close: /`/ },
  codeTag: { open: /<code>/i, close: /<\/code>/i },
  del: { open: /~~/, close: /~~/ },
  delTag: { open: /<del>/i, close: /<\/del>/i },
  u: { open: /<u>/i, close: /<\/u>/i },
  highlight: { open: /<mark(?:\s+style="[^"<>]*")?>/i, close: /<\/mark>/i },
  color: { open: /<span style="color:\s*#[0-9a-f]{3,6}">/i, close: /<\/span>/i },
  size: { open: /<span style="font-size:\s*[0-9.]+em">/i, close: /<\/span>/i },
};

/** Markdown-syntax families only make sense in Markdown notes; `<b>`-style ones only in plain text. */
const MD_ONLY: FamilyName[] = ["bold", "italic", "code", "del"];
const TXT_ONLY: FamilyName[] = ["boldTag", "italicTag", "codeTag"];

function familiesFor(mode: NoteTextMode): FamilyName[] {
  const skip = mode === "md" ? TXT_ONLY : MD_ONLY;
  return (Object.keys(FAMILIES) as FamilyName[]).filter((name) => !skip.includes(name));
}

const isSymmetric = (family: Family) => family.open.source === family.close.source;

function tokensFor(
  format: Exclude<InlineFormat, { kind: "clear" | "remove" }>,
  mode: NoteTextMode,
): { family: FamilyName; open: string; close: string } {
  switch (format.kind) {
    case "del":
      return mode === "md"
        ? { family: "del", open: "~~", close: "~~" }
        : { family: "delTag", open: "<del>", close: "</del>" };
    case "bold":
      return mode === "md"
        ? { family: "bold", open: "**", close: "**" }
        : { family: "boldTag", open: "<b>", close: "</b>" };
    case "italic":
      return mode === "md"
        ? { family: "italic", open: "_", close: "_" }
        : { family: "italicTag", open: "<i>", close: "</i>" };
    case "code":
      return mode === "md"
        ? { family: "code", open: "`", close: "`" }
        : { family: "codeTag", open: "<code>", close: "</code>" };
    case "u":
      return { family: "u", open: "<u>", close: "</u>" };
    case "highlight":
      return { family: "highlight", open: `<mark style="background-color:${format.color}">`, close: "</mark>" };
    case "color":
      return { family: "color", open: `<span style="color:${format.color}">`, close: "</span>" };
    case "size":
      return { family: "size", open: `<span style="font-size:${format.size}">`, close: "</span>" };
  }
}

function anchored(re: RegExp, anchor: "start" | "end"): RegExp {
  return new RegExp(anchor === "start" ? `^(?:${re.source})` : `(?:${re.source})$`, "i");
}

/** Moves the range outward while it is directly wrapped by this family's open/close tags. */
function extendOutward(content: string, start: number, end: number, family: Family): [number, number] {
  const before = anchored(family.open, "end").exec(content.slice(Math.max(0, start - 200), start));
  const after = anchored(family.close, "start").exec(content.slice(end, end + 20));
  if (before && after) return [start - before[0].length, end + after[0].length];
  return [start, end];
}

/** True when `body` is exactly one wrapper (`<tag ...>inner</tag>`), not two adjacent ones. */
function singleWrapper(body: string, name: FamilyName): { open: string; inner: string; close: string } | null {
  const family = FAMILIES[name];
  const openM = anchored(family.open, "start").exec(body);
  const closeM = anchored(family.close, "end").exec(body);
  if (!openM || !closeM) return null;
  if (body.length < openM[0].length + closeM[0].length) return null;
  const inner = body.slice(openM[0].length, body.length - closeM[0].length);
  if (!inner.trim()) return null;
  // Same open and close marker (`~~`, `**`, `_`, backtick): the inner text must not contain it.
  if (isSymmetric(family)) {
    return new RegExp(family.open.source).test(inner) ? null : { open: openM[0], inner, close: closeM[0] };
  }
  const token = new RegExp(`${family.open.source}|${family.close.source}`, "gi");
  let depth = 1;
  let m: RegExpExecArray | null;
  while ((m = token.exec(inner))) {
    depth += anchored(family.close, "start").test(m[0]) ? -1 : 1;
    if (depth === 0) return null;
  }
  return depth === 1 ? { open: openM[0], inner, close: closeM[0] } : null;
}

// List / heading / quote markers stay outside the wrapper so block structure is preserved.
const LINE_PREFIX_RE = /^(?:\s*(?:(?:[-*+]|\d{1,9}[.)])\s+(?:\[[ xX]\]\s+)?|#{1,6}\s+|>\s?))*\s*/;

function splitLine(line: string): { prefix: string; body: string; suffix: string } {
  const prefix = LINE_PREFIX_RE.exec(line)?.[0] ?? "";
  const rest = line.slice(prefix.length);
  const body = rest.replace(/\s+$/, "");
  return { prefix, body, suffix: rest.slice(body.length) };
}

// Markdown markers are only removed as matched pairs, so stray `*`, `_` or backticks survive.
const MD_PAIR_STRIPS: Array<[RegExp, string]> = [
  [/~~([^\n]*?)~~/g, "$1"],
  [/\*\*([^\n]*?)\*\*/g, "$1"],
  [/(^|[^\w])_([^_\n]+?)_(?!\w)/g, "$1$2"],
  [/`([^`\n]*)`/g, "$1"],
];

function stripAllFormatting(text: string, mode: NoteTextMode): string {
  let out = text;
  for (const name of familiesFor(mode)) {
    const family = FAMILIES[name];
    if (isSymmetric(family)) continue;
    out = out.replace(new RegExp(family.open.source, "gi"), "").replace(new RegExp(family.close.source, "gi"), "");
  }
  if (mode === "md") for (const [re, to] of MD_PAIR_STRIPS) out = out.replace(re, to);
  return out;
}

/** Wraps or unwraps a multi-line selection in a fenced code block (Markdown). */
function toggleFence(content: string, start: number, end: number): InlineFormatResult {
  const ls = content.lastIndexOf("\n", start - 1) + 1;
  let le = content.indexOf("\n", end);
  if (le === -1) le = content.length;
  const body = content.slice(ls, le);
  const prevEnd = ls - 1;
  const prevStart = prevEnd >= 0 ? content.lastIndexOf("\n", prevEnd - 1) + 1 : -1;
  const prevLine = prevEnd >= 0 ? content.slice(prevStart, prevEnd) : "";
  const nextEnd = le < content.length ? content.indexOf("\n", le + 1) : -1;
  const nextLine = le < content.length ? content.slice(le + 1, nextEnd === -1 ? content.length : nextEnd) : "";
  if (prevEnd >= 0 && prevLine.trim().startsWith("```") && nextLine.trim() === "```") {
    const after = nextEnd === -1 ? "" : content.slice(nextEnd);
    return {
      content: content.slice(0, prevStart) + body + after,
      selectionStart: prevStart,
      selectionEnd: prevStart + body.length,
    };
  }
  return {
    content: `${content.slice(0, ls)}\`\`\`\n${body}\n\`\`\`${content.slice(le)}`,
    selectionStart: ls + 4,
    selectionEnd: ls + 4 + body.length,
  };
}

const TAG_NAME: Partial<Record<FamilyName, string>> = {
  highlight: "mark",
  u: "u",
  color: "span",
  size: "span",
  boldTag: "b",
  italicTag: "i",
  codeTag: "code",
  delTag: "del",
};

interface TagPair {
  openStart: number;
  openEnd: number;
  closeStart: number;
  closeEnd: number;
  open: string;
}

/** Matched `<tag ...>...</tag>` pairs of one family inside `text` (nesting-aware, so `<span>` colour/size don't mix). */
function pairsOf(text: string, name: FamilyName): TagPair[] {
  const tag = TAG_NAME[name];
  if (!tag) return [];
  const token = new RegExp(`<${tag}(?:\\s[^<>]*)?>|</${tag}>`, "gi");
  const wanted = anchored(FAMILIES[name].open, "start");
  const stack: Array<{ start: number; end: number; text: string }> = [];
  const pairs: TagPair[] = [];
  let m: RegExpExecArray | null;
  while ((m = token.exec(text))) {
    if (m[0][1] !== "/") {
      stack.push({ start: m.index, end: m.index + m[0].length, text: m[0] });
    } else {
      const open = stack.pop();
      if (open && wanted.test(open.text)) {
        pairs.push({ openStart: open.start, openEnd: open.end, closeStart: m.index, closeEnd: m.index + m[0].length, open: open.text });
      }
    }
  }
  return pairs;
}

/** Start/end offsets (in `content`) of each line touched by the selection. */
function selectedLines(content: string, start: number, end: number): Array<{ from: number; to: number }> {
  const lines: Array<{ from: number; to: number }> = [];
  let from = content.lastIndexOf("\n", start - 1) + 1;
  while (from <= end) {
    let to = content.indexOf("\n", from);
    if (to === -1) to = content.length;
    lines.push({ from, to });
    if (to >= end) break;
    from = to + 1;
  }
  return lines;
}

const MAX_DETECT_CHARS = 20_000;

/** Lines longer than this are not analysed on every selection change (keeps huge single-line notes responsive). */
const MAX_DETECT_LINE = 20_000;

/** Tag styles around the caret (no selection), e.g. the caret is inside a highlighted word. */
function detectAtCaret(content: string, pos: number, mode: NoteTextMode): ActiveFormats {
  const from = content.lastIndexOf("\n", pos - 1) + 1;
  let to = content.indexOf("\n", pos);
  if (to === -1) to = content.length;
  if (to - from > MAX_DETECT_LINE) return {};
  const text = content.slice(from, to);
  const at = pos - from;
  const out: ActiveFormats = {};
  for (const kind of DETECT_KINDS) {
    const name = mode === "md" ? kind.md : kind.txt;
    if (!TAG_NAME[name]) continue;
    const around = pairsOf(text, name).find((p) => p.openEnd <= at && p.closeStart >= at);
    if (around) out[kind.key] = { full: true, any: true, value: styleValue(around.open) };
  }
  return out;
}

export interface FormatState {
  /** Every selected text line carries this format. */
  full: boolean;
  /** At least part of the selection carries it. */
  any: boolean;
  /** Colour / size value of the style, e.g. `#ffe066`. */
  value?: string;
}
export type ActiveFormats = Partial<Record<"del" | "u" | "bold" | "italic" | "code" | "highlight" | "color" | "size", FormatState>>;

const DETECT_KINDS: Array<{ key: keyof ActiveFormats; md: FamilyName; txt: FamilyName }> = [
  { key: "del", md: "del", txt: "delTag" },
  { key: "u", md: "u", txt: "u" },
  { key: "bold", md: "bold", txt: "boldTag" },
  { key: "italic", md: "italic", txt: "italicTag" },
  { key: "code", md: "code", txt: "codeTag" },
  { key: "highlight", md: "highlight", txt: "highlight" },
  { key: "color", md: "color", txt: "color" },
  { key: "size", md: "size", txt: "size" },
];

function styleValue(openTag: string): string | undefined {
  return /(?:background-color|color|font-size):\s*([#\w.]+)/i.exec(openTag)?.[1]?.toLowerCase();
}

/** Which formats the current selection already has, so the toolbar can show them as active. */
export function detectFormats(content: string, selStart: number, selEnd: number, mode: NoteTextMode = "md"): ActiveFormats {
  let start = Math.max(0, Math.min(selStart, selEnd));
  let end = Math.min(content.length, Math.max(selStart, selEnd));
  if (end - start > MAX_DETECT_CHARS) return {};
  const out: ActiveFormats = {};
  if (start === end) return detectAtCaret(content, start, mode);
  while (start < end && /\s/.test(content[start])) start++;
  while (end > start && /\s/.test(content[end - 1])) end--;
  if (start >= end) return {};
  const lines = selectedLines(content, start, end);
  if (lines.length > 200 || lines.some((l) => l.to - l.from > MAX_DETECT_LINE)) return {};

  for (const kind of DETECT_KINDS) {
    const name = mode === "md" ? kind.md : kind.txt;
    if (TAG_NAME[name]) {
      let any = false;
      let full = true;
      let value: string | undefined;
      let counted = 0;
      for (const line of lines) {
        const text = content.slice(line.from, line.to);
        // Heading / list / quote markers sit outside the wrappers, so they do not count as unformatted text.
        const parts = splitLine(text);
        const s = Math.max(Math.max(start, line.from) - line.from, parts.prefix.length);
        const e = Math.min(Math.min(end, line.to) - line.from, parts.prefix.length + parts.body.length);
        if (!text.slice(s, e).trim()) continue;
        counted++;
        const pairs = pairsOf(text, name);
        const overlapping = pairs.find((p) => p.openStart < e && p.closeEnd > s);
        if (overlapping) {
          any = true;
          value ??= styleValue(overlapping.open);
        }
        // Full: some wrapper contains all the selected text of this line (tags themselves may be selected).
        const covers = pairs.find((p) => p.openStart <= s && p.closeEnd >= e);
        if (!covers) full = false;
      }
      if (any) out[kind.key] = { full: full && counted > 0, any, value };
    } else {
      // Markdown markers (`**`, `_`, `~~`, backticks): same adjacency check the toggle itself uses.
      const family = FAMILIES[name];
      const [s, e] = extendOutward(content, start, end, family);
      const textual = content
        .slice(s, e)
        .split("\n")
        .map((line) => splitLine(line).body)
        .filter(Boolean);
      if (textual.length > 0 && textual.every((body) => singleWrapper(body, name))) {
        out[kind.key] = { full: true, any: true };
      }
    }
  }
  return out;
}

/** Removes every wrapper of one tag style that touches the selection (whole wrapper, not just the selected part). */
function removeTagStyle(content: string, start: number, end: number, target: TagStyle): InlineFormatResult | null {
  let result = content;
  let newStart = start;
  let newEnd = end;
  let changed = false;
  // Work from the last line to the first so earlier offsets stay valid.
  const lines = selectedLines(content, start, end).reverse();
  for (const line of lines) {
    const text = content.slice(line.from, line.to);
    const s = Math.max(start, line.from) - line.from;
    const e = Math.min(end, line.to) - line.from;
    const hits = pairsOf(text, target).filter((p) => p.openStart < e && p.closeEnd > s);
    if (hits.length === 0) continue;
    const cuts: Array<[number, number]> = [];
    for (const p of hits) cuts.push([p.openStart, p.openEnd], [p.closeStart, p.closeEnd]);
    cuts.sort((a, b) => b[0] - a[0]);
    let lineText = text;
    for (const [from, to] of cuts) {
      lineText = lineText.slice(0, from) + lineText.slice(to);
      const abs = line.from + from;
      const len = to - from;
      if (abs < newStart) newStart -= Math.min(len, newStart - abs);
      if (abs < newEnd) newEnd -= Math.min(len, newEnd - abs);
    }
    result = result.slice(0, line.from) + lineText + result.slice(line.to);
    changed = true;
  }
  if (!changed) return null;
  return { content: result, selectionStart: newStart, selectionEnd: Math.max(newStart, newEnd) };
}

/** Text range inside the tag wrapper that holds the caret, for the family this format uses. */
function styledRunAt(content: string, pos: number, format: InlineFormat, mode: NoteTextMode): [number, number] | null {
  const family: FamilyName | null =
    format.kind === "remove" ? format.target
    : format.kind === "highlight" || format.kind === "color" || format.kind === "size" || format.kind === "u" ? format.kind
    : format.kind === "del" && mode === "txt" ? "delTag"
    : null;
  if (!family || !TAG_NAME[family]) return null;
  const from = content.lastIndexOf("\n", pos - 1) + 1;
  let to = content.indexOf("\n", pos);
  if (to === -1) to = content.length;
  if (to - from > MAX_DETECT_LINE) return null;
  const around = pairsOf(content.slice(from, to), family)
    .filter((p) => p.openEnd <= pos - from && p.closeStart >= pos - from)
    .sort((a, b) => b.openStart - a.openStart)[0]; // innermost
  return around ? [from + around.openEnd, from + around.closeStart] : null;
}

/**
 * Applies (or toggles off) a format on the selected range. Returns null when nothing is selected.
 * Each line is wrapped separately so Preview formatting never has to span a blank line or a list.
 */
export function applyInlineFormat(
  content: string,
  selStart: number,
  selEnd: number,
  format: InlineFormat,
  mode: NoteTextMode = "md",
): InlineFormatResult | null {
  let start = Math.max(0, Math.min(selStart, selEnd));
  let end = Math.min(content.length, Math.max(selStart, selEnd));
  if (start === end) {
    // No selection: a caret inside a styled run acts on that run's text (so "None" works without selecting).
    const run = styledRunAt(content, start, format, mode);
    if (!run) return null;
    [start, end] = run;
  }
  while (start < end && /\s/.test(content[start])) start++;
  while (end > start && /\s/.test(content[end - 1])) end--;
  if (start >= end) return null;

  if (format.kind === "clear") {
    for (let pass = 0; pass < 8; pass++) {
      let moved = false;
      for (const name of familiesFor(mode)) {
        const [s, e] = extendOutward(content, start, end, FAMILIES[name]);
        if (s !== start || e !== end) {
          start = s;
          end = e;
          moved = true;
        }
      }
      if (!moved) break;
    }
    const cleaned = stripAllFormatting(content.slice(start, end), mode);
    return {
      content: content.slice(0, start) + cleaned + content.slice(end),
      selectionStart: start,
      selectionEnd: start + cleaned.length,
    };
  }

  if (format.kind === "remove") return removeTagStyle(content, start, end, format.target);

  if (format.kind === "code" && mode === "md" && content.slice(start, end).includes("\n")) {
    return toggleFence(content, start, end);
  }

  const { family, open, close } = tokensFor(format, mode);
  [start, end] = extendOutward(content, start, end, FAMILIES[family]);

  const lines = content.slice(start, end).split("\n");
  const parts = lines.map((line) => {
    const { prefix, body, suffix } = splitLine(line);
    const wrapper = body ? singleWrapper(body, family) : null;
    return { prefix, body, suffix, wrapper };
  });
  const textual = parts.filter((p) => p.body);
  if (textual.length === 0) return null;
  // Toggle off only when every text line already carries exactly this format.
  const allSame = textual.every((p) => p.wrapper && p.wrapper.open === open);

  const rebuilt = parts
    .map((p) => {
      if (!p.body) return p.prefix + p.suffix;
      if (allSame) return p.prefix + (p.wrapper as { inner: string }).inner + p.suffix;
      const inner = p.wrapper ? p.wrapper.inner : p.body;
      return p.prefix + open + inner + close + p.suffix;
    })
    .join("\n");

  return {
    content: content.slice(0, start) + rebuilt + content.slice(end),
    selectionStart: start,
    selectionEnd: start + rebuilt.length,
  };
}

/** "listcycle" is the single list button: no list -> bullets -> numbers -> no list. */
export type LineFormat = { kind: "heading" | "list" | "numbered" | "task" | "quote" | "listcycle" };

const TXT_HEADING_RE = /^(\s*)<b><span style="font-size:1\.5em">([\s\S]*)<\/span><\/b>(\s*)$/;
const ANY_LIST_MARKER_RE = /^(\s*)(?:[-*+]|\d{1,9}[.)])\s+(?:\[[ xX]\]\s+)?/;
const PREFIX_FORMATS: Record<"list" | "numbered" | "task" | "quote", { re: RegExp; make: (i: number) => string }> = {
  list: { re: /^(\s*)[-*+]\s+(?!\[[ xX]\])/, make: () => "- " },
  task: { re: /^(\s*)[-*+]\s+\[[ xX]\]\s+/, make: () => "- [ ] " },
  numbered: { re: /^(\s*)\d{1,9}[.)]\s+/, make: (i) => `${i + 1}. ` },
  quote: { re: /^(\s*)>\s?/, make: () => "> " },
};
const MD_HEADING_RE = /^(\s{0,3})(#{1,6})\s+/;

/**
 * Line-level formats that work on the cursor line(s), with or without a selection:
 * bullet list (`- `) toggles on every selected line, heading cycles `#` -> `##` -> `###` -> none
 * in Markdown notes, and is a bold + large line in plain-text notes.
 */
export function applyLineFormat(
  content: string,
  selStart: number,
  selEnd: number,
  format: LineFormat,
  mode: NoteTextMode = "md",
): InlineFormatResult {
  const a = Math.max(0, Math.min(selStart, selEnd));
  let b = Math.min(content.length, Math.max(selStart, selEnd));
  if (b > a && content[b - 1] === "\n") b--;
  const lineStart = content.lastIndexOf("\n", a - 1) + 1;
  let lineEnd = content.indexOf("\n", b);
  if (lineEnd === -1) lineEnd = content.length;
  const lines = content.slice(lineStart, lineEnd).split("\n");
  const textual = lines.filter((l) => l.trim());

  let kind: LineFormat["kind"] = format.kind;
  if (kind === "listcycle") {
    const all = (re: RegExp) => textual.length > 0 && textual.every((l) => re.test(l));
    // bullets -> numbers; numbers -> toggled off by the numbered format; anything else -> bullets
    kind = all(PREFIX_FORMATS.list.re) || all(PREFIX_FORMATS.numbered.re) ? "numbered" : "list";
  }

  let out: string[];
  if (kind !== "heading") {
    const def = PREFIX_FORMATS[kind as keyof typeof PREFIX_FORMATS];
    const isList = kind !== "quote";
    if (textual.length === 0) out = lines.map(() => def.make(0));
    else if (textual.every((l) => def.re.test(l))) out = lines.map((l) => l.replace(def.re, "$1"));
    else {
      let n = 0;
      out = lines.map((l) => {
        if (!l.trim()) return l;
        // Switching between list kinds replaces the old marker instead of stacking markers.
        const bare = isList ? l.replace(ANY_LIST_MARKER_RE, "$1") : l.replace(def.re, "$1");
        return bare.replace(/^(\s*)/, `$1${def.make(n++)}`);
      });
    }
  } else if (mode === "md") {
    const level = textual.length ? (MD_HEADING_RE.exec(textual[0])?.[2].length ?? 0) : 0;
    const next = level >= 3 ? 0 : level + 1;
    const apply = (l: string) => {
      const bare = l.replace(MD_HEADING_RE, "");
      return next ? `${"#".repeat(next)} ${bare}` : bare;
    };
    out = textual.length === 0 ? lines.map(() => "# ") : lines.map((l) => (l.trim() ? apply(l) : l));
  } else {
    const allHeading = textual.length > 0 && textual.every((l) => TXT_HEADING_RE.test(l));
    out = lines.map((l) => {
      if (!l.trim()) return l;
      if (allHeading) return l.replace(TXT_HEADING_RE, "$1$2$3");
      const { prefix, body, suffix } = splitLine(l);
      return `${prefix}<b><span style="font-size:1.5em">${body}</span></b>${suffix}`;
    });
    if (textual.length === 0) out = lines;
  }

  const rebuilt = out.join("\n");
  const emptyInsert = textual.length === 0 && rebuilt.trim() !== "";
  return {
    content: content.slice(0, lineStart) + rebuilt + content.slice(lineEnd),
    selectionStart: emptyInsert ? lineStart + rebuilt.length : lineStart,
    selectionEnd: lineStart + rebuilt.length,
  };
}
