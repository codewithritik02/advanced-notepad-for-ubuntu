/** Find / replace helpers for searching inside a single note's text. */

export interface FindOptions {
  caseSensitive?: boolean;
}

export interface FindMatch {
  start: number;
  end: number;
}

/** Upper bound so a one-letter query in a huge note cannot freeze the UI. */
export const MAX_FIND_MATCHES = 5000;

/** All non-overlapping matches of `query` in `content`, in order. Empty query → no matches. */
export function findMatches(content: string, query: string, options: FindOptions = {}): FindMatch[] {
  if (!query) return [];
  const hay = options.caseSensitive ? content : content.toLowerCase();
  const needle = options.caseSensitive ? query : query.toLowerCase();
  // toLowerCase can change length for a few characters; fall back to a safe literal regex then.
  if (hay.length !== content.length) return findWithRegex(content, query, options);
  const matches: FindMatch[] = [];
  let from = 0;
  while (matches.length < MAX_FIND_MATCHES) {
    const at = hay.indexOf(needle, from);
    if (at === -1) break;
    matches.push({ start: at, end: at + needle.length });
    from = at + Math.max(needle.length, 1);
  }
  return matches;
}

function findWithRegex(content: string, query: string, options: FindOptions): FindMatch[] {
  const escaped = query.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
  const re = new RegExp(escaped, options.caseSensitive ? "g" : "gi");
  const matches: FindMatch[] = [];
  let m: RegExpExecArray | null;
  while ((m = re.exec(content)) && matches.length < MAX_FIND_MATCHES) {
    matches.push({ start: m.index, end: m.index + m[0].length });
    if (m[0].length === 0) re.lastIndex += 1;
  }
  return matches;
}

/** Index of the first match at or after `position`, wrapping to 0; -1 when there are none. */
export function matchIndexFrom(matches: FindMatch[], position: number): number {
  if (matches.length === 0) return -1;
  const idx = matches.findIndex((m) => m.start >= position);
  return idx === -1 ? 0 : idx;
}

/** Next/previous index with wrap-around. */
export function stepIndex(current: number, count: number, direction: 1 | -1): number {
  if (count === 0) return -1;
  if (current < 0) return direction === 1 ? 0 : count - 1;
  return (current + direction + count) % count;
}

export interface ReplaceResult {
  content: string;
  /** Cursor position just after the inserted text. */
  cursor: number;
}

export function replaceMatch(content: string, match: FindMatch, replacement: string): ReplaceResult {
  return {
    content: content.slice(0, match.start) + replacement + content.slice(match.end),
    cursor: match.start + replacement.length,
  };
}

export function replaceAllMatches(
  content: string,
  query: string,
  replacement: string,
  options: FindOptions = {},
): { content: string; count: number } {
  const matches = findMatches(content, query, options);
  if (matches.length === 0) return { content, count: 0 };
  let out = "";
  let last = 0;
  for (const m of matches) {
    out += content.slice(last, m.start) + replacement;
    last = m.end;
  }
  return { content: out + content.slice(last), count: matches.length };
}
