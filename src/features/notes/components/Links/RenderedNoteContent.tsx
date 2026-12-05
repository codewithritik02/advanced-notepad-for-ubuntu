import React, { useMemo, useState } from "react";
import { tokenizeContentWithLinks } from "../../../../utils/linkParser";
import { parseFormatOnly, splitAttachmentImages, splitBareUrls, type MdInline } from "../../../../utils/markdown";
import { AttachmentImage, ImageLightbox } from "../../../attachments";
import { InternalLinkPill } from "./InternalLinkPill";
import { RenderedMarkdown, wrapFormatted, openExternal } from "./RenderedMarkdown";
import "./InternalLinks.css";

export interface RenderedNoteContentProps {
  content: string;
  onActivateLink?: (targetNoteId: string) => void;
  className?: string;
  placeholder?: string;
  /** Note format; Markdown notes are rendered as formatted content, plain text stays as typed. */
  format?: string;
}

export const RenderedNoteContent: React.FC<RenderedNoteContentProps> = ({
  content,
  onActivateLink,
  className = "",
  placeholder = "No content to preview.",
  format = "txt",
}) => {
  const nodes = useMemo(() => (format === "md" ? [] : parseFormatOnly(content)), [content, format]);
  const [zoomed, setZoomed] = useState<{ id: string; alt: string } | null>(null);

  // Plain text stays as typed; only the formatting tags (<mark>, <u>, <del>, <span style>) apply.
  const renderPlain = (list: MdInline[], keyPrefix: string): React.ReactNode[] =>
    list.map((node, nodeIndex) => {
      const nodeKey = `${keyPrefix}-${nodeIndex}`;
      if (node.t === "fmt") return wrapFormatted(node, renderPlain(node.c, nodeKey), nodeKey);
      if (node.t === "del") return <del key={nodeKey}>{renderPlain(node.c, nodeKey)}</del>;
      if (node.t === "strong") return <strong key={nodeKey}>{renderPlain(node.c, nodeKey)}</strong>;
      if (node.t === "em") return <em key={nodeKey}>{renderPlain(node.c, nodeKey)}</em>;
      if (node.t === "code") return <code key={nodeKey} className="md-inline-code">{node.v}</code>;
      if (node.t !== "text") return null;
      return (
        <React.Fragment key={nodeKey}>
          {tokenizeContentWithLinks(node.v).map((seg, index) => {
            if (seg.type === "link") {
              return (
                <InternalLinkPill
                  key={`link-${seg.targetId}-${index}`}
                  targetId={seg.targetId}
                  label={seg.label}
                  onActivate={onActivateLink}
                />
              );
            }
            // Plain-text notes show attached images too: their `![name](notepad://attachment/id)` lines
            return (
              <React.Fragment key={`text-${index}`}>
                {splitAttachmentImages(seg.text).map((part, partIndex) =>
                  part.type === "attachment" ? (
                    <span key={`image-${index}-${partIndex}`} className="plain-note-image">
                      <AttachmentImage
                        attachmentId={part.id}
                        alt={part.alt}
                        width={part.width}
                        variant="inline"
                        onOpen={() => setZoomed({ id: part.id, alt: part.alt })}
                      />
                    </span>
                  ) : (
                    <React.Fragment key={`part-${index}-${partIndex}`}>
                      {splitBareUrls(part.text).map((piece, pieceIndex) =>
                        piece.type === "url" ? (
                          <a
                            key={pieceIndex}
                            className="md-link"
                            href={piece.url}
                            title={piece.url}
                            rel="noopener noreferrer"
                            onClick={(event) => {
                              event.preventDefault();
                              void openExternal(piece.url);
                            }}
                          >
                            {piece.url}
                          </a>
                        ) : (
                          <React.Fragment key={pieceIndex}>{piece.text}</React.Fragment>
                        ),
                      )}
                    </React.Fragment>
                  ),
                )}
              </React.Fragment>
            );
          })}
        </React.Fragment>
      );
    });

  if (!content) {
    return (
      <div className={`editor-preview-area editor-preview-empty ${className}`}>
        {placeholder}
      </div>
    );
  }

  if (format === "md") {
    return (
      <div
        className={`editor-preview-area editor-preview-markdown selectable-text ${className}`}
        role="region"
        aria-label="Rendered Markdown preview"
      >
        <RenderedMarkdown content={content} onActivateLink={onActivateLink} />
      </div>
    );
  }

  return (
    <div
      className={`editor-preview-area selectable-text ${className}`}
      role="region"
      aria-label="Rendered note preview"
    >
      {renderPlain(nodes, "plain")}
      {zoomed && (
        <ImageLightbox attachmentId={zoomed.id} alt={zoomed.alt} onClose={() => setZoomed(null)} />
      )}
    </div>
  );
};
