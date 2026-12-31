/**
 * Pure clamping and normalization helpers for the resizable Explorer sidebar width.
 * Zero external imports so Node.js tests can import directly under `--experimental-strip-types`.
 */

export const SIDEBAR_WIDTH_MIN = 200;
export const SIDEBAR_WIDTH_DEFAULT = 260;
export const SIDEBAR_WIDTH_MAX = 520;
export const SIDEBAR_WIDTH_VIEWPORT_RATIO = 0.45;
export const SIDEBAR_WIDTH_KEY_STEP = 16;

/**
 * Computes the effective maximum sidebar width for a given viewport width,
 * guaranteeing the editor pane always retains a comfortable majority of space.
 */
export function getSidebarMaxWidth(viewportWidth?: number): number {
  if (typeof viewportWidth !== "number" || !Number.isFinite(viewportWidth) || viewportWidth <= 0) {
    return SIDEBAR_WIDTH_MAX;
  }
  const viewportCap = Math.floor(viewportWidth * SIDEBAR_WIDTH_VIEWPORT_RATIO);
  return Math.max(SIDEBAR_WIDTH_MIN, Math.min(SIDEBAR_WIDTH_MAX, viewportCap));
}

/**
 * Parses and clamps any persisted/raw sidebar width value into safe bounds.
 * Returns `SIDEBAR_WIDTH_DEFAULT` when the input is missing or invalid.
 */
export function clampSidebarWidth(value: unknown, viewportWidth?: number): number {
  const parsed =
    typeof value === "number"
      ? value
      : typeof value === "string" && value.trim() !== ""
      ? Number(value)
      : Number.NaN;

  if (!Number.isFinite(parsed) || parsed <= 0) {
    return SIDEBAR_WIDTH_DEFAULT;
  }

  const max = getSidebarMaxWidth(viewportWidth);
  return Math.round(Math.max(SIDEBAR_WIDTH_MIN, Math.min(max, parsed)));
}
