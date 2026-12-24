import { isRegistered } from '@/themes/registry'

/** Stored theme value meaning "follow the OS/browser light-dark setting". */
export const SYSTEM_THEME = 'system'

const prefersDark =
  typeof window !== 'undefined' && typeof window.matchMedia === 'function'
    ? window.matchMedia('(prefers-color-scheme: dark)')
    : null

/**
 * Resolve a stored theme preference to an actual daisyUI theme name.
 *
 * - A member's own choice wins, if it is a theme this build has.
 * - With no choice (anonymous visitors, members who never picked one), the
 *   space's default from `[theme] default_theme` applies (#305).
 * - "system", or nothing at all, follows the device's light/dark setting.
 *
 * A name this build does not have -- a theme since removed, a stale value --
 * is treated as no choice rather than written to `data-theme`, where daisyUI
 * would silently fall back and the page would look unstyled.
 */
export function resolveTheme(
  theme: string | null | undefined,
  spaceDefault?: string | null
): string {
  if (theme !== SYSTEM_THEME) {
    if (isRegistered(theme)) return theme
    if (isRegistered(spaceDefault)) return spaceDefault
  }
  return prefersDark?.matches ? 'css-dark' : 'css-light'
}

/** Subscribe to OS light/dark changes; returns an unsubscribe function. */
export function onSystemThemeChange(callback: () => void): () => void {
  prefersDark?.addEventListener('change', callback)
  return () => prefersDark?.removeEventListener('change', callback)
}
