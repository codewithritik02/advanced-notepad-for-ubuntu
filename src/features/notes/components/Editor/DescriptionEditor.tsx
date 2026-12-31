import { useCallback, useEffect, useLayoutEffect, useRef, useState } from "react";
import {
  descriptionToEditorHtml,
  plainTextToDescriptionHtml,
  sanitizeDescriptionHtml,
} from "../../../../utils/descriptionHtml";
import { MAX_NOTE_DESCRIPTION_WORDS } from "../../../../services/storage/limits";
import "./DescriptionEditor.css";

interface DescriptionEditorProps {
  /** Active note ID — used to resync the DOM cleanly when switching notes. */
  noteId: string | null;
  /** Stored description value (legacy plain text or sanitized HTML). */
  value: string;
  /** Visible (tag-free) word count computed by the parent editor. */
  wordCount: number;
  /** Read-only display (e.g. notes in Trash). Hides the mini formatting toolbar. */
  readOnly?: boolean;
  placeholder?: string;
  onChange: (sanitizedHtml: string) => void;
  /** Triggered on Ctrl/Cmd+S so explicit save works while focused in description. */
  onSaveShortcut?: () => void;
}

type FormatCommand =
  | "bold"
  | "italic"
  | "underline"
  | "strikeThrough"
  | "insertUnorderedList"
  | "insertOrderedList";

interface ActiveFormatState {
  bold: boolean;
  italic: boolean;
  underline: boolean;
  strikeThrough: boolean;
  unorderedList: boolean;
  orderedList: boolean;
}

const EMPTY_FORMATS: ActiveFormatState = {
  bold: false,
  italic: false,
  underline: false,
  strikeThrough: false,
  unorderedList: false,
  orderedList: false,
};

const ICON_PROPS = {
  width: 13,
  height: 13,
  viewBox: "0 0 24 24",
  fill: "none",
  stroke: "currentColor",
  strokeWidth: 2,
  strokeLinecap: "round",
  strokeLinejoin: "round",
} as const;

const BoldIcon = () => (
  <svg {...ICON_PROPS} strokeWidth={2.3}>
    <path d="M6 4h8a4 4 0 0 1 4 4 4 4 0 0 1-4 4H6z" />
    <path d="M6 12h9a4 4 0 0 1 4 4 4 4 0 0 1-4 4H6z" />
  </svg>
);

const ItalicIcon = () => (
  <svg {...ICON_PROPS}>
    <line x1="19" y1="4" x2="10" y2="4" />
    <line x1="14" y1="20" x2="5" y2="20" />
    <line x1="15" y1="4" x2="9" y2="20" />
  </svg>
);

const UnderlineIcon = () => (
  <svg {...ICON_PROPS}>
    <path d="M6 3v7a6 6 0 0 0 12 0V3" />
    <line x1="4" y1="21" x2="20" y2="21" />
  </svg>
);

const StrikeIcon = () => (
  <svg {...ICON_PROPS}>
    <path d="M16 4H9a3 3 0 0 0-2.83 4" />
    <path d="M14 12a4 4 0 0 1 0 8H6" />
    <line x1="4" y1="12" x2="20" y2="12" />
  </svg>
);

const BulletListIcon = () => (
  <svg {...ICON_PROPS}>
    <line x1="8" y1="6" x2="21" y2="6" />
    <line x1="8" y1="12" x2="21" y2="12" />
    <line x1="8" y1="18" x2="21" y2="18" />
    <line x1="3" y1="6" x2="3.01" y2="6" />
    <line x1="3" y1="12" x2="3.01" y2="12" />
    <line x1="3" y1="18" x2="3.01" y2="18" />
  </svg>
);

const NumberedListIcon = () => (
  <svg {...ICON_PROPS}>
    <line x1="10" y1="6" x2="21" y2="6" />
    <line x1="10" y1="12" x2="21" y2="12" />
    <line x1="10" y1="18" x2="21" y2="18" />
    <path d="M4 6h1v4" />
    <path d="M4 10h2" />
    <path d="M6 18H4c0-1 2-2 2-3s-1-1.5-2-1" />
  </svg>
);

const ClearFormatIcon = () => (
  <svg {...ICON_PROPS}>
    <path d="M4 7V4h16v3" />
    <path d="M9 20h6" />
    <path d="M12 4v7" />
    <line x1="3" y1="21" x2="21" y2="3" />
  </svg>
);

function keepFocus(event: React.MouseEvent) {
  event.preventDefault();
}

function queryFormats(root: HTMLElement | null): ActiveFormatState {
  if (!root || document.activeElement !== root) return EMPTY_FORMATS;
  try {
    return {
      bold: document.queryCommandState("bold"),
      italic: document.queryCommandState("italic"),
      underline: document.queryCommandState("underline"),
      strikeThrough: document.queryCommandState("strikeThrough"),
      unorderedList: document.queryCommandState("insertUnorderedList"),
      orderedList: document.queryCommandState("insertOrderedList"),
    };
  } catch {
    return EMPTY_FORMATS;
  }
}

function isSelectionInsideList(root: HTMLElement): boolean {
  const selection = window.getSelection();
  if (!selection || selection.rangeCount === 0) return false;
  let node: Node | null = selection.anchorNode;
  while (node && node !== root) {
    if (node.nodeType === Node.ELEMENT_NODE && (node as HTMLElement).tagName === "LI") {
      return true;
    }
    node = node.parentNode;
  }
  return false;
}

function insertSanitizedHtmlAtCursor(root: HTMLElement, safeHtml: string) {
  // Prefer execCommand so paste integrates cleanly with the browser's native undo stack.
  let inserted = false;
  try {
    inserted = document.execCommand("insertHTML", false, safeHtml);
  } catch {
    inserted = false;
  }
  if (inserted) return;

  const selection = window.getSelection();
  if (!selection || selection.rangeCount === 0) return;
  const range = selection.getRangeAt(0);
  if (!root.contains(range.commonAncestorContainer)) return;
  range.deleteContents();
  const template = document.createElement("template");
  template.innerHTML = safeHtml;
  const fragment = template.content;
  const lastNode = fragment.lastChild;
  range.insertNode(fragment);
  if (lastNode) {
    const nextRange = document.createRange();
    nextRange.setStartAfter(lastNode);
    nextRange.collapse(true);
    selection.removeAllRanges();
    selection.addRange(nextRange);
  }
}

/**
 * Compact, bordered rich-text description field with an integrated mini toolbar
 * (bold, italic, underline, strikethrough, bullet list, numbered list, clear formatting).
 *
 * Uses strict allowlist sanitization on every emitted value and paste so stored data
 * stays clean, safe, and lightweight without any third-party editor dependency.
 * Native undo/redo is preserved because `innerHTML` is never overwritten while typing.
 */
export function DescriptionEditor({
  noteId,
  value,
  wordCount,
  readOnly = false,
  placeholder = "Add a description...",
  onChange,
  onSaveShortcut,
}: DescriptionEditorProps) {
  const editorRef = useRef<HTMLDivElement>(null);
  const lastSyncedValueRef = useRef<string | null>(null);
  const lastSyncedNoteIdRef = useRef<string | null>(null);
  const isComposingRef = useRef(false);
  const [isFocused, setIsFocused] = useState(false);
  const [isEmpty, setIsEmpty] = useState(() => !value || sanitizeDescriptionHtml(descriptionToEditorHtml(value)) === "");
  const [formats, setFormats] = useState<ActiveFormatState>(EMPTY_FORMATS);

  const isOverLimit = wordCount > MAX_NOTE_DESCRIPTION_WORDS;
  const isNearLimit = wordCount >= 400;

  const syncFormatState = useCallback(() => {
    const next = queryFormats(editorRef.current);
    setFormats((prev) =>
      prev.bold === next.bold &&
      prev.italic === next.italic &&
      prev.underline === next.underline &&
      prev.strikeThrough === next.strikeThrough &&
      prev.unorderedList === next.unorderedList &&
      prev.orderedList === next.orderedList
        ? prev
        : next,
    );
  }, []);

  // Only push HTML into contentEditable when switching notes or receiving an external change.
  useLayoutEffect(() => {
    const el = editorRef.current;
    if (!el) return;
    const noteChanged = lastSyncedNoteIdRef.current !== noteId;
    if (!noteChanged && lastSyncedValueRef.current === value) {
      return;
    }
    const safeHtml = descriptionToEditorHtml(value);
    el.innerHTML = safeHtml;
    lastSyncedNoteIdRef.current = noteId;
    lastSyncedValueRef.current = value;
    setIsEmpty(safeHtml === "");
    if (noteChanged) {
      setFormats(EMPTY_FORMATS);
    }
  }, [noteId, value]);

  // Listen to selection changes only while focused to keep idle cost at zero.
  useEffect(() => {
    if (!isFocused || readOnly) return;
    const handleSelectionChange = () => syncFormatState();
    document.addEventListener("selectionchange", handleSelectionChange);
    return () => document.removeEventListener("selectionchange", handleSelectionChange);
  }, [isFocused, readOnly, syncFormatState]);

  const emitCurrentHtml = useCallback(() => {
    const el = editorRef.current;
    if (!el || readOnly) return;
    const clean = sanitizeDescriptionHtml(el.innerHTML);
    setIsEmpty(clean === "");
    if (clean !== lastSyncedValueRef.current) {
      lastSyncedValueRef.current = clean;
      onChange(clean);
    }
  }, [onChange, readOnly]);

  const runCommand = useCallback(
    (command: FormatCommand | "removeFormat") => {
      const el = editorRef.current;
      if (!el || readOnly) return;
      if (document.activeElement !== el) {
        el.focus({ preventScroll: true });
      }
      try {
        document.execCommand(command, false);
      } catch {
        // Gracefully ignore unsupported commands in constrained webviews.
      }
      emitCurrentHtml();
      syncFormatState();
    },
    [emitCurrentHtml, readOnly, syncFormatState],
  );

  const handleInput = () => {
    if (isComposingRef.current || readOnly) return;
    emitCurrentHtml();
    syncFormatState();
  };

  const handlePaste = (event: React.ClipboardEvent<HTMLDivElement>) => {
    if (readOnly) return;
    const el = editorRef.current;
    if (!el) return;
    event.preventDefault();
    const htmlData = event.clipboardData.getData("text/html");
    const plainData = event.clipboardData.getData("text/plain");
    const safeHtml = htmlData
      ? sanitizeDescriptionHtml(htmlData)
      : plainTextToDescriptionHtml(plainData);
    if (!safeHtml) return;
    insertSanitizedHtmlAtCursor(el, safeHtml);
    emitCurrentHtml();
    syncFormatState();
  };

  const handleKeyDown = (event: React.KeyboardEvent<HTMLDivElement>) => {
    if (event.nativeEvent.isComposing) return;

    const isMod = event.ctrlKey || event.metaKey;
    const key = event.key.toLowerCase();

    if (isMod && key === "s") {
      event.preventDefault();
      event.stopPropagation();
      onSaveShortcut?.();
      return;
    }

    if (readOnly) return;

    if (isMod && !event.altKey) {
      if (!event.shiftKey && key === "b") {
        event.preventDefault();
        event.stopPropagation();
        runCommand("bold");
        return;
      }
      if (!event.shiftKey && key === "i") {
        event.preventDefault();
        event.stopPropagation();
        runCommand("italic");
        return;
      }
      if (!event.shiftKey && key === "u") {
        event.preventDefault();
        event.stopPropagation();
        runCommand("underline");
        return;
      }
      if (event.shiftKey && key === "x") {
        event.preventDefault();
        event.stopPropagation();
        runCommand("strikeThrough");
        return;
      }
    }

    if (event.key === "Tab" && editorRef.current && isSelectionInsideList(editorRef.current)) {
      event.preventDefault();
      event.stopPropagation();
      try {
        document.execCommand(event.shiftKey ? "outdent" : "indent", false);
      } catch {
        // Ignore if unsupported
      }
      emitCurrentHtml();
      syncFormatState();
    }
  };

  const handleBlur = () => {
    setIsFocused(false);
    setFormats(EMPTY_FORMATS);
    const el = editorRef.current;
    if (!el || readOnly) return;
    const clean = sanitizeDescriptionHtml(el.innerHTML);
    // Only normalize live DOM when leaving focus with leftover disallowed markup/empty artifacts.
    if (clean === "" && el.innerHTML !== "") {
      el.innerHTML = "";
    } else if (/(?:\s(?:style|class|href|src|on\w+)\s*=|<(?:span|font|a|img|script|style|iframe|object|embed)\b)/i.test(el.innerHTML)) {
      el.innerHTML = clean;
    }
    setIsEmpty(clean === "");
    if (clean !== lastSyncedValueRef.current) {
      lastSyncedValueRef.current = clean;
      onChange(clean);
    }
  };

  const wrapClassName = [
    "description-editor",
    isFocused ? "is-focused" : "",
    readOnly ? "is-read-only" : "",
    isOverLimit ? "is-error" : isNearLimit ? "is-warning" : "",
  ]
    .filter(Boolean)
    .join(" ");

  return (
    <div className={wrapClassName}>
      {!readOnly && (
        <div className="description-editor-toolbar" role="toolbar" aria-label="Description formatting">
          <div className="description-editor-tools">
            <button
              type="button"
              className={`description-tool-btn${formats.bold ? " is-active" : ""}`}
              title="Bold (Ctrl+B)"
              aria-label="Description bold"
              aria-pressed={formats.bold}
              onMouseDown={keepFocus}
              onClick={() => runCommand("bold")}
            >
              <BoldIcon />
            </button>
            <button
              type="button"
              className={`description-tool-btn${formats.italic ? " is-active" : ""}`}
              title="Italic (Ctrl+I)"
              aria-label="Description italic"
              aria-pressed={formats.italic}
              onMouseDown={keepFocus}
              onClick={() => runCommand("italic")}
            >
              <ItalicIcon />
            </button>
            <button
              type="button"
              className={`description-tool-btn${formats.underline ? " is-active" : ""}`}
              title="Underline (Ctrl+U)"
              aria-label="Description underline"
              aria-pressed={formats.underline}
              onMouseDown={keepFocus}
              onClick={() => runCommand("underline")}
            >
              <UnderlineIcon />
            </button>
            <button
              type="button"
              className={`description-tool-btn${formats.strikeThrough ? " is-active" : ""}`}
              title="Strikethrough (Ctrl+Shift+X)"
              aria-label="Description strikethrough"
              aria-pressed={formats.strikeThrough}
              onMouseDown={keepFocus}
              onClick={() => runCommand("strikeThrough")}
            >
              <StrikeIcon />
            </button>

            <span className="description-tool-divider" aria-hidden="true" />

            <button
              type="button"
              className={`description-tool-btn${formats.unorderedList ? " is-active" : ""}`}
              title="Bullet list"
              aria-label="Description bullet list"
              aria-pressed={formats.unorderedList}
              onMouseDown={keepFocus}
              onClick={() => runCommand("insertUnorderedList")}
            >
              <BulletListIcon />
            </button>
            <button
              type="button"
              className={`description-tool-btn${formats.orderedList ? " is-active" : ""}`}
              title="Numbered list"
              aria-label="Description numbered list"
              aria-pressed={formats.orderedList}
              onMouseDown={keepFocus}
              onClick={() => runCommand("insertOrderedList")}
            >
              <NumberedListIcon />
            </button>

            <span className="description-tool-divider" aria-hidden="true" />

            <button
              type="button"
              className="description-tool-btn"
              title="Clear formatting"
              aria-label="Clear description formatting"
              onMouseDown={keepFocus}
              onClick={() => runCommand("removeFormat")}
            >
              <ClearFormatIcon />
            </button>
          </div>

          <span className="description-editor-counter" aria-live="polite">
            {wordCount} / {MAX_NOTE_DESCRIPTION_WORDS} words
          </span>
        </div>
      )}

      <div
        ref={editorRef}
        className="description-editor-content selectable-text"
        contentEditable={!readOnly}
        suppressContentEditableWarning
        role="textbox"
        aria-multiline="true"
        aria-label="Note description"
        aria-readonly={readOnly || undefined}
        aria-invalid={isOverLimit || undefined}
        data-empty={isEmpty ? "true" : "false"}
        data-placeholder={readOnly ? "" : placeholder}
        spellCheck
        onFocus={() => {
          setIsFocused(true);
          syncFormatState();
        }}
        onBlur={handleBlur}
        onInput={handleInput}
        onPaste={handlePaste}
        onKeyDown={handleKeyDown}
        onCompositionStart={() => {
          isComposingRef.current = true;
        }}
        onCompositionEnd={() => {
          isComposingRef.current = false;
          emitCurrentHtml();
          syncFormatState();
        }}
      />
    </div>
  );
}
