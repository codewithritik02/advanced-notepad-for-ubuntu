import { describe, it } from "node:test";
import assert from "node:assert/strict";
import {
  extractFileExtension,
  resolveFileTypeIcon,
} from "../src/utils/fileTypeIcon.ts";

describe("FileTypeIcon resolver", () => {
  it("extracts extensions cleanly while ignoring invalid names", () => {
    assert.strictEqual(extractFileExtension("config.json"), "json");
    assert.strictEqual(extractFileExtension("/tmp/path/README.MD"), "md");
    assert.strictEqual(extractFileExtension(".env"), "env");
    assert.strictEqual(extractFileExtension(".env.local"), "env");
    assert.strictEqual(extractFileExtension("no-extension"), null);
    assert.strictEqual(extractFileExtension("trailing."), null);
    assert.strictEqual(extractFileExtension(""), null);
  });

  it("prioritizes explicit file extensions over generic stored txt format", () => {
    assert.strictEqual(resolveFileTypeIcon("txt", "settings.json").kind, "json");
    assert.strictEqual(resolveFileTypeIcon("txt", "data.csv").kind, "csv");
    assert.strictEqual(resolveFileTypeIcon("txt", "docker-compose.yml").kind, "config");
    assert.strictEqual(resolveFileTypeIcon("txt", "index.html").kind, "markup");
    assert.strictEqual(resolveFileTypeIcon("txt", "main.ts").kind, "code");
    assert.strictEqual(resolveFileTypeIcon("txt", "app.log").kind, "log");
    assert.strictEqual(resolveFileTypeIcon("txt", "backup.pnbackup").kind, "archive");
  });

  it("falls back to stored note format and defaults to txt", () => {
    assert.deepStrictEqual(resolveFileTypeIcon("md", "SEO Guide"), {
      kind: "md",
      label: "Markdown (.md)",
    });
    assert.deepStrictEqual(resolveFileTypeIcon("json", "payload"), {
      kind: "json",
      label: "JSON (.json)",
    });
    assert.deepStrictEqual(resolveFileTypeIcon("txt", "prompt"), {
      kind: "txt",
      label: "Plain Text (.txt)",
    });
    assert.strictEqual(resolveFileTypeIcon(undefined, "Untitled").kind, "txt");
    assert.strictEqual(resolveFileTypeIcon("unknown", "notes.xyz").kind, "txt");
  });
});
