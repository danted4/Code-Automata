import { type ClassValue, clsx } from 'clsx';
import { twMerge } from 'tailwind-merge';

/**
 * For a scrolling area at a dialog's right edge: it reaches into the dialog's padding (`-mr-4`) and
 * pads its content back (`pr-4`), so the scrollbar sits in the margin instead of over the content.
 * macOS draws overlay scrollbars that take no room; `scrollbar-gutter` reserves it for classic ones.
 */
export const SCROLL_CLEAR = '-mr-4 pr-4 [scrollbar-gutter:stable]';

export function cn(...inputs: ClassValue[]) {
  return twMerge(clsx(inputs));
}
