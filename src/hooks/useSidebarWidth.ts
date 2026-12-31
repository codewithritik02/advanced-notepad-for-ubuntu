import { useState, useEffect, useCallback, useRef } from "react";
import { storageService } from "../services/storage";
import {
  SIDEBAR_WIDTH_DEFAULT,
  clampSidebarWidth,
} from "./sidebarWidthMath";

const CACHE_KEY = "personal_notepad_sidebar_width";
export const SIDEBAR_WIDTH_SETTING_KEY = "sidebar_width";

function readCachedWidth(): number {
  try {
    const cached = localStorage.getItem(CACHE_KEY);
    return cached === null
      ? SIDEBAR_WIDTH_DEFAULT
      : clampSidebarWidth(cached, typeof window !== "undefined" ? window.innerWidth : undefined);
  } catch {
    return SIDEBAR_WIDTH_DEFAULT;
  }
}

function writeCachedWidth(width: number): void {
  try {
    localStorage.setItem(CACHE_KEY, String(width));
  } catch {
    // Ignore cache write errors
  }
}

export interface UseSidebarWidthReturn {
  width: number;
  setWidth: (next: number) => void;
  resetWidth: () => void;
}

/**
 * Persists the resizable Explorer sidebar width with flicker-free startup:
 * reads localStorage synchronously on mount, hydrates from SQLite, and writes
 * both caches whenever the user commits a drag or keyboard resize.
 */
export function useSidebarWidth(): UseSidebarWidthReturn {
  const [width, setWidthState] = useState<number>(readCachedWidth);
  const widthRef = useRef(width);
  const touchedRef = useRef(false);

  useEffect(() => {
    let isMounted = true;
    storageService.settings
      .get(SIDEBAR_WIDTH_SETTING_KEY)
      .then((stored) => {
        if (!isMounted || stored === null || touchedRef.current) return;
        const clamped = clampSidebarWidth(
          stored,
          typeof window !== "undefined" ? window.innerWidth : undefined,
        );
        widthRef.current = clamped;
        setWidthState(clamped);
        writeCachedWidth(clamped);
      })
      .catch(() => {});
    return () => {
      isMounted = false;
    };
  }, []);

  const commitWidth = useCallback((raw: number) => {
    touchedRef.current = true;
    const clamped = clampSidebarWidth(
      raw,
      typeof window !== "undefined" ? window.innerWidth : undefined,
    );
    widthRef.current = clamped;
    setWidthState(clamped);
    writeCachedWidth(clamped);
    storageService.settings.set(SIDEBAR_WIDTH_SETTING_KEY, String(clamped)).catch(() => {});
  }, []);

  const resetWidth = useCallback(() => {
    commitWidth(SIDEBAR_WIDTH_DEFAULT);
  }, [commitWidth]);

  return { width, setWidth: commitWidth, resetWidth };
}

export default useSidebarWidth;
