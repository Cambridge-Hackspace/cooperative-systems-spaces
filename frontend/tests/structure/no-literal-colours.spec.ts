// Pages take their colours from the theme (#305).
//
// A theme restyles whatever is built from daisyUI's components and its
// tokens (bg-base-200, text-error, border-primary...). A colour written
// straight into a view or component -- a hex value in scoped CSS, an inline
// `style="background-color: ..."`, a Tailwind palette class like
// `text-blue-600` -- ignores the theme: it is the same on the workshop wall as
// on css-light, which is how a page ends up unreadable in a theme nobody
// tested it under.
//
// So colours live in src/themes/ (each theme's skin) and tailwind.config.js
// (each theme's tokens), and this fails on one anywhere else under src/.
//
// THE BUDGET, and what it narrows. About six hundred literals predated this
// check, across 29 files; the first change took twelve of those files to
// zero, and these remain. Replacing them is the rest of #305, a few
// files at a time, each one looked at in every theme. Until then each of those
// files may keep the count it has: BUDGET below lists them. A file not listed
// gets no colours at all, a listed file may not gain any, and a listed file
// that loses some must have its budget lowered to match -- the same ratchet as
// checks/tests/database_errors_keep_their_meaning.rs. What this does not
// prove, while BUDGET is not empty: that the listed files follow the theme.
//
// What counts as a colour:
//   - hex: #rgb, #rgba, #rrggbb, #rrggbbaa;
//   - functions: rgb(), rgba(), hsl(), hsla(), hwb(), lab(), lch(), oklab(), oklch();
//   - Tailwind palette classes: text-red-500, bg-white, border-slate-200...;
//   - named colours as a CSS value: `color: white`, `background: black`...
// Comments are stripped first: "(#305)" in a comment is an issue, not a colour.

import { readFileSync, readdirSync, statSync } from 'node:fs'
import { join, relative } from 'node:path'
import { describe, expect, it } from 'vitest'

const ROOT = process.cwd()
const SRC = join(ROOT, 'src')
/** Where colours belong. */
const THEMES_DIR = join(SRC, 'themes')

function sourceFiles(dir: string): string[] {
  const out: string[] = []
  for (const name of readdirSync(dir)) {
    const path = join(dir, name)
    if (path === THEMES_DIR) continue
    if (statSync(path).isDirectory()) out.push(...sourceFiles(path))
    else if (/\.(vue|ts|js|css)$/.test(name)) out.push(path)
  }
  return out
}

/** Remove comments, keeping line structure so nothing else moves. */
export function stripComments(src: string): string {
  const blank = (m: string) => m.replace(/[^\n]/g, ' ')
  return (
    src
      .replace(/<!--[\s\S]*?-->/g, blank)
      .replace(/\/\*[\s\S]*?\*\//g, blank)
      // A line comment, but not the `//` of a URL (`https://`).
      .replace(/(^|[^:\\])\/\/[^\n]*/g, (m, lead: string) => lead + blank(m.slice(lead.length)))
  )
}

const PALETTE =
  'slate|gray|grey|zinc|neutral|stone|red|orange|amber|yellow|lime|green|emerald|teal|cyan|sky|blue|indigo|violet|purple|fuchsia|pink|rose'
const UTILITIES =
  'text|bg|border|border-[trblxy]|ring|ring-offset|from|via|to|fill|stroke|outline|divide|accent|decoration|shadow|caret|placeholder'
const NAMED =
  'white|black|red|green|blue|yellow|orange|purple|pink|gray|grey|silver|maroon|navy|teal|olive|lime|aqua|fuchsia|brown|gold|crimson|tomato|coral|salmon|beige|ivory|khaki|indigo|violet|cyan|magenta|lightgray|lightgrey|darkgray|darkgrey|whitesmoke'

export const KINDS: Record<string, RegExp> = {
  hex: /(?<![\w&#])#(?:[0-9a-fA-F]{8}|[0-9a-fA-F]{6}|[0-9a-fA-F]{3,4})(?![\w-])/g,
  function: /\b(?:rgba?|hsla?|hwb|lab|lch|oklab|oklch)\(/g,
  palette: new RegExp(
    `(?<![\\w-])(?:[a-z-]+:)*(?:${UTILITIES})-(?:(?:${PALETTE})-\\d{2,3}|white|black)(?:\\/\\d{1,3})?(?![\\w-])`,
    'g'
  ),
  named: new RegExp(
    `(?:^|[\\s;{"'])(?:color|background|background-color|border(?:-(?:top|right|bottom|left|block|inline)(?:-(?:start|end))?)?(?:-color)?|outline|outline-color|column-rule(?:-color)?|text-decoration(?:-color)?|caret-color|accent-color|fill|stroke|box-shadow|text-shadow)\\s*:[^;"'}\\n]*?(?<![\\w-])(?:${NAMED})(?![\\w-])`,
    'gi'
  ),
}

/** Every colour literal in a source text, as "kind: match". */
export function colourLiterals(src: string): string[] {
  const code = stripComments(src)
  const found: string[] = []
  for (const [kind, re] of Object.entries(KINDS)) {
    for (const m of code.matchAll(re)) found.push(`${kind}: ${m[0].trim()}`)
  }
  return found
}

// prettier-ignore
const BUDGET: Record<string, number> = {
  'src/components/FacilityGraph.vue': 14,
  'src/components/ToolTrainingCard.vue': 68,
}

function counts(): Record<string, number> {
  const out: Record<string, number> = {}
  for (const path of sourceFiles(SRC)) {
    const n = colourLiterals(readFileSync(path, 'utf8')).length
    if (n > 0) out[relative(ROOT, path)] = n
  }
  return out
}

describe('the check can see what it is for', () => {
  // One planted example per kind, modelled on what the existing pages
  // actually contain. Each must be found, or that kind passes everywhere.
  const planted: Record<string, string> = {
    hex: '.tool-card { border: 1px solid #e0e0e0; }',
    function: '.overlay { background: rgba(0, 0, 0, 0.5); }',
    palette: '<span class="text-blue-600 hover:bg-gray-100">x</span>',
    named: '<div style="background-color: white">x</div>',
  }
  for (const [kind, text] of Object.entries(planted)) {
    it(`finds a ${kind} colour`, () => {
      const hits = colourLiterals(text)
      expect(
        hits.some((h) => h.startsWith(`${kind}:`)),
        `${kind} not found in ${text}`
      ).toBe(true)
    })
  }

  it('finds a named colour in a side shorthand, and in the other colour properties', () => {
    // `border-left: 4px solid red` passed the first version, which knew the
    // `border` shorthand and `border-*-color` but not a side's shorthand.
    for (const css of [
      '.a { border-left: 4px solid red; }',
      '.a { border-block-end: 1px dashed black; }',
      '.a { border-top-color: white; }',
      '.a { text-decoration: underline wavy red; }',
      '.a { column-rule: 1px solid gray; }',
      '.a { caret-color: blue; }',
      '.a { accent-color: green; }',
    ]) {
      expect(colourLiterals(css), css).toHaveLength(1)
    }
    // And a side's width or style alone is not a colour.
    expect(colourLiterals('.a { border-left: 4px solid; border-top-width: 2px; }')).toEqual([])
  })

  it('finds the short hex, the alpha hex and an opacity-suffixed palette class', () => {
    expect(colourLiterals('a { color: #fff; } b { color: #ffffff80; }')).toEqual([
      'hex: #fff',
      'hex: #ffffff80',
    ])
    expect(colourLiterals('<p class="md:text-white/80">')).toEqual(['palette: md:text-white/80'])
  })

  it('does not count an issue number in a comment, or a theme token', () => {
    expect(colourLiterals('// See #305 and #1234.\n/* also #abc */\n<!-- #fff -->')).toEqual([])
    expect(colourLiterals('<div class="bg-base-200 text-error border-primary">')).toEqual([])
  })

  it('still counts a colour after a URL on the same line', () => {
    // The line-comment stripper must not mistake `https://` for a comment and
    // blank a real colour after it.
    expect(colourLiterals("const a = { href: 'https://x.example', c: '#123456' }")).toEqual([
      'hex: #123456',
    ])
  })

  it('reads the source tree', () => {
    expect(sourceFiles(SRC).length, 'too few files: the walk is broken').toBeGreaterThan(100)
  })
})

describe('pages take their colours from the theme', () => {
  it('no file outside the budget has a colour of its own', () => {
    const now = counts()
    const unbudgeted = Object.entries(now)
      .filter(([file]) => !(file in BUDGET))
      .map(([file]) => {
        const sample = colourLiterals(readFileSync(join(ROOT, file), 'utf8')).slice(0, 3)
        return `${file}: ${sample.join(', ')}`
      })
    expect(
      unbudgeted,
      'these files write colours of their own, so no theme reaches them. Use a theme ' +
        'token (bg-base-200, text-error, border-primary...) or, for something only one ' +
        "theme draws, put it in that theme's skin under src/themes/"
    ).toEqual([])
  })

  it('no budgeted file gained colours', () => {
    const now = counts()
    const grew = Object.entries(BUDGET)
      .filter(([file, allowed]) => (now[file] ?? 0) > allowed)
      .map(([file, allowed]) => `${file}: ${allowed} -> ${now[file] ?? 0}`)
    expect(grew, 'these files gained colours of their own').toEqual([])
  })

  it('every budget is exactly what is left, so ground won is not given back', () => {
    const now = counts()
    const shrank = Object.entries(BUDGET)
      .filter(([file, allowed]) => (now[file] ?? 0) < allowed)
      .map(([file, allowed]) => `${file}: ${allowed} -> ${now[file] ?? 0}`)
    expect(
      shrank,
      'these files have fewer colours than their budget -- good news; lower BUDGET ' +
        'to match (and delete an entry that reaches 0)'
    ).toEqual([])
  })
})
