/**
 * Pure file-type icon resolver for notes and external documents.
 *
 * Zero dependencies so it runs identically in WebKitGTK/Chromium and Node.js tests.
 * Priority:
 * 1. Explicit file extension in `nameOrTitle` (e.g. `config.json`, `README.md`, `notes.csv`).
 * 2. Stored note `format` (`"md"`, `"txt"`, `"json"`, etc.).
 * 3. Fallback to `"txt"` (Plain Text).
 */

export type FileTypeIconKind =
  | "md"
  | "txt"
  | "json"
  | "csv"
  | "config"
  | "markup"
  | "code"
  | "log"
  | "archive";

export interface FileTypeIconMeta {
  kind: FileTypeIconKind;
  label: string;
}

const EXTENSION_TO_KIND: Record<string, FileTypeIconMeta> = {
  md: { kind: "md", label: "Markdown (.md)" },
  markdown: { kind: "md", label: "Markdown (.markdown)" },
  mdx: { kind: "md", label: "MDX (.mdx)" },
  txt: { kind: "txt", label: "Plain Text (.txt)" },
  text: { kind: "txt", label: "Plain Text (.text)" },
  rtf: { kind: "txt", label: "Rich Text (.rtf)" },
  rst: { kind: "txt", label: "reStructuredText (.rst)" },
  json: { kind: "json", label: "JSON (.json)" },
  jsonc: { kind: "json", label: "JSON with Comments (.jsonc)" },
  csv: { kind: "csv", label: "CSV (.csv)" },
  tsv: { kind: "csv", label: "TSV (.tsv)" },
  yaml: { kind: "config", label: "YAML (.yaml)" },
  yml: { kind: "config", label: "YAML (.yml)" },
  toml: { kind: "config", label: "TOML (.toml)" },
  ini: { kind: "config", label: "INI (.ini)" },
  conf: { kind: "config", label: "Config (.conf)" },
  env: { kind: "config", label: "Environment (.env)" },
  html: { kind: "markup", label: "HTML (.html)" },
  htm: { kind: "markup", label: "HTML (.htm)" },
  xml: { kind: "markup", label: "XML (.xml)" },
  svg: { kind: "markup", label: "SVG (.svg)" },
  js: { kind: "code", label: "JavaScript (.js)" },
  jsx: { kind: "code", label: "JavaScript JSX (.jsx)" },
  mjs: { kind: "code", label: "JavaScript Module (.mjs)" },
  cjs: { kind: "code", label: "CommonJS (.cjs)" },
  ts: { kind: "code", label: "TypeScript (.ts)" },
  tsx: { kind: "code", label: "TypeScript TSX (.tsx)" },
  py: { kind: "code", label: "Python (.py)" },
  rs: { kind: "code", label: "Rust (.rs)" },
  sh: { kind: "code", label: "Shell Script (.sh)" },
  bash: { kind: "code", label: "Bash Script (.bash)" },
  css: { kind: "code", label: "CSS (.css)" },
  scss: { kind: "code", label: "SCSS (.scss)" },
  sql: { kind: "code", label: "SQL (.sql)" },
  log: { kind: "log", label: "Log (.log)" },
  zip: { kind: "archive", label: "ZIP Archive (.zip)" },
  pnbackup: { kind: "archive", label: "Backup Archive (.pnbackup)" },
};

/**
 * Extracts a lowercase extension from a filename or note title, ignoring leading dotfiles
 * without a second dot (except `.env`, which is explicitly mapped).
 */
export function extractFileExtension(nameOrTitle?: string | null): string | null {
  if (!nameOrTitle) return null;
  const trimmed = nameOrTitle.trim();
  if (!trimmed) return null;
  const base = trimmed.split(/[\\/]/).pop() ?? trimmed;
  const lowerBase = base.toLowerCase();
  if (lowerBase === ".env" || lowerBase.startsWith(".env.")) {
    return "env";
  }
  const dotIdx = base.lastIndexOf(".");
  if (dotIdx <= 0 || dotIdx === base.length - 1) return null;
  const ext = base.slice(dotIdx + 1).toLowerCase();
  return /^[a-z0-9]{1,10}$/.test(ext) ? ext : null;
}

/**
 * Resolves the crisp file-type icon kind and accessible label for a note or external file.
 */
export function resolveFileTypeIcon(
  format?: string | null,
  nameOrTitle?: string | null,
): FileTypeIconMeta {
  const ext = extractFileExtension(nameOrTitle);
  if (ext && ext in EXTENSION_TO_KIND) {
    return EXTENSION_TO_KIND[ext];
  }

  const normalizedFormat = (format ?? "").trim().toLowerCase();
  if (normalizedFormat && normalizedFormat in EXTENSION_TO_KIND) {
    return EXTENSION_TO_KIND[normalizedFormat];
  }

  return EXTENSION_TO_KIND.txt;
}
