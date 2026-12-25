/**
 * Whether decorative motion runs (#305).
 *
 * Two things can stop it: the device asking for reduced motion, and the
 * person switching it off here. The switch is kept per device, in
 * localStorage, because how much movement someone can work next to is about
 * where they are as much as who they are. It is written to `<html
 * data-motion>` so a theme's CSS can honour it without asking JavaScript.
 */
const KEY = 'css-motion'

const reduced =
  typeof window !== 'undefined' && typeof window.matchMedia === 'function'
    ? window.matchMedia('(prefers-reduced-motion: reduce)')
    : null

function stored(): string | null {
  try {
    return localStorage.getItem(KEY)
  } catch {
    // Storage can be refused (private windows, a full quota); motion then
    // follows the device alone.
    return null
  }
}

/** The person's own switch: false only when they turned motion off here. */
export function motionSwitchedOn(): boolean {
  return stored() !== 'off'
}

/** Whether decorative motion may run right now. */
export function motionAllowed(): boolean {
  return motionSwitchedOn() && !reduced?.matches
}

/** Record the person's choice and show it on `<html>`. */
export function setMotion(on: boolean, root: HTMLElement = document.documentElement): void {
  try {
    if (on) localStorage.removeItem(KEY)
    else localStorage.setItem(KEY, 'off')
  } catch {
    // As above: the choice holds for this page even if it cannot be kept.
  }
  applyMotion(root, on)
}

/** Write the current choice to `<html data-motion>`. */
export function applyMotion(
  root: HTMLElement = document.documentElement,
  on: boolean = motionSwitchedOn()
): void {
  root.setAttribute('data-motion', on ? 'on' : 'off')
}
