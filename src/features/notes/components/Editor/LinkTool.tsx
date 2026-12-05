import { useEffect, useRef, useState } from "react";
import { normalizeWebUrl } from "../../utils/webLink";
import "./FormatTools.css";

interface LinkToolProps {
  enabled: boolean;
  icon: React.ReactNode;
  /** Selected note text when the panel opens; used as the link text. */
  getSelectedText: () => string;
  onInsert: (url: string, text: string) => void;
}

/** Toolbar button that opens a small panel to insert a web link over the selected text. */
export function LinkTool({ enabled, icon, getSelectedText, onInsert }: LinkToolProps) {
  const [open, setOpen] = useState(false);
  const [url, setUrl] = useState("");
  const [text, setText] = useState("");
  const [invalid, setInvalid] = useState(false);
  const rootRef = useRef<HTMLDivElement>(null);
  const urlRef = useRef<HTMLInputElement>(null);

  const openPanel = () => {
    setText(getSelectedText());
    setUrl("");
    setInvalid(false);
    setOpen(true);
  };

  useEffect(() => {
    if (open) urlRef.current?.focus();
  }, [open]);

  useEffect(() => {
    if (!enabled) setOpen(false);
  }, [enabled]);

  useEffect(() => {
    if (!open) return;
    const onDown = (e: MouseEvent) => {
      if (!rootRef.current?.contains(e.target as Node)) setOpen(false);
    };
    document.addEventListener("mousedown", onDown);
    return () => document.removeEventListener("mousedown", onDown);
  }, [open]);

  // Ctrl/Cmd+K from the note text asks the toolbar to open the panel.
  useEffect(() => {
    const onRequest = () => enabled && openPanel();
    window.addEventListener("notepad:insert-link", onRequest);
    return () => window.removeEventListener("notepad:insert-link", onRequest);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [enabled]);

  const submit = () => {
    const normalized = normalizeWebUrl(url);
    if (!normalized) {
      setInvalid(true);
      return;
    }
    setOpen(false);
    onInsert(normalized, text);
  };

  const onKeyDown = (e: React.KeyboardEvent) => {
    if (e.key === "Enter") {
      e.preventDefault();
      submit();
    } else if (e.key === "Escape") {
      e.preventDefault();
      e.stopPropagation();
      setOpen(false);
    }
  };

  return (
    <div className="format-popover-anchor" ref={rootRef}>
      <button
        type="button"
        className={`toolbar-btn ${open ? "is-active" : ""}`}
        title="Insert link (Ctrl+K)"
        aria-label="Insert link"
        aria-haspopup="dialog"
        aria-expanded={open}
        disabled={!enabled}
        onMouseDown={(e) => e.preventDefault()}
        onClick={() => (open ? setOpen(false) : openPanel())}
      >
        {icon}
      </button>
      {open && (
        <div className="format-panel link-panel" role="dialog" aria-label="Insert link" onKeyDown={onKeyDown}>
          <input
            ref={urlRef}
            className="link-input"
            type="text"
            placeholder="https://example.com"
            value={url}
            onChange={(e) => {
              setUrl(e.target.value);
              setInvalid(false);
            }}
            aria-label="Link address"
            aria-invalid={invalid}
            spellCheck={false}
          />
          <input
            className="link-input"
            type="text"
            placeholder="Link text (optional)"
            value={text}
            onChange={(e) => setText(e.target.value)}
            aria-label="Link text"
          />
          {invalid && <span className="link-error">Enter a valid web address (http, https or email).</span>}
          <button type="button" className="link-submit" onClick={submit}>
            Insert link
          </button>
        </div>
      )}
    </div>
  );
}
