// src/themes/graph.ts: the facility graph's colours, read off the theme.
//
// The conversion is checked against two sources that know nothing of it:
// CSS Color 4's own worked values for OKLCH, and daisyUI, which computed the
// workshop theme's custom properties from the hex in tailwind.config.js. A
// token turned back into hex must land on the hex daisyUI started from. The
// pairs are written out here rather than read from either source, so the test
// cannot agree with itself.

import { afterEach, describe, expect, it } from 'vitest'
import { FALLBACK, daisyTokenToHex, graphPalette, oklchToHex, onThemeChange } from '@/themes/graph'

/** Each channel within one step of 255. */
function near(actual: string | null, expected: string) {
  expect(actual, `expected ${expected}`).not.toBeNull()
  const got = actual ?? ''
  const ch = (h: string, i: number) => parseInt(h.slice(1 + 2 * i, 3 + 2 * i), 16)
  for (let i = 0; i < 3; i++) {
    expect(
      Math.abs(ch(got, i) - ch(expected, i)),
      `${actual} vs ${expected}, channel ${i}`
    ).toBeLessThanOrEqual(1)
  }
}

describe('oklchToHex', () => {
  it('lands on the CSS Color 4 reference points', () => {
    expect(oklchToHex(1, 0, 0)).toBe('#ffffff')
    expect(oklchToHex(0, 0, 0)).toBe('#000000')
    near(oklchToHex(0.62796, 0.25768, 29.2339), '#ff0000')
    near(oklchToHex(0.86644, 0.29483, 142.4953), '#00ff00')
    near(oklchToHex(0.45201, 0.31321, 264.052), '#0000ff')
  })

  it('clamps a colour outside sRGB rather than wrapping it', () => {
    expect(oklchToHex(0.7, 0.5, 145)).toMatch(/^#[0-9a-f]{6}$/)
  })
})

describe("daisyUI's tokens", () => {
  // [the property as daisyUI compiled it, the hex tailwind.config.js gave it]
  const WORKSHOP: [string, string, string][] = [
    ['primary', '74.4702% .152608 85.079794', '#d8a300'],
    ['secondary', '68.5862% .113939 239.593218', '#4fa3d9'],
    ['secondary-content', '21.0518% .012506 248.420729', '#14191e'],
    ['accent', '70.5237% .174185 124.36224', '#89b108'],
    ['base-100', '21.9222% .012385 248.391357', '#161b20'],
    ['base-content', '94.061% .005083 228.820692', '#e8ecee'],
    ['error', '71.0199% .182293 25.86663', '#ff6b63'],
  ]
  it.each(WORKSHOP)("turns workshop's %s back into the hex it came from", (_, token, hex) => {
    near(daisyTokenToHex(token), hex)
  })

  it('reads a lightness written as a fraction as well as a percentage', () => {
    expect(daisyTokenToHex('1 0 0')).toBe('#ffffff')
    expect(daisyTokenToHex('100% 0 0')).toBe('#ffffff')
  })

  it('refuses what is not three numbers', () => {
    for (const bad of ['', '   ', '74% .15', 'a b c', '74% .15 85 1', 'oklch(0.7 0.1 80)']) {
      expect(daisyTokenToHex(bad), JSON.stringify(bad)).toBeNull()
    }
  })
})

describe('graphPalette', () => {
  afterEach(() => {
    document.documentElement.removeAttribute('style')
  })

  it("reads each colour from the theme's property for it", () => {
    const root = document.createElement('div')
    root.style.setProperty('--p', '74.4702% .152608 85.079794')
    root.style.setProperty('--su', '70.5237% .174185 124.36224')
    root.style.setProperty('--b1', '21.9222% .012385 248.391357')
    document.body.appendChild(root)
    const p = graphPalette(root)
    root.remove()

    near(p.place, '#d8a300')
    near(p.doorOpen, '#89b108')
    near(p.labelBackground, '#161b20')
    // Nothing set for the rest, so they keep the graph's old colours.
    expect(p.special).toBe(FALLBACK.special)
    expect(p.edge).toBe(FALLBACK.edge)
  })

  it('falls back whole when no theme can be read', () => {
    const root = document.createElement('div')
    document.body.appendChild(root)
    expect(graphPalette(root)).toEqual(FALLBACK)
    root.remove()
  })

  it('falls back for a property that holds something it cannot read', () => {
    const root = document.createElement('div')
    root.style.setProperty('--p', 'not a colour')
    document.body.appendChild(root)
    expect(graphPalette(root).place).toBe(FALLBACK.place)
    root.remove()
  })
})

describe('onThemeChange', () => {
  it('fires when data-theme changes, not for other attributes, and stops when told', async () => {
    const root = document.createElement('div')
    let calls = 0
    const stop = onThemeChange(() => calls++, root)
    const settle = () => new Promise((r) => setTimeout(r, 0))

    root.setAttribute('data-theme', 'workshop')
    await settle()
    expect(calls).toBe(1)

    root.setAttribute('class', 'x')
    await settle()
    expect(calls).toBe(1)

    stop()
    root.setAttribute('data-theme', 'css-dark')
    await settle()
    expect(calls).toBe(1)
  })
})
