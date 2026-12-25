// The theme layer (#305): the registry, how a theme is resolved, the motion
// switch, and the workshop wall's geometry.

import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'

import {
  SYSTEM_ENTRY,
  THEMES,
  installThemeBehaviours,
  isRegistered,
  themeGroups,
  type ThemeEntry,
} from '@/themes/registry'
import { resolveTheme } from '@/utils/theme'
import { applyMotion, motionAllowed, motionSwitchedOn, setMotion } from '@/utils/motion'
import {
  GRID,
  along,
  installWorkshopWall,
  layTraces,
  pulseOrder,
  seeded,
} from '@/themes/workshop/wall'
import { setPrefersDark, setPrefersReducedMotion } from '../setup'

describe('the registry', () => {
  it('puts every theme in exactly one group, groups in first-appearance order', () => {
    const groups = themeGroups()
    const listed = groups.flatMap((g) => g.themes.map((t) => t.value))
    expect(listed).toEqual([SYSTEM_ENTRY.value, ...THEMES.map((t) => t.value)])
    expect(groups.map((g) => g.name)).toEqual(['CSS'])
  })

  it('keeps a group that appears out of order rather than dropping it', () => {
    // The old picker filtered groups against a fixed order list, so a theme
    // in an unlisted group vanished from the page. Groups now come from the
    // entries themselves.
    const groups = themeGroups([
      { value: 'a', label: 'A', group: 'One' },
      { value: 'b', label: 'B', group: 'Two' },
      { value: 'c', label: 'C', group: 'One' },
    ])
    expect(groups).toEqual([
      {
        name: 'One',
        themes: [expect.objectContaining({ value: 'a' }), expect.objectContaining({ value: 'c' })],
      },
      { name: 'Two', themes: [expect.objectContaining({ value: 'b' })] },
    ])
  })

  it('knows the workshop theme and does not count "system" as a theme', () => {
    expect(isRegistered('workshop')).toBe(true)
    expect(isRegistered('system')).toBe(false)
    expect(isRegistered('no-such-theme')).toBe(false)
    expect(isRegistered(undefined)).toBe(false)
  })
})

describe('theme behaviour follows data-theme', () => {
  let root: HTMLElement
  let log: string[]
  const entries: ThemeEntry[] = [
    {
      value: 'busy',
      label: 'Busy',
      group: 'X',
      install: () => {
        log.push('busy on')
        return () => log.push('busy off')
      },
    },
    {
      value: 'other',
      label: 'Other',
      group: 'X',
      install: () => {
        log.push('other on')
        return () => log.push('other off')
      },
    },
    { value: 'plain', label: 'Plain', group: 'X' },
  ]
  // MutationObserver callbacks run as microtasks.
  const settle = () => new Promise((r) => setTimeout(r, 0))

  beforeEach(() => {
    root = document.createElement('div')
    log = []
  })

  it('runs the showing theme, swaps on change, undoes on a theme without behaviour', async () => {
    root.setAttribute('data-theme', 'busy')
    const stop = installThemeBehaviours(root, entries)
    expect(log).toEqual(['busy on'])

    root.setAttribute('data-theme', 'other')
    await settle()
    expect(log).toEqual(['busy on', 'busy off', 'other on'])

    root.setAttribute('data-theme', 'plain')
    await settle()
    expect(log).toEqual(['busy on', 'busy off', 'other on', 'other off'])

    stop()
    expect(log).toHaveLength(4)
  })

  it('does not restart a behaviour when the same theme is set again', async () => {
    root.setAttribute('data-theme', 'busy')
    const stop = installThemeBehaviours(root, entries)
    root.setAttribute('data-theme', 'busy')
    await settle()
    expect(log).toEqual(['busy on'])
    stop()
    expect(log).toEqual(['busy on', 'busy off'])
  })

  it('stops watching once stopped', async () => {
    const stop = installThemeBehaviours(root, entries)
    stop()
    root.setAttribute('data-theme', 'busy')
    await settle()
    expect(log).toEqual([])
  })
})

describe('resolving a theme', () => {
  it("uses a member's own registered choice over the space's default", () => {
    expect(resolveTheme('css-dark', 'workshop')).toBe('css-dark')
  })

  it("gives the space's default to someone who has not chosen", () => {
    expect(resolveTheme(undefined, 'workshop')).toBe('workshop')
    expect(resolveTheme(null, 'workshop')).toBe('workshop')
    expect(resolveTheme('', 'workshop')).toBe('workshop')
  })

  it('treats a theme this build does not have as no choice', () => {
    expect(resolveTheme('removed-theme', 'workshop')).toBe('workshop')
    // The themes the trim removed are such names now: a member who chose one
    // sees the space's default, or follows their device.
    expect(resolveTheme('forest', 'workshop')).toBe('workshop')
    expect(resolveTheme('cupcake')).toBe('css-light')
    expect(resolveTheme('removed-theme')).toBe('css-light')
  })

  it('lets "system" follow the device even when the space has a default', () => {
    expect(resolveTheme('system', 'workshop')).toBe('css-light')
    setPrefersDark(true)
    expect(resolveTheme('system', 'workshop')).toBe('css-dark')
  })

  it('ignores a default this build does not have', () => {
    expect(resolveTheme(undefined, 'workshp')).toBe('css-light')
    setPrefersDark(true)
    expect(resolveTheme(undefined, '')).toBe('css-dark')
  })
})

describe('the motion switch', () => {
  beforeEach(() => localStorage.clear())
  afterEach(() => localStorage.clear())

  it('is on until the person turns it off, and says so on <html>', () => {
    const root = document.createElement('div')
    expect(motionSwitchedOn()).toBe(true)
    expect(motionAllowed()).toBe(true)

    setMotion(false, root)
    expect(motionSwitchedOn()).toBe(false)
    expect(motionAllowed()).toBe(false)
    expect(root.getAttribute('data-motion')).toBe('off')

    setMotion(true, root)
    expect(motionAllowed()).toBe(true)
    expect(root.getAttribute('data-motion')).toBe('on')
    expect(localStorage.getItem('css-motion'), 'on is the default, so nothing is stored').toBeNull()
  })

  it("stops for the device's reduced-motion setting whatever the switch says", () => {
    setPrefersReducedMotion(true)
    expect(motionSwitchedOn()).toBe(true)
    expect(motionAllowed()).toBe(false)
  })

  it('writes the stored choice to <html> on start', () => {
    localStorage.setItem('css-motion', 'off')
    const root = document.createElement('div')
    applyMotion(root)
    expect(root.getAttribute('data-motion')).toBe('off')
  })
})

describe("the workshop wall's geometry", () => {
  it('is the same wall every time: nothing on it is random', () => {
    expect(layTraces(1280, 800)).toEqual(layTraces(1280, 800))
    const a = seeded(7)
    const b = seeded(7)
    expect([a(), a(), a()]).toEqual([b(), b(), b()])
  })

  it('puts every corner of every trace on the grid', () => {
    const traces = layTraces(1280, 800)
    expect(traces.length).toBeGreaterThan(10)
    for (const t of traces) {
      for (const [x, y] of t.pts) {
        // `=== 0`, not toBe(0): a corner off the left edge gives -0, which
        // Object.is tells apart from 0 and which is still on the grid.
        expect(x % GRID === 0, `x=${x}`).toBe(true)
        expect(y % GRID === 0, `y=${y}`).toBe(true)
      }
    }
  })

  it('visits every trace once per round, in a fixed order', () => {
    const order = pulseOrder(20)
    expect([...order].sort((p, q) => p - q)).toEqual(Array.from({ length: 20 }, (_, i) => i))
    expect(order).toEqual(pulseOrder(20))
    expect(order, 'a shuffle, not a scan from left to right').not.toEqual(
      Array.from({ length: 20 }, (_, i) => i)
    )
  })

  it('runs a pulse from one end of a trace to the other', () => {
    const t = {
      pts: [
        [0, 0],
        [64, 0],
        [64, 32],
      ] as [number, number][],
      len: 96,
    }
    expect(along(t, 0)).toEqual([0, 0])
    expect(along(t, 0.5)).toEqual([48, 0])
    expect(along(t, 1)).toEqual([64, 32])
  })

  it('draws nothing, and leaves nothing behind, where there is no canvas', () => {
    // jsdom has no 2D context: the theme must still apply without its wall.
    const getContext = vi.spyOn(HTMLCanvasElement.prototype, 'getContext').mockReturnValue(null)
    const undo = installWorkshopWall()
    expect(document.getElementById('ws-wall')).toBeNull()
    undo()
    getContext.mockRestore()
  })
})
