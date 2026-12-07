/**
 * Sizes shared by the app and its build: the start-up skeleton (vite.config.ts, public/boot.js)
 * draws the sidebar at these widths before any bundle loads. No imports, so the Vite config can
 * read it.
 */

/** The open sidebar's width in pixels (Tailwind `w-64`). */
export const SIDEBAR_OPEN_WIDTH = 256;
/** The closed rail's width in pixels: room for a 36px icon button with 10px either side. */
export const SIDEBAR_CLOSED_WIDTH = 56;
