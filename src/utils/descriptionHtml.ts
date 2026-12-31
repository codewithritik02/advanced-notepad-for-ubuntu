/**
 * Strict allowlist sanitizer and plain-text utilities for rich note descriptions.
 *
 * Pure, zero-dependency, single-pass O(n) implementation that runs identically
 * in WebKitGTK/Chromium and Node.js (`--experimental-strip-types`) tests.
 *
 * Allowed tags: `b`, `i`, `u`, `s`, `ul`, `ol`, `li`, `p`, `div`, `br`.
 * Canonicalized aliases: `strong` -> `b`, `em` -> `i`, `strike`/`del` -> `s`.
 * All attributes, comments, and dangerous container elements are stripped.
 */

const ALLOWED_TAGS = new Set(["b", "i", "u", "s", "ul", "ol", "li", "p", "div", "br"]);

const TAG_ALIASES: Record<string, string> = {
  strong: "b",
  em: "i",
  strike: "s",
  del: "s",
};

const VOID_TAGS = new Set(["br", "hr", "meta", "link", "embed", "img", "input"]);

const WORD_BREAKING_TAGS = new Set([
  "br",
  "p",
  "div",
  "li",
  "ul",
  "ol",
  "h1",
  "h2",
  "h3",
  "h4",
  "h5",
  "h6",
  "blockquote",
  "tr",
  "hr",
]);

const DROPPED_CONTAINER_TAGS = new Set([
  "script",
  "style",
  "iframe",
  "object",
  "embed",
  "noscript",
  "template",
  "svg",
  "math",
  "head",
  "meta",
  "link",
]);

const NAMED_ENTITIES: Record<string, string> = {
  amp: "&",
  lt: "<",
  gt: ">",
  quot: '"',
  apos: "'",
  nbsp: "\u00a0",
};

function isAsciiAlpha(code: number): boolean {
  return (code >= 65 && code <= 90) || (code >= 97 && code <= 122);
}

/**
 * Returns true if the char immediately after `<` starts a plausible HTML tag or comment.
 * Keeps stray plain-text comparisons like `x < 5` intact instead of treating them as tags.
 */
function isPlausibleTagStart(src: string, indexAfterLt: number): boolean {
  if (indexAfterLt >= src.length) return false;
  const code = src.charCodeAt(indexAfterLt);
  return isAsciiAlpha(code) || code === 47 /* / */ || code === 33 /* ! */;
}

function escapeHtmlText(text: string): string {
  return text
    .replace(/&/g, "&amp;")
    .replace(/</g, "&lt;")
    .replace(/>/g, "&gt;");
}

function decodeHtmlEntities(text: string): string {
  if (!text.includes("&")) return text;
  return text.replace(/&(#x[0-9a-fA-F]{1,6}|#[0-9]{1,7}|[a-zA-Z]{2,8});/g, (full, entity: string) => {
    const lower = entity.toLowerCase();
    if (lower in NAMED_ENTITIES) return NAMED_ENTITIES[lower];
    if (entity.startsWith("#x") || entity.startsWith("#X")) {
      const cp = Number.parseInt(entity.slice(2), 16);
      if (Number.isFinite(cp) && cp >= 0 && cp <= 0x10ffff) return String.fromCodePoint(cp);
      return full;
    }
    if (entity.startsWith("#")) {
      const cp = Number.parseInt(entity.slice(1), 10);
      if (Number.isFinite(cp) && cp >= 0 && cp <= 0x10ffff) return String.fromCodePoint(cp);
      return full;
    }
    return full;
  });
}

function findTagEnd(src: string, startAfterLt: number): number {
  let quote = 0;
  for (let j = startAfterLt; j < src.length; j++) {
    const code = src.charCodeAt(j);
    if (quote !== 0) {
      if (code === quote) quote = 0;
    } else if (code === 34 /* " */ || code === 39 /* ' */) {
      quote = code;
    } else if (code === 62 /* > */) {
      return j;
    }
  }
  return -1;
}

interface ParsedTag {
  rawName: string;
  isClosing: boolean;
  isSelfClosing: boolean;
}

function parseTagBody(rawBody: string): ParsedTag {
  const trimmed = rawBody.trim();
  const isClosing = trimmed.startsWith("/");
  const nameSrc = isClosing ? trimmed.slice(1).trimStart() : trimmed;
  let nameEnd = nameSrc.length;
  for (let k = 0; k < nameSrc.length; k++) {
    const code = nameSrc.charCodeAt(k);
    if (code <= 32 || code === 47 /* / */) {
      nameEnd = k;
      break;
    }
  }
  const rawName = nameSrc.slice(0, nameEnd).toLowerCase();
  const isSelfClosing = trimmed.endsWith("/") || VOID_TAGS.has(rawName);
  return { rawName, isClosing, isSelfClosing };
}

/**
 * Extracts visible plain text from a description HTML string (single-pass O(n)).
 * Block/break tags emit whitespace so words never collapse together.
 * Dropped containers (`<script>`, `<style>`, etc.) and comments are removed entirely.
 */
export function stripDescriptionHtmlToText(html: string): string {
  if (!html) return "";
  if (!html.includes("<") && !html.includes("&")) return html;

  const len = html.length;
  const parts: string[] = [];
  let i = 0;
  let textStart = 0;
  let droppedDepth = 0;
  let droppedTag: string | null = null;

  const flushText = (end: number) => {
    if (end > textStart && droppedDepth === 0) {
      parts.push(decodeHtmlEntities(html.slice(textStart, end)));
    }
  };

  while (i < len) {
    if (html.charCodeAt(i) === 60 /* < */ && isPlausibleTagStart(html, i + 1)) {
      if (html.startsWith("<!--", i)) {
        flushText(i);
        const commentEnd = html.indexOf("-->", i + 4);
        if (commentEnd === -1) {
          textStart = len;
          break;
        }
        i = commentEnd + 3;
        textStart = i;
        continue;
      }

      const tagEnd = findTagEnd(html, i + 1);
      if (tagEnd === -1) {
        // Unclosed '<' at EOF: keep literal text
        i++;
        continue;
      }

      flushText(i);
      const { rawName, isClosing, isSelfClosing } = parseTagBody(html.slice(i + 1, tagEnd));

      if (droppedDepth > 0) {
        if (droppedTag && rawName === droppedTag) {
          if (isClosing) {
            droppedDepth--;
            if (droppedDepth === 0) droppedTag = null;
          } else if (!isSelfClosing) {
            droppedDepth++;
          }
        }
      } else if (!isClosing && DROPPED_CONTAINER_TAGS.has(rawName) && !isSelfClosing) {
        droppedDepth = 1;
        droppedTag = rawName;
        parts.push(" ");
      } else if (WORD_BREAKING_TAGS.has(rawName)) {
        parts.push(" ");
      }

      i = tagEnd + 1;
      textStart = i;
      continue;
    }
    i++;
  }

  flushText(len);
  return parts.join("");
}

/**
 * Counts visible words in a description (plain text or safe HTML).
 * Matches `count_description_words` in `src-tauri/src/storage/limits.rs`.
 */
export function countDescriptionWords(html: string): number {
  const plain = stripDescriptionHtmlToText(html);
  let count = 0;
  let inWord = false;
  for (let i = 0; i < plain.length; i++) {
    const code = plain.charCodeAt(i);
    if (code <= 32 || code === 160) {
      inWord = false;
    } else if (!inWord) {
      inWord = true;
      count++;
    }
  }
  return count;
}

/**
 * Sanitizes arbitrary HTML into canonical, attribute-free description HTML.
 * Idempotent: `sanitizeDescriptionHtml(sanitizeDescriptionHtml(x)) === sanitizeDescriptionHtml(x)`.
 * Empty visual artifacts (`<br>`, `<div><br></div>`, `<p>&nbsp;</p>`) collapse to `""`.
 */
export function sanitizeDescriptionHtml(input: string): string {
  if (!input) return "";

  const len = input.length;
  const out: string[] = [];
  const openStack: string[] = [];
  let i = 0;
  let textStart = 0;
  let droppedDepth = 0;
  let droppedTag: string | null = null;
  let hasVisibleContent = false;

  const flushText = (end: number) => {
    if (end <= textStart || droppedDepth > 0) return;
    const decoded = decodeHtmlEntities(input.slice(textStart, end));
    // Preserve spaces while tracking whether any non-whitespace character exists.
    if (!hasVisibleContent) {
      for (let k = 0; k < decoded.length; k++) {
        const c = decoded.charCodeAt(k);
        if (c > 32 && c !== 160) {
          hasVisibleContent = true;
          break;
        }
      }
    }
    out.push(escapeHtmlText(decoded));
  };

  while (i < len) {
    if (input.charCodeAt(i) === 60 /* < */ && isPlausibleTagStart(input, i + 1)) {
      if (input.startsWith("<!--", i)) {
        flushText(i);
        const commentEnd = input.indexOf("-->", i + 4);
        if (commentEnd === -1) {
          textStart = len;
          break;
        }
        i = commentEnd + 3;
        textStart = i;
        continue;
      }

      const tagEnd = findTagEnd(input, i + 1);
      if (tagEnd === -1) {
        i++;
        continue;
      }

      flushText(i);
      const { rawName, isClosing, isSelfClosing } = parseTagBody(input.slice(i + 1, tagEnd));

      if (droppedDepth > 0) {
        if (droppedTag && rawName === droppedTag) {
          if (isClosing) {
            droppedDepth--;
            if (droppedDepth === 0) droppedTag = null;
          } else if (!isSelfClosing) {
            droppedDepth++;
          }
        }
      } else if (!isClosing && DROPPED_CONTAINER_TAGS.has(rawName) && !isSelfClosing) {
        droppedDepth = 1;
        droppedTag = rawName;
      } else {
        const canonical = TAG_ALIASES[rawName] ?? rawName;
        if (ALLOWED_TAGS.has(canonical)) {
          if (canonical === "br") {
            if (!isClosing) out.push("<br>");
          } else if (isClosing) {
            const stackIdx = openStack.lastIndexOf(canonical);
            if (stackIdx !== -1) {
              while (openStack.length > stackIdx) {
                const popped = openStack.pop()!;
                out.push(`</${popped}>`);
              }
            }
          } else {
            out.push(`<${canonical}>`);
            openStack.push(canonical);
          }
        } else if (WORD_BREAKING_TAGS.has(rawName) && !isClosing && out.length > 0) {
          // Preserve visual separation when unwrapping disallowed block tags like <h1>, <blockquote>, <tr>.
          const last = out[out.length - 1];
          const isBlockBoundary =
            last === "<br>" ||
            last === "<div>" ||
            last === "</div>" ||
            last === "<p>" ||
            last === "</p>" ||
            last === "<li>" ||
            last === "</li>" ||
            last === "<ul>" ||
            last === "</ul>" ||
            last === "<ol>" ||
            last === "</ol>";
          if (!isBlockBoundary) {
            out.push("<br>");
          }
        }
      }

      i = tagEnd + 1;
      textStart = i;
      continue;
    }
    i++;
  }

  flushText(len);

  while (openStack.length > 0) {
    out.push(`</${openStack.pop()!}>`);
  }

  if (!hasVisibleContent) return "";
  return out.join("");
}

/**
 * Returns true if the stored string contains at least one plausible HTML tag.
 */
function containsHtmlTag(src: string): boolean {
  let idx = src.indexOf("<");
  while (idx !== -1) {
    if (isPlausibleTagStart(src, idx + 1) && findTagEnd(src, idx + 1) !== -1) {
      return true;
    }
    idx = src.indexOf("<", idx + 1);
  }
  return false;
}

/**
 * Converts pasted plain text into safe HTML preserving line breaks.
 */
export function plainTextToDescriptionHtml(text: string): string {
  if (!text) return "";
  return escapeHtmlText(text).replace(/\r\n|\r|\n/g, "<br>");
}

/**
 * Converts a stored description (legacy plain text or sanitized HTML) into safe HTML
 * for rendering inside the `contentEditable` description editor.
 */
export function descriptionToEditorHtml(stored: string): string {
  if (!stored) return "";
  if (!containsHtmlTag(stored)) {
    return plainTextToDescriptionHtml(stored);
  }
  return sanitizeDescriptionHtml(stored);
}
