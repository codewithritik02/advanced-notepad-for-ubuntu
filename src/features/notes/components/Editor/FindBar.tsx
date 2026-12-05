import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import {
  findMatches,
  matchIndexFrom,
  replaceAllMatches,
  replaceMatch,
  stepIndex,
  type FindMatch,
} from "../../utils/findInNote";
import "./FindBar.css";

interface FindBarProps {
  content: string;
  mode: "edit" | "preview";
  readOnly: boolean;
  /** Rendered preview element, searched when mode is "preview". */
  previewRootRef: React.RefObject<HTMLElement | null>;
  /** Text to search for when the bar opens (current selection). */
  initialQuery: string;
  /** Caret position in the editor; the first match at/after it becomes active. */
  getCursor: () => number;
  /** Edit mode: matches to paint behind the textarea (null clears). */
  onHighlight: (matches: FindMatch[] | null, active: number) => void;
  /** Edit mode: scroll the active match into view. */
  onReveal: (start: number) => void;
  onReplaceContent: (content: string, cursor: number) => void;
  onClose: () => void;
}

type HighlightRegistry = { set(name: string, h: unknown): void; delete(name: string): void };
const getRegistry = (): HighlightRegistry | null =>
  (typeof CSS !== "undefined" && (CSS as unknown as { highlights?: HighlightRegistry }).highlights) || null;
const HighlightCtor = (globalThis as unknown as { Highlight?: new (...r: Range[]) => unknown }).Highlight;

function collectPreviewRanges(root: HTMLElement, query: string, caseSensitive: boolean): Range[] {
  const ranges: Range[] = [];
  const walker = document.createTreeWalker(root, NodeFilter.SHOW_TEXT);
  for (let node = walker.nextNode(); node; node = walker.nextNode()) {
    const text = node.nodeValue ?? "";
    for (const m of findMatches(text, query, { caseSensitive })) {
      const r = document.createRange();
      r.setStart(node, m.start);
      r.setEnd(node, m.end);
      ranges.push(r);
    }
  }
  return ranges;
}

export function FindBar({
  content,
  mode,
  readOnly,
  previewRootRef,
  initialQuery,
  getCursor,
  onHighlight,
  onReveal,
  onReplaceContent,
  onClose,
}: FindBarProps) {
  const [query, setQuery] = useState(initialQuery);
  const [replacement, setReplacement] = useState("");
  const [caseSensitive, setCaseSensitive] = useState(false);
  const [showReplace, setShowReplace] = useState(false);
  const [active, setActive] = useState(0);
  const [previewRanges, setPreviewRanges] = useState<Range[]>([]);
  const inputRef = useRef<HTMLInputElement>(null);
  const seededRef = useRef(false);

  const editMatches = useMemo(
    () => (mode === "edit" ? findMatches(content, query, { caseSensitive }) : []),
    [mode, content, query, caseSensitive],
  );
  // An empty query never has matches, even for the one render before the preview ranges are recollected.
  const shownRanges = query ? previewRanges : [];
  const count = mode === "edit" ? editMatches.length : shownRanges.length;
  const current = count === 0 ? -1 : Math.min(active, count - 1);

  useEffect(() => {
    inputRef.current?.focus();
    inputRef.current?.select();
  }, []);

  // Preview: collect text ranges from the rendered DOM after every content/query change.
  useEffect(() => {
    if (mode !== "preview") {
      setPreviewRanges([]);
      return;
    }
    const root = previewRootRef.current;
    setPreviewRanges(root && query ? collectPreviewRanges(root, query, caseSensitive) : []);
  }, [mode, content, query, caseSensitive, previewRootRef]);

  // First query: start from the caret instead of the top of the note.
  useEffect(() => {
    if (!query || seededRef.current) return;
    seededRef.current = true;
    if (mode === "edit") setActive(Math.max(0, matchIndexFrom(editMatches, getCursor())));
  }, [query, mode, editMatches, getCursor]);
  useEffect(() => {
    if (!query) seededRef.current = false;
  }, [query]);

  // Paint highlights and reveal the active match.
  useEffect(() => {
    if (mode === "edit") {
      onHighlight(query ? editMatches : null, current);
      if (current >= 0) onReveal(editMatches[current].start);
      return () => onHighlight(null, -1);
    }
    const registry = getRegistry();
    if (!registry || !HighlightCtor) return;
    registry.delete("find-match");
    registry.delete("find-active");
    if (shownRanges.length) {
      registry.set("find-match", new HighlightCtor(...shownRanges));
      if (current >= 0) {
        registry.set("find-active", new HighlightCtor(shownRanges[current]));
        shownRanges[current].startContainer.parentElement?.scrollIntoView({ block: "center" });
      }
    }
    return () => {
      registry.delete("find-match");
      registry.delete("find-active");
    };
    // onHighlight/onReveal are stable callbacks from the editor.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [mode, editMatches, previewRanges, current, query]);

  const step = useCallback(
    (direction: 1 | -1) => setActive(stepIndex(current, count, direction)),
    [current, count],
  );

  const canReplace = mode === "edit" && !readOnly;

  const replaceCurrent = () => {
    if (!canReplace || current < 0) return;
    const result = replaceMatch(content, editMatches[current], replacement);
    onReplaceContent(result.content, result.cursor);
  };

  const replaceAll = () => {
    if (!canReplace || count === 0) return;
    const result = replaceAllMatches(content, query, replacement, { caseSensitive });
    onReplaceContent(result.content, 0);
  };

  const onKeyDown = (e: React.KeyboardEvent) => {
    if (e.key === "Escape") {
      e.preventDefault();
      e.stopPropagation();
      onClose();
    } else if (e.key === "Enter") {
      e.preventDefault();
      if ((e.target as HTMLElement).dataset.role === "replace") replaceCurrent();
      else step(e.shiftKey ? -1 : 1);
    }
  };

  return (
    <div className="find-bar" role="search" aria-label="Find in note" onKeyDown={onKeyDown}>
      <div className="find-field">
        <input
          ref={inputRef}
          className="find-input"
          type="text"
          placeholder="Find in note"
          value={query}
          onChange={(e) => {
            setQuery(e.target.value);
            setActive(0);
          }}
          aria-label="Find in note"
          spellCheck={false}
        />
        {query && (
          <span className="find-count" aria-live="polite">
            {count === 0 ? "No results" : `${current + 1} of ${count}`}
          </span>
        )}
        <button type="button" className="find-clear" title="Close (Esc)" aria-label="Close find" onClick={onClose}>✕</button>
      </div>
        <button type="button" className="find-btn" title="Previous match (Shift+Enter)" aria-label="Previous match" disabled={count === 0} onClick={() => step(-1)}>↑</button>
        <button type="button" className="find-btn" title="Next match (Enter)" aria-label="Next match" disabled={count === 0} onClick={() => step(1)}>↓</button>
        <button
          type="button"
          className={`find-btn ${caseSensitive ? "is-active" : ""}`}
          title="Match case"
          aria-label="Match case"
          aria-pressed={caseSensitive}
          onClick={() => {
            setCaseSensitive((v) => !v);
            setActive(0);
          }}
        >
          Aa
        </button>
        {canReplace && (
          <button
            type="button"
            className={`find-btn ${showReplace ? "is-active" : ""}`}
            title="Replace"
            aria-label="Toggle replace"
            aria-pressed={showReplace}
            onClick={() => setShowReplace((v) => !v)}
          >
            ⇄
          </button>
        )}
      {canReplace && showReplace && (
        <div className="find-row find-replace-pop">
          <input
            className="find-input"
            data-role="replace"
            type="text"
            placeholder="Replace with"
            value={replacement}
            onChange={(e) => setReplacement(e.target.value)}
            aria-label="Replace with"
            spellCheck={false}
          />
          <button type="button" className="find-btn find-btn-text" disabled={current < 0} onClick={replaceCurrent}>Replace</button>
          <button type="button" className="find-btn find-btn-text" disabled={count === 0} onClick={replaceAll}>Replace all</button>
        </div>
      )}
    </div>
  );
}
