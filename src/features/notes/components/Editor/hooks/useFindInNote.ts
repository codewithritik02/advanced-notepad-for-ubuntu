import { useCallback, useEffect, useState, type RefObject } from "react";
import type { FindMatch } from "../../../utils/findInNote";

interface UseFindInNoteOptions {
  noteId: string | null | undefined;
  contentRef: RefObject<HTMLTextAreaElement | null>;
  scrollAreaRef: RefObject<HTMLDivElement | null>;
  onReplaceContent: (next: string, cursor: number) => void;
}

/**
 * Manages in-note find/replace state, Ctrl/Cmd+F interception, match highlights,
 * and textarea scroll reveal.
 */
export function useFindInNote({
  noteId,
  contentRef,
  scrollAreaRef,
  onReplaceContent,
}: UseFindInNoteOptions) {
  const [isFindOpen, setIsFindOpen] = useState(false);
  const [findSeed, setFindSeed] = useState("");
  const [findHighlight, setFindHighlight] = useState<{ matches: FindMatch[]; active: number } | null>(null);

  const openFind = useCallback(() => {
    if (!noteId) return;
    const ta = contentRef.current;
    const picked =
      ta && ta.selectionStart !== ta.selectionEnd ? ta.value.slice(ta.selectionStart, ta.selectionEnd) : "";
    setFindSeed(picked.includes("\n") || picked.length > 200 ? "" : picked);
    setIsFindOpen(true);
  }, [noteId, contentRef]);

  const closeFind = useCallback(() => {
    setIsFindOpen(false);
    setFindHighlight(null);
    requestAnimationFrame(() => contentRef.current?.focus({ preventScroll: true }));
  }, [contentRef]);

  // Capture phase so Ctrl+F searches inside the open note instead of the global note search.
  useEffect(() => {
    if (!noteId) return;
    const onKey = (e: KeyboardEvent) => {
      if ((e.ctrlKey || e.metaKey) && !e.altKey && !e.shiftKey && e.key.toLowerCase() === "f") {
        e.preventDefault();
        e.stopPropagation();
        openFind();
      }
    };
    window.addEventListener("keydown", onKey, true);
    return () => window.removeEventListener("keydown", onKey, true);
  }, [noteId, openFind]);

  useEffect(() => {
    setIsFindOpen(false);
    setFindHighlight(null);
  }, [noteId]);

  const handleFindHighlight = useCallback((matches: FindMatch[] | null, active: number) => {
    setFindHighlight(matches ? { matches, active } : null);
  }, []);

  const handleFindReveal = useCallback(
    (start: number) => {
      const ta = contentRef.current;
      const area = scrollAreaRef.current;
      if (!ta || !area) return;
      // Measure where `start` lands by laying the preceding text out in a hidden copy of the textarea.
      const cs = window.getComputedStyle(ta);
      const mirror = document.createElement("div");
      mirror.style.cssText =
        "position:absolute;visibility:hidden;top:0;left:-9999px;white-space:pre-wrap;word-break:break-word;" +
        `width:${ta.clientWidth}px;font:${cs.font};letter-spacing:${cs.letterSpacing};line-height:${cs.lineHeight};tab-size:${cs.tabSize}`;
      mirror.textContent = ta.value.slice(0, start);
      const marker = document.createElement("span");
      marker.textContent = "\u200b";
      mirror.appendChild(marker);
      document.body.appendChild(mirror);
      const offsetTop = marker.offsetTop;
      document.body.removeChild(mirror);
      const taTop = ta.getBoundingClientRect().top - area.getBoundingClientRect().top + area.scrollTop;
      const target = taTop + offsetTop;
      if (target < area.scrollTop + 24 || target > area.scrollTop + area.clientHeight - 48) {
        area.scrollTo({ top: Math.max(0, target - area.clientHeight / 3) });
      }
    },
    [contentRef, scrollAreaRef]
  );

  const handleFindReplace = useCallback(
    (next: string, cursor: number) => {
      onReplaceContent(next, cursor);
    },
    [onReplaceContent]
  );

  return {
    isFindOpen,
    findSeed,
    findHighlight,
    openFind,
    closeFind,
    handleFindHighlight,
    handleFindReveal,
    handleFindReplace,
  };
}
