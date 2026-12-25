// The facility graph's colours, taken from the active theme (#305).
//
// Cytoscape draws on a canvas and takes its colours as values, not as CSS, so
// it cannot follow `bg-primary` the way the rest of a page does. daisyUI keeps
// each theme colour in a custom property as raw OKLCH components --
// `--p: 74.4702% .152608 85.079794` -- so this reads those, turns them into
// the hex Cytoscape understands, and hands FacilityGraph a palette. It lives
// under src/themes/ because the fallback palette below is colour, and colour
// belongs to the themes.

/** OKLCH (L as a fraction, C, h in degrees) to #rrggbb, clamped to sRGB. */
export function oklchToHex(l: number, c: number, h: number): string {
  const hr = (h * Math.PI) / 180
  const a = c * Math.cos(hr)
  const b = c * Math.sin(hr)
  // OKLab to linear sRGB (Björn Ottosson's published matrices).
  const l_ = (l + 0.3963377774 * a + 0.2158037573 * b) ** 3
  const m_ = (l - 0.1055613458 * a - 0.0638541728 * b) ** 3
  const s_ = (l - 0.0894841775 * a - 1.291485548 * b) ** 3
  const linear = [
    4.0767416621 * l_ - 3.3077115913 * m_ + 0.2309699292 * s_,
    -1.2684380046 * l_ + 2.6097574011 * m_ - 0.3413193965 * s_,
    -0.0041960863 * l_ - 0.7034186147 * m_ + 1.707614701 * s_,
  ]
  return (
    '#' +
    linear
      .map((v) => {
        const x = Math.min(1, Math.max(0, v))
        const srgb = x <= 0.0031308 ? 12.92 * x : 1.055 * x ** (1 / 2.4) - 0.055
        return Math.round(srgb * 255)
          .toString(16)
          .padStart(2, '0')
      })
      .join('')
  )
}

/** A daisyUI token's value -- "74.4702% .152608 85.079794" -- as hex, or null. */
export function daisyTokenToHex(value: string): string | null {
  const parts = value.trim().split(/\s+/)
  if (parts.length !== 3) return null
  const [ls, cs, hs] = parts as [string, string, string]
  const l = ls.endsWith('%') ? parseFloat(ls) / 100 : parseFloat(ls)
  const c = parseFloat(cs)
  const h = parseFloat(hs)
  if (![l, c, h].every(Number.isFinite)) return null
  return oklchToHex(l, c, h)
}

export interface GraphPalette {
  place: string
  placeText: string
  special: string
  specialText: string
  unset: string
  unsetText: string
  selected: string
  edge: string
  label: string
  labelBackground: string
  doorOpen: string
}

// The token each colour comes from, by daisyUI's variable name.
const TOKENS: Record<keyof GraphPalette, string> = {
  place: '--p',
  placeText: '--pc',
  special: '--wa',
  specialText: '--wac',
  unset: '--b3',
  unsetText: '--bc',
  selected: '--a',
  edge: '--n',
  label: '--bc',
  labelBackground: '--b1',
  doorOpen: '--su',
}

// The graph's colours before any theme existed, for when no theme's
// properties can be read (no stylesheet, as under jsdom).
export const FALLBACK: GraphPalette = {
  place: '#3b82f6',
  placeText: '#ffffff',
  special: '#f59e0b',
  specialText: '#000000',
  unset: '#e5e7eb',
  unsetText: '#374151',
  selected: '#fbbf24',
  edge: '#9ca3af',
  label: '#1f2937',
  labelBackground: '#ffffff',
  doorOpen: '#22c55e',
}

/** The active theme's palette for the graph, read off `root`. */
export function graphPalette(root: Element = document.documentElement): GraphPalette {
  const style = getComputedStyle(root)
  const out = { ...FALLBACK }
  for (const key of Object.keys(TOKENS) as (keyof GraphPalette)[]) {
    const hex = daisyTokenToHex(style.getPropertyValue(TOKENS[key]))
    if (hex) out[key] = hex
  }
  return out
}

/** Call `onChange` whenever the theme on `root` changes; returns a stop. */
export function onThemeChange(
  onChange: () => void,
  root: Element = document.documentElement
): () => void {
  const observer = new MutationObserver(onChange)
  observer.observe(root, { attributes: true, attributeFilter: ['data-theme'] })
  return () => observer.disconnect()
}
