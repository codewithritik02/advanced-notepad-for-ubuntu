export interface BackupHealthWarning {
  level: "info" | "warning" | "critical" | string;
  code: string;
  message: string;
  detail?: string | null;
}

/**
 * Returns the first actionable (warning/critical) backup health warning whose code has not
 * already been dismissed in the current session.
 */
export function pickActionableBackupWarning(
  warnings: readonly BackupHealthWarning[],
  dismissedCodes: ReadonlySet<string>
): BackupHealthWarning | undefined {
  return warnings.find(
    (w) => (w.level === "warning" || w.level === "critical") && !dismissedCodes.has(w.code)
  );
}
