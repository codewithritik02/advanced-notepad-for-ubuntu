import React from "react";
import { Modal } from "../../../../components/ui/Modal/Modal";
import type { Tag } from "../../../../services/storage";
import { MAX_NOTE_DESCRIPTION_WORDS } from "../../../../services/storage/limits";
import { getFormatDisplayName } from "../../types";
import "./NoteMetadataPanel.css";

export interface NoteMetadataPanelProps {
  isOpen: boolean;
  onClose: () => void;
  notebookPath?: string | null;
  noteTags?: Tag[];
  createdAt?: string | null;
  modifiedAt?: string | null;
  format?: string;
  isFavorite?: boolean;
  isHidden?: boolean;
  descriptionWordCount?: number;
  wordCount?: number;
  characterCount?: number;
  byteSize?: number;
  attachmentCount?: number;
  onMoveNote?: () => void;
  onToggleFavorite?: () => void;
  onToggleHide?: () => void;
}

function formatTimestamp(isoString?: string | null): string {
  if (!isoString) return "Unknown";
  try {
    const d = new Date(isoString);
    if (isNaN(d.getTime())) return isoString;
    return d.toLocaleString("en-GB", {
      day: "numeric",
      month: "short",
      year: "numeric",
      hour: "2-digit",
      minute: "2-digit",
      hour12: false,
    });
  } catch {
    return isoString;
  }
}

export const NoteMetadataPanel: React.FC<NoteMetadataPanelProps> = ({
  isOpen,
  onClose,
  notebookPath = "Unfiled",
  noteTags = [],
  createdAt,
  modifiedAt,
  format = "txt",
  isFavorite = false,
  isHidden = false,
  descriptionWordCount = 0,
  wordCount = 0,
  characterCount = 0,
  byteSize = 0,
  attachmentCount = 0,
  onMoveNote,
  onToggleFavorite,
  onToggleHide,
}) => {
  return (
    <Modal isOpen={isOpen} onClose={onClose} title="Note Details" maxWidth="460px">
      <div className="note-metadata-grid" role="region" aria-label="Note metadata details">
        <div className="note-metadata-row">
          <span className="note-metadata-label">Notebook</span>
          <span className="note-metadata-value">
            {notebookPath || "Unfiled"}
            {onMoveNote && (
              <button
                type="button"
                className="note-metadata-action-btn"
                onClick={() => {
                  onClose();
                  onMoveNote();
                }}
                title="Move note to different notebook"
                aria-label="Move note to different notebook"
              >
                Move
              </button>
            )}
          </span>
        </div>

        <div className="note-metadata-row">
          <span className="note-metadata-label">Tags</span>
          <span className="note-metadata-value">
            {noteTags.length > 0 ? (
              <span className="note-metadata-tags">
                {noteTags.map((tag) => (
                  <span key={tag.id} className="note-metadata-tag-chip">
                    #{tag.name}
                  </span>
                ))}
              </span>
            ) : (
              <span className="note-metadata-muted">None</span>
            )}
          </span>
        </div>

        <div className="note-metadata-row is-informational">
          <span className="note-metadata-label">Created</span>
          <span className="note-metadata-value">{formatTimestamp(createdAt)}</span>
        </div>

        <div className="note-metadata-row is-informational">
          <span className="note-metadata-label">Modified</span>
          <span className="note-metadata-value">{formatTimestamp(modifiedAt)}</span>
        </div>

        <div className="note-metadata-row is-informational">
          <span className="note-metadata-label">Format</span>
          <span className="note-metadata-value">
            {getFormatDisplayName(format)}
          </span>
        </div>

        <div className="note-metadata-row">
          <span className="note-metadata-label">Favorite</span>
          <span className="note-metadata-value">
            {isFavorite ? "Yes" : "No"}
            {onToggleFavorite && (
              <button
                type="button"
                className="note-metadata-action-btn"
                onClick={onToggleFavorite}
                title={isFavorite ? "Remove from favorites" : "Add to favorites"}
                aria-label={isFavorite ? "Remove from favorites" : "Add to favorites"}
                aria-pressed={isFavorite}
              >
                {isFavorite ? "Unstar" : "Star"}
              </button>
            )}
          </span>
        </div>

        <div className="note-metadata-row">
          <span className="note-metadata-label">Hidden</span>
          <span className="note-metadata-value">
            {isHidden ? (
              <span className="note-metadata-badge-hidden">Yes</span>
            ) : (
              "No"
            )}
            {onToggleHide && (
              <button
                type="button"
                className="note-metadata-action-btn"
                onClick={onToggleHide}
                title={isHidden ? "Unhide note" : "Hide note"}
                aria-label={isHidden ? "Unhide note" : "Hide note"}
                aria-pressed={isHidden}
              >
                {isHidden ? "Unhide" : "Hide"}
              </button>
            )}
          </span>
        </div>

        {descriptionWordCount > 0 && (
          <div className="note-metadata-row is-informational">
            <span className="note-metadata-label">Description</span>
            <span className="note-metadata-value">
              {descriptionWordCount} / {MAX_NOTE_DESCRIPTION_WORDS} words
            </span>
          </div>
        )}

        <div className="note-metadata-row is-informational">
          <span className="note-metadata-label">Length</span>
          <span className="note-metadata-value">
            {wordCount} words, {characterCount} chars ({byteSize} bytes)
          </span>
        </div>

        <div className="note-metadata-row is-informational">
          <span className="note-metadata-label">Attachments</span>
          <span className="note-metadata-value">
            {attachmentCount > 0
              ? `${attachmentCount} file${attachmentCount === 1 ? "" : "s"}`
              : "None"}
          </span>
        </div>
      </div>
    </Modal>
  );
};

export default NoteMetadataPanel;
