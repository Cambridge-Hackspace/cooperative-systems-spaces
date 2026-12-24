/**
 * The themes a person can pick, and what each one does beyond its colours
 * (#305).
 *
 * A theme is three layers:
 *   - tokens: its daisyUI colour set in `tailwind.config.js` (radii, type and
 *     surfaces live in its skin);
 *   - a skin: CSS scoped to `[data-theme='<name>']` over daisyUI's own
 *     component classes, so a page built from those components takes the
 *     theme without being edited;
 *   - optional behaviour: `install()`, run while the theme is showing and
 *     undone when it stops (the workshop theme's wall).
 *
 * The picker lists this registry. The list is also written in
 * `tailwind.config.js` (what daisyUI compiles), `tests/fixtures/themes.json`
 * (what the contrast audit covers) and the server's `valid_themes`; the
 * structure checks hold all four to the same names in the same order, so keep
 * one entry per line in the shape below -- the checks read it.
 */
import { installWorkshopWall } from './workshop/wall'

export interface ThemeEntry {
  /** The daisyUI theme name, and what a member's choice stores. */
  value: string
  label: string
  /** The picker's heading this theme sits under. */
  group: string
  /** Behaviour while the theme shows; returns what undoes it. */
  install?: () => () => void
}

/** Not a theme: "follow the device's light or dark setting". */
export const SYSTEM_ENTRY: ThemeEntry = { value: 'system', label: 'System', group: 'CSS' }

// prettier-ignore
export const THEMES: readonly ThemeEntry[] = [
  { value: 'css-light', label: 'CSS Light', group: 'CSS' },
  { value: 'css-dark', label: 'CSS Dark', group: 'CSS' },
  { value: 'workshop', label: 'Workshop', group: 'CSS', install: installWorkshopWall },
  { value: 'afterdark', label: 'After Dark', group: 'NEIAM' },
  { value: 'her', label: 'Her', group: 'NEIAM' },
  { value: 'forest', label: 'Forest', group: 'NEIAM' },
  { value: 'sky', label: 'Sky', group: 'NEIAM' },
  { value: 'clays', label: 'Clays', group: 'NEIAM' },
  { value: 'stones', label: 'Stones', group: 'NEIAM' },
  { value: 'lofi', label: 'Lo-Fi', group: 'DAISY' },
  { value: 'black', label: 'Black', group: 'DAISY' },
  { value: 'light', label: 'Light', group: 'DAISY' },
  { value: 'dark', label: 'Dark', group: 'DAISY' },
  { value: 'cupcake', label: 'Cupcake', group: 'DAISY' },
  { value: 'corporate', label: 'Corporate', group: 'DAISY' },
]

export function isRegistered(name: string | null | undefined): name is string {
  return !!name && THEMES.some((t) => t.value === name)
}

/** The picker's groups, in the order their first theme appears. */
export function themeGroups(
  entries: readonly ThemeEntry[] = [SYSTEM_ENTRY, ...THEMES]
): { name: string; themes: ThemeEntry[] }[] {
  const groups: { name: string; themes: ThemeEntry[] }[] = []
  for (const entry of entries) {
    let group = groups.find((g) => g.name === entry.group)
    if (!group) {
      group = { name: entry.group, themes: [] }
      groups.push(group)
    }
    group.themes.push(entry)
  }
  return groups
}

/**
 * Run the showing theme's behaviour, and swap it when `data-theme` changes.
 * Returns what stops watching (and undoes the running behaviour).
 */
export function installThemeBehaviours(
  root: HTMLElement = document.documentElement,
  entries: readonly ThemeEntry[] = THEMES
): () => void {
  let running: { value: string; undo: () => void } | null = null
  const sync = () => {
    const showing = root.getAttribute('data-theme')
    if (running && running.value === showing) return
    running?.undo()
    running = null
    const entry = entries.find((t) => t.value === showing)
    if (entry?.install) running = { value: entry.value, undo: entry.install() }
  }
  const observer = new MutationObserver(sync)
  observer.observe(root, { attributes: true, attributeFilter: ['data-theme'] })
  sync()
  return () => {
    observer.disconnect()
    running?.undo()
    running = null
  }
}
