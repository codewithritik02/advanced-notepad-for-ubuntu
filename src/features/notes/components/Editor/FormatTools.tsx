import { useEffect, useRef, useState } from "react";
import {
  HIGHLIGHT_COLORS,
  TEXT_COLORS,
  TEXT_SIZES,
  type ActiveFormats,
  type InlineFormat,
  type LineFormat,
} from "../../utils/inlineFormat";
import "./FormatTools.css";

interface FormatToolsProps {
  /** False for read-only notes and Preview mode. */
  enabled: boolean;
  /** True while the note text has a non-empty selection. */
  hasSelection: boolean;
  /** Styles the selection already has; shown as active buttons. */
  formats: ActiveFormats;
  onApply: (format: InlineFormat) => void;
}

type PanelName = "highlight" | "color" | "size" | null;

const keepSelection = (e: React.MouseEvent) => e.preventDefault();

const svgProps = {
  width: 14,
  height: 14,
  viewBox: "0 0 24 24",
  fill: "none",
  stroke: "currentColor",
  strokeWidth: 2,
  strokeLinecap: "round",
  strokeLinejoin: "round",
} as const;

const StrikeIcon = () => (
  <svg {...svgProps}>
    <path d="M16 4H9a3 3 0 0 0-2.83 4" />
    <path d="M14 12a4 4 0 0 1 0 8H6" />
    <line x1="4" y1="12" x2="20" y2="12" />
  </svg>
);

const UnderlineIcon = () => (
  <svg {...svgProps}>
    <path d="M6 3v7a6 6 0 0 0 12 0V3" />
    <line x1="4" y1="21" x2="20" y2="21" />
  </svg>
);

const HighlightIcon = () => (
  <svg {...svgProps}>
    <path d="m9 11-6 6v3h9l3-3" />
    <path d="m22 12-4.6 4.6a2 2 0 0 1-2.8 0l-5.2-5.2a2 2 0 0 1 0-2.8L14 4" />
  </svg>
);

const TextColorIcon = () => (
  <svg {...svgProps}>
    <path d="M4 20h16" />
    <path d="m6 16 6-12 6 12" />
    <path d="M8 12h8" />
  </svg>
);

const TextSizeIcon = () => (
  <svg {...svgProps}>
    <path d="M4 7V4h13v3" />
    <path d="M10.5 20V4" />
    <path d="M7 20h7" />
    <path d="M16 12h5M18.5 12v8" />
  </svg>
);

const ClearFormatIcon = () => (
  <svg {...svgProps}>
    <path d="M4 7V4h16v3" />
    <path d="M9 20h6" />
    <path d="M12 4v7" />
    <line x1="3" y1="21" x2="21" y2="3" />
  </svg>
);

/**
 * Selection formatting buttons (strikethrough, underline, highlighter, text colour, size, clear).
 * Buttons never take focus from the note text, so its selection stays intact.
 */
export function FormatTools({ enabled, hasSelection, formats, onApply }: FormatToolsProps) {
  const [panel, setPanel] = useState<PanelName>(null);
  const rootRef = useRef<HTMLDivElement>(null);
  const active = enabled && hasSelection;
  // With no selection, a caret inside a styled run can still change/remove that style.
  const canUse = (key: keyof ActiveFormats) => enabled && (hasSelection || !!formats[key]);

  useEffect(() => {
    if (!panel) return;
    const onPointerDown = (event: MouseEvent) => {
      if (!rootRef.current?.contains(event.target as Node)) setPanel(null);
    };
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.key === "Escape") setPanel(null);
    };
    document.addEventListener("mousedown", onPointerDown);
    document.addEventListener("keydown", onKeyDown);
    return () => {
      document.removeEventListener("mousedown", onPointerDown);
      document.removeEventListener("keydown", onKeyDown);
    };
  }, [panel]);

  useEffect(() => {
    if (!active) setPanel(null);
  }, [active]);

  const apply = (format: InlineFormat) => {
    setPanel(null);
    onApply(format);
  };

  const togglePanel = (name: Exclude<PanelName, null>) => setPanel((prev) => (prev === name ? null : name));

  const hint = enabled ? (hasSelection ? "" : " - select some text first") : "";

  return (
    <div className="toolbar-group format-tools" ref={rootRef}>
      <button
        type="button"
        className={`toolbar-btn ${formats.del?.full ? "is-active" : ""}`}
        aria-pressed={!!formats.del?.full}
        title={`Strikethrough (Ctrl+Shift+X)${hint}`}
        aria-label="Strikethrough"
        disabled={!canUse("del")}
        onMouseDown={keepSelection}
        onClick={() => apply({ kind: "del" })}
      >
        <StrikeIcon />
      </button>
      <button
        type="button"
        className={`toolbar-btn ${formats.u?.full ? "is-active" : ""}`}
        aria-pressed={!!formats.u?.full}
        title={`Underline (Ctrl+U)${hint}`}
        aria-label="Underline"
        disabled={!canUse("u")}
        onMouseDown={keepSelection}
        onClick={() => apply({ kind: "u" })}
      >
        <UnderlineIcon />
      </button>

      <div className="format-popover-anchor">
        <button
          type="button"
          className={`toolbar-btn ${panel === "highlight" || formats.highlight ? "is-active" : ""}`}
          title={`Highlighter (Ctrl+Shift+H)${hint}`}
          aria-label="Highlighter"
          aria-haspopup="true"
          aria-expanded={panel === "highlight"}
          disabled={!canUse("highlight")}
          onMouseDown={keepSelection}
          onClick={() => togglePanel("highlight")}
        >
          <HighlightIcon />
        </button>
        {panel === "highlight" && (
          <div className="format-panel" role="group" aria-label="Highlight colour">
            <button
              type="button"
              className="format-swatch format-swatch-none"
              title="No highlight"
              aria-label="No highlight"
              disabled={!formats.highlight}
              onMouseDown={keepSelection}
              onClick={() => apply({ kind: "remove", target: "highlight" })}
            />
            {HIGHLIGHT_COLORS.map((c) => (
              <button
                key={c.value}
                type="button"
                className={`format-swatch ${formats.highlight?.value === c.value ? "is-current" : ""}`}
                style={{ backgroundColor: c.value }}
                title={`${c.name} highlight`}
                aria-label={`${c.name} highlight`}
                onMouseDown={keepSelection}
                onClick={() => apply({ kind: "highlight", color: c.value })}
              />
            ))}
          </div>
        )}
      </div>

      <div className="format-popover-anchor">
        <button
          type="button"
          className={`toolbar-btn ${panel === "color" || formats.color ? "is-active" : ""}`}
          title={`Text colour${hint}`}
          aria-label="Text colour"
          aria-haspopup="true"
          aria-expanded={panel === "color"}
          disabled={!canUse("color")}
          onMouseDown={keepSelection}
          onClick={() => togglePanel("color")}
        >
          <TextColorIcon />
        </button>
        {panel === "color" && (
          <div className="format-panel" role="group" aria-label="Text colour">
            <button
              type="button"
              className="format-swatch format-swatch-none"
              title="Default text colour"
              aria-label="Default text colour"
              disabled={!formats.color}
              onMouseDown={keepSelection}
              onClick={() => apply({ kind: "remove", target: "color" })}
            />
            {TEXT_COLORS.map((c) => (
              <button
                key={c.value}
                type="button"
                className={`format-swatch format-swatch-text ${formats.color?.value === c.value ? "is-current" : ""}`}
                style={{ backgroundColor: c.value }}
                title={`${c.name} text`}
                aria-label={`${c.name} text`}
                onMouseDown={keepSelection}
                onClick={() => apply({ kind: "color", color: c.value })}
              />
            ))}
          </div>
        )}
      </div>

      <div className="format-popover-anchor">
        <button
          type="button"
          className={`toolbar-btn ${panel === "size" || formats.size ? "is-active" : ""}`}
          title={`Text size${hint}`}
          aria-label="Text size"
          aria-haspopup="true"
          aria-expanded={panel === "size"}
          disabled={!canUse("size")}
          onMouseDown={keepSelection}
          onClick={() => togglePanel("size")}
        >
          <TextSizeIcon />
        </button>
        {panel === "size" && (
          <div className="format-panel format-panel-list" role="group" aria-label="Text size">
            <button
              type="button"
              className="format-size-option"
              disabled={!formats.size}
              onMouseDown={keepSelection}
              onClick={() => apply({ kind: "remove", target: "size" })}
            >
              Normal size
            </button>
            {TEXT_SIZES.map((s) => (
              <button
                key={s.value}
                type="button"
                className={`format-size-option ${formats.size?.value === s.value ? "is-current" : ""}`}
                style={{ fontSize: s.value }}
                onMouseDown={keepSelection}
                onClick={() => apply({ kind: "size", size: s.value })}
              >
                {s.name}
              </button>
            ))}
          </div>
        )}
      </div>

      <button
        type="button"
        className="toolbar-btn"
        title={`Clear all formatting${hint}`}
        aria-label="Clear formatting"
        disabled={!active}
        onMouseDown={keepSelection}
        onClick={() => apply({ kind: "clear" })}
      >
        <ClearFormatIcon />
      </button>
    </div>
  );
}

interface BasicToolsProps {
  enabled: boolean;
  hasSelection: boolean;
  formats: ActiveFormats;
  onApply: (format: InlineFormat) => void;
  onLine: (format: LineFormat) => void;
}

const BoldIcon = () => (
  <svg {...svgProps} strokeWidth={2.2}>
    <path d="M6 4h8a4 4 0 0 1 4 4 4 4 0 0 1-4 4H6z" />
    <path d="M6 12h9a4 4 0 0 1 4 4 4 4 0 0 1-4 4H6z" />
  </svg>
);
const ItalicIcon = () => (
  <svg {...svgProps}>
    <line x1="19" y1="4" x2="10" y2="4" />
    <line x1="14" y1="20" x2="5" y2="20" />
    <line x1="15" y1="4" x2="9" y2="20" />
  </svg>
);
const HeadingIcon = () => (
  <svg {...svgProps}>
    <path d="M6 12h12M4 4v16M20 4v16" />
  </svg>
);
const ListIcon = () => (
  <svg {...svgProps}>
    <line x1="8" y1="6" x2="21" y2="6" />
    <line x1="8" y1="12" x2="21" y2="12" />
    <line x1="8" y1="18" x2="21" y2="18" />
    <line x1="3" y1="6" x2="3.01" y2="6" />
    <line x1="3" y1="12" x2="3.01" y2="12" />
    <line x1="3" y1="18" x2="3.01" y2="18" />
  </svg>
);
const TaskIcon = () => (
  <svg {...svgProps}>
    <rect x="3" y="5" width="6" height="6" rx="1" />
    <path d="m3 17 2 2 4-4" />
    <path d="M13 6h8M13 18h8" />
  </svg>
);
const QuoteIcon = () => (
  <svg {...svgProps}>
    <path d="M3 21c3 0 7-1 7-8V5c0-1.25-.76-2-2-2H4c-1.25 0-2 .75-2 1.97V11c0 1.25.75 2 2 2 1 0 1 0 1 1v1c0 1-1 2-2 2s-1 .01-1 1.03V21z" />
    <path d="M15 21c3 0 7-1 7-8V5c0-1.25-.76-2-2-2h-4c-1.25 0-2 .75-2 1.97V11c0 1.25.75 2 2 2h.75c0 2.25.25 4-2.75 4v3z" />
  </svg>
);
const CodeIcon = () => (
  <svg {...svgProps}>
    <polyline points="16 18 22 12 16 6" />
    <polyline points="8 6 2 12 8 18" />
  </svg>
);

/** Bold, italic and heading. Bold/italic need a selection; heading works on the cursor line. */
export function BasicFormatTools({ enabled, hasSelection, formats, onApply, onLine }: BasicToolsProps) {
  const sel = enabled && hasSelection;
  const hint = enabled && !hasSelection ? " - select some text first" : "";
  return (
    <div className="toolbar-group">
      <button type="button" className={`toolbar-btn ${formats.bold?.full ? "is-active" : ""}`} aria-pressed={!!formats.bold?.full} title={`Bold (Ctrl+B)${hint}`} aria-label="Bold" disabled={!sel} onMouseDown={keepSelection} onClick={() => onApply({ kind: "bold" })}>
        <BoldIcon />
      </button>
      <button type="button" className={`toolbar-btn ${formats.italic?.full ? "is-active" : ""}`} aria-pressed={!!formats.italic?.full} title={`Italic (Ctrl+I)${hint}`} aria-label="Italic" disabled={!sel} onMouseDown={keepSelection} onClick={() => onApply({ kind: "italic" })}>
        <ItalicIcon />
      </button>
      <button type="button" className="toolbar-btn" title="Heading (click again for a smaller heading, then off)" aria-label="Heading" disabled={!enabled} onMouseDown={keepSelection} onClick={() => onLine({ kind: "heading" })}>
        <HeadingIcon />
      </button>
    </div>
  );
}

/** Line formats (lists, checklist, quote) work on the cursor line; code needs a selection. */
export function BlockFormatTools({ enabled, hasSelection, formats, onApply, onLine }: BasicToolsProps) {
  const hint = enabled && !hasSelection ? " - select some text first" : "";
  return (
    <div className="toolbar-group">
      <button type="button" className="toolbar-btn" title="List: click for bullets, again for numbers, again to remove (Ctrl+Shift+8 / 7)" aria-label="List" disabled={!enabled} onMouseDown={keepSelection} onClick={() => onLine({ kind: "listcycle" })}>
        <ListIcon />
      </button>
      <button type="button" className="toolbar-btn" title="Checklist" aria-label="Checklist" disabled={!enabled} onMouseDown={keepSelection} onClick={() => onLine({ kind: "task" })}>
        <TaskIcon />
      </button>
      <button type="button" className="toolbar-btn" title="Quote" aria-label="Quote" disabled={!enabled} onMouseDown={keepSelection} onClick={() => onLine({ kind: "quote" })}>
        <QuoteIcon />
      </button>
      <button type="button" className={`toolbar-btn ${formats.code?.full ? "is-active" : ""}`} aria-pressed={!!formats.code?.full} title={`Code (Ctrl+Shift+C)${hint}`} aria-label="Code" disabled={!enabled || !hasSelection} onMouseDown={keepSelection} onClick={() => onApply({ kind: "code" })}>
        <CodeIcon />
      </button>
    </div>
  );
}
