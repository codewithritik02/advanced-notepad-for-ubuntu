import type { InlineFormatResult, NoteTextMode } from "./inlineFormat";

const SCHEME_RE = /^[a-z][a-z0-9+.-]*:/i;
const EMAIL_RE = /^[^\s@/:]+@[^\s@/:]+\.[^\s@/:]+$/;

/**
 * Turns what the user typed into a link target the preview will open: `example.com` becomes
 * `https://example.com`, an email becomes `mailto:`. Only http, https and mailto are accepted.
 */
export function normalizeWebUrl(input: string): string | null {
  const raw = input.trim();
  if (!raw || /\s/.test(raw)) return null;
  let url = raw;
  if (!SCHEME_RE.test(raw)) url = EMAIL_RE.test(raw) ? `mailto:${raw}` : `https://${raw}`;
  if (!/^(https?:\/\/[^\s/?#]+|mailto:[^\s]+)/i.test(url)) return null;
  return url;
}

/**
 * Inserts a link over the selection. Markdown notes get `[text](url)`; plain-text notes (which
 * have no link syntax) get `text (url)`, or just the URL when the text is the URL itself.
 */
export function insertWebLink(
  content: string,
  selStart: number,
  selEnd: number,
  url: string,
  text: string,
  mode: NoteTextMode = "md",
): InlineFormatResult {
  const start = Math.max(0, Math.min(selStart, selEnd));
  const end = Math.min(content.length, Math.max(selStart, selEnd));
  const label = text.trim() || url;
  let insert: string;
  if (mode === "md") {
    const safeLabel = label.replace(/[[\]]/g, "\\$&");
    const safeUrl = url.replace(/ /g, "%20").replace(/\(/g, "%28").replace(/\)/g, "%29");
    insert = `[${safeLabel}](${safeUrl})`;
  } else {
    insert = label === url ? url : `${label} (${url})`;
  }
  return {
    content: content.slice(0, start) + insert + content.slice(end),
    selectionStart: start + insert.length,
    selectionEnd: start + insert.length,
  };
}
