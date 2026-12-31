/**
 * Sanitizes a raw note or notebook title into a safe cross-platform export filename stem.
 */
export function sanitizeExportFilename(name: string): string {
  const cleaned = (name || "")
    .replace(/[<>:"/\\|?*\x00-\x1f]/g, "-")
    .replace(/\s+/g, " ")
    .trim()
    .replace(/^\.+|\.+$/g, "");
  return (cleaned || "notes-export").slice(0, 120);
}
