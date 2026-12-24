/**
 * The paper colours (shared.css) for things drawn on a canvas, which cannot
 * take a CSS class: the signature pads (#305).
 */
const FALLBACK: Record<PaperColour, string> = {
  '--paper': '#ffffff',
  '--paper-ink': '#000000',
  '--paper-pen': '#1f3a8a',
}

export type PaperColour = '--paper' | '--paper-ink' | '--paper-pen'

/** The value of a paper colour; its shared.css value if styles have not loaded. */
export function paperColour(name: PaperColour): string {
  const v =
    typeof document === 'undefined'
      ? ''
      : getComputedStyle(document.documentElement).getPropertyValue(name).trim()
  return v || FALLBACK[name]
}
