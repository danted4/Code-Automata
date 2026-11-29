import { type ClassValue, clsx } from 'clsx';
import { twMerge } from 'tailwind-merge';

/**
 * For a scrolling area at a dialog's right edge: it reaches into the dialog's padding (`-mr-4`) and
 * pads its content back (`pr-4`), so the scrollbar sits in the margin instead of over the content.
 * macOS draws overlay scrollbars that take no room. A classic scrollbar (Windows, Linux, macOS set to
 * always show them) takes its own room only while the area scrolls, so a body that fits keeps the
 * header's and footer's edge: no `scrollbar-gutter`, which would reserve it always.
 */
export const SCROLL_CLEAR = '-mr-4 pr-4';

export function cn(...inputs: ClassValue[]) {
  return twMerge(clsx(inputs));
}
