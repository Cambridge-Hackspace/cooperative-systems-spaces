// `loading` is daisyUI's spinner, not a name for a loading state (#305).
//
// daisyUI styles `.loading` as the spinner itself: an inline-block 1.5rem
// square painted in currentColor through an SVG mask. So
//
//     <div v-if="loading" class="loading">Loading devices...</div>
//
// renders as a small spinning ring, and the words inside it are masked away.
// Five wrappers across four components did exactly that; nobody saw "Loading
// events..." because the theme drew a spinner over it. The spinner is meant to
// be used as `<span class="loading loading-spinner"></span>`, with one of
// daisyUI's shapes beside it, and a loading state is something else -- this
// codebase calls it `loading-state`.
//
// So this fails on a static class attribute in src/ that carries `loading`
// without a shape class next to it. What it does not prove: a `:class` binding
// that computes `loading` at runtime is not read.

import { readFileSync, readdirSync, statSync } from 'node:fs'
import { join, relative } from 'node:path'
import { describe, expect, it } from 'vitest'

const SRC = join(process.cwd(), 'src')

// daisyUI 4's spinner shapes, written out rather than read from daisyUI, so a
// shape it drops is a failure here rather than a silently wider check.
const SHAPES = ['spinner', 'dots', 'ring', 'ball', 'bars', 'infinity']

function vueFiles(dir: string): string[] {
  const out: string[] = []
  for (const name of readdirSync(dir)) {
    const path = join(dir, name)
    if (statSync(path).isDirectory()) out.push(...vueFiles(path))
    else if (name.endsWith('.vue')) out.push(path)
  }
  return out
}

/** Each static class list that names `loading` with no shape beside it. */
export function bareLoading(src: string): string[] {
  const html = src.replace(/<!--[\s\S]*?-->/g, '')
  const found: string[] = []
  // `class="..."` but not `:class="..."` or `v-bind:class`.
  for (const m of html.matchAll(/(?<![:\w-])class="([^"]*)"/g)) {
    const list = m[1] ?? ''
    const classes = list.split(/\s+/).filter(Boolean)
    if (!classes.includes('loading')) continue
    if (classes.some((c) => SHAPES.some((s) => c === `loading-${s}`))) continue
    found.push(list)
  }
  return found
}

describe('the oracle', () => {
  it('catches a loading state that daisyUI would paint over', () => {
    expect(bareLoading('<div v-if="loading" class="loading">Loading devices...</div>')).toEqual([
      'loading',
    ])
    expect(bareLoading('<p class="mt-4 loading text-sm">Wait</p>')).toEqual([
      'mt-4 loading text-sm',
    ])
  })

  it('lets the spinner through when it has a shape', () => {
    for (const shape of SHAPES) {
      expect(bareLoading(`<span class="loading loading-${shape} loading-lg"></span>`)).toEqual([])
    }
  })

  it('reads neither bindings, nor names that only start with loading, nor comments', () => {
    expect(bareLoading(`<div :class="{ loading: busy }"></div>`)).toEqual([])
    expect(bareLoading('<div class="loading-state">Loading...</div>')).toEqual([])
    expect(bareLoading('<!-- <div class="loading"></div> -->')).toEqual([])
  })

  it('reads the source tree', () => {
    expect(vueFiles(SRC).length).toBeGreaterThan(100)
  })
})

describe('the source', () => {
  it('uses `loading` only as daisyUI means it, a spinner with a shape', () => {
    const offenders = vueFiles(SRC).flatMap((f) =>
      bareLoading(readFileSync(f, 'utf8')).map((c) => `${relative(SRC, f)}: class="${c}"`)
    )
    expect(offenders).toEqual([])
  })
})
