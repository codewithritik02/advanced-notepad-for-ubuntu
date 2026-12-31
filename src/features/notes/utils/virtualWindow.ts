export interface VirtualWindowInput {
  count: number;
  scrollTop: number;
  viewportHeight: number;
  threshold: number;
  rowHeight: number;
  overscan: number;
}

export interface VirtualWindowResult {
  shouldVirtualize: boolean;
  startIndex: number;
  endIndex: number;
  topSpacerPx: number;
  bottomSpacerPx: number;
}

/**
 * Computes the visible slice and spacer heights for a fixed-estimate virtualized list.
 */
export function computeVirtualWindow(input: VirtualWindowInput): VirtualWindowResult {
  const count = Math.max(0, Math.floor(input.count));
  const threshold = Math.max(0, Math.floor(input.threshold));
  const rowHeight = Math.max(1, input.rowHeight);
  const overscan = Math.max(0, Math.floor(input.overscan));
  const scrollTop = Math.max(0, input.scrollTop);
  const viewportHeight = Math.max(rowHeight, input.viewportHeight || rowHeight);

  if (count <= threshold) {
    return {
      shouldVirtualize: false,
      startIndex: 0,
      endIndex: count,
      topSpacerPx: 0,
      bottomSpacerPx: 0,
    };
  }

  const startIndex = Math.max(0, Math.floor(scrollTop / rowHeight) - overscan);
  const visibleSlots = Math.ceil(viewportHeight / rowHeight) + overscan * 2;
  const endIndex = Math.min(count, startIndex + visibleSlots);
  const topSpacerPx = startIndex * rowHeight;
  const bottomSpacerPx = Math.max(0, (count - endIndex) * rowHeight);

  return {
    shouldVirtualize: true,
    startIndex,
    endIndex,
    topSpacerPx,
    bottomSpacerPx,
  };
}
