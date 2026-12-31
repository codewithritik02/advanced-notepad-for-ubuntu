import React from "react";
import { resolveFileTypeIcon, type FileTypeIconKind } from "../../../utils/fileTypeIcon";
import "./FileTypeIcon.css";

export interface FileTypeIconProps {
  /** Stored note or document format (`"md"`, `"txt"`, `"json"`, etc.). */
  format?: string | null;
  /** Optional filename or note title used to detect explicit extensions (e.g. `config.json`). */
  name?: string | null;
  /** Optional explicit override for size in pixels (defaults to compact Explorer badge). */
  size?: "sm" | "md";
}

function renderGlyph(kind: FileTypeIconKind): React.ReactNode {
  switch (kind) {
    case "md":
      return (
        <svg viewBox="0 0 18 14" width="16" height="13" fill="none" aria-hidden="true">
          <text
            x="1.2"
            y="10.8"
            fill="currentColor"
            fontSize="9.2"
            fontWeight="800"
            fontFamily="system-ui, -apple-system, sans-serif"
            letterSpacing="-0.5"
          >
            M
          </text>
          <path
            d="M13.2 3.2v6.6m0 0-2-2m2 2 2-2"
            stroke="currentColor"
            strokeWidth="1.6"
            strokeLinecap="round"
            strokeLinejoin="round"
          />
        </svg>
      );
    case "json":
      return (
        <svg viewBox="0 0 18 14" width="16" height="13" fill="none" aria-hidden="true">
          <text
            x="9"
            y="10.6"
            textAnchor="middle"
            fill="currentColor"
            fontSize="10.2"
            fontWeight="800"
            fontFamily="ui-monospace, SFMono-Regular, Menlo, monospace"
            letterSpacing="-0.4"
          >
            {"{}"}
          </text>
        </svg>
      );
    case "csv":
      return (
        <svg viewBox="0 0 16 14" width="15" height="13" fill="none" stroke="currentColor" strokeWidth="1.4" aria-hidden="true">
          <rect x="1.5" y="1.5" width="13" height="11" rx="1.6" />
          <line x1="1.5" y1="5.2" x2="14.5" y2="5.2" />
          <line x1="1.5" y1="8.8" x2="14.5" y2="8.8" />
          <line x1="6" y1="5.2" x2="6" y2="12.5" />
          <line x1="10.5" y1="5.2" x2="10.5" y2="12.5" />
        </svg>
      );
    case "markup":
      return (
        <svg viewBox="0 0 18 14" width="16" height="13" fill="none" stroke="currentColor" strokeWidth="1.6" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true">
          <polyline points="5.5 3.5 2 7 5.5 10.5" />
          <polyline points="12.5 3.5 16 7 12.5 10.5" />
          <line x1="10.2" y1="2.5" x2="7.8" y2="11.5" />
        </svg>
      );
    case "code":
      return (
        <svg viewBox="0 0 18 14" width="16" height="13" fill="none" stroke="currentColor" strokeWidth="1.6" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true">
          <polyline points="6 3.5 2.5 7 6 10.5" />
          <polyline points="12 3.5 15.5 7 12 10.5" />
        </svg>
      );
    case "config":
      return (
        <svg viewBox="0 0 16 14" width="15" height="13" fill="none" stroke="currentColor" strokeWidth="1.5" strokeLinecap="round" aria-hidden="true">
          <line x1="2" y1="3.5" x2="14" y2="3.5" />
          <circle cx="5.5" cy="3.5" r="1.4" fill="currentColor" />
          <line x1="2" y1="7" x2="14" y2="7" />
          <circle cx="10.5" cy="7" r="1.4" fill="currentColor" />
          <line x1="2" y1="10.5" x2="14" y2="10.5" />
          <circle cx="6.5" cy="10.5" r="1.4" fill="currentColor" />
        </svg>
      );
    case "log":
      return (
        <svg viewBox="0 0 16 14" width="15" height="13" fill="none" stroke="currentColor" strokeWidth="1.5" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true">
          <polyline points="2.5 4.2 5.5 7 2.5 9.8" />
          <line x1="7.5" y1="9.8" x2="13.5" y2="9.8" />
          <line x1="7.5" y1="4.5" x2="13.5" y2="4.5" />
        </svg>
      );
    case "archive":
      return (
        <svg viewBox="0 0 16 14" width="15" height="13" fill="none" stroke="currentColor" strokeWidth="1.4" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true">
          <rect x="2" y="2" width="12" height="3" rx="0.8" />
          <path d="M3 5v6.2a1 1 0 0 0 1 1h8a1 1 0 0 0 1-1V5" />
          <line x1="6.5" y1="8.2" x2="9.5" y2="8.2" />
        </svg>
      );
    case "txt":
    default:
      return (
        <svg viewBox="0 0 18 14" width="16" height="13" fill="none" aria-hidden="true">
          <text
            x="9"
            y="10.3"
            textAnchor="middle"
            fill="currentColor"
            fontSize="7.4"
            fontWeight="700"
            fontFamily="system-ui, -apple-system, sans-serif"
            letterSpacing="0.2"
          >
            TXT
          </text>
        </svg>
      );
  }
}

/**
 * Distinct, VS Code–inspired color-coded file-type icon for Explorer rows,
 * External open files, and inline search results.
 */
export const FileTypeIcon: React.FC<FileTypeIconProps> = ({
  format,
  name,
  size = "md",
}) => {
  const meta = resolveFileTypeIcon(format, name);
  return (
    <span
      className={`file-type-icon is-${meta.kind} is-${size}`}
      title={meta.label}
      aria-label={meta.label}
    >
      {renderGlyph(meta.kind)}
    </span>
  );
};
