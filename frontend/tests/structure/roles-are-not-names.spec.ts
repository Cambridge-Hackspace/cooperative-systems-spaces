import { readdirSync, readFileSync, statSync } from 'node:fs'
import { join, relative } from 'node:path'
import { describe, expect, it } from 'vitest'

/**
 * The client decides nothing by a role's name (#301).
 *
 * What a tier is called, how it is labelled and what it means come from
 * `GET /api/roles/tiers`; what a user may reach comes from their permissions.
 * Until #301 the five seeded names were spelled out across the client -- a
 * level map in the auth store and again in the router, "staff or admin"
 * comparisons in half a dozen views, hard-coded <option>s -- so renaming a
 * tier or adding one (an onboarding tier below active) silently broke them.
 *
 * This scans `src/` for the shapes those took. The patterns are narrow on
 * purpose: `'active'` is also a card status and a Stripe status, so only a
 * comparison against something called `role`, a `roleHierarchy` map, a
 * `case` over role names in a role function, or an <option> carrying one is
 * refused.
 *
 * What this does not prove: that no name-based decision exists in a shape
 * not listed here. The component specs (RosterTable, StartTrainingModal,
 * auth-roles) carry the behavioural claim, against a tier list that renames a
 * seeded tier and adds one.
 */
const NAMES = '(?:guest|historical|active|staff|admin)'
const FORBIDDEN: ReadonlyArray<[string, RegExp]> = [
  [
    'a role compared with a seeded name',
    new RegExp(`\\w*role\\w*\\s*(?:===|!==|==)\\s*['"]${NAMES}['"]`, 'i'),
  ],
  [
    'a seeded name compared with a role',
    new RegExp(`['"]${NAMES}['"]\\s*(?:===|!==|==)\\s*[\\w.]*role\\b`, 'i'),
  ],
  ['a role level map', /\broleHierarchy\b/],
  ['an <option> naming a seeded role', new RegExp(`<option\\s+value=["']${NAMES}["']`)],
  ['a role enum member', /\bUserRole(?:Enum)?\.(?:Guest|Historical|Active|Staff|Admin)\b/],
]

/**
 * <option>s whose value happens to be a seeded name but is not a role, each
 * with why. Exactly these lines, matched whole, and nothing else.
 */
const NOT_ROLES: ReadonlyArray<[string, string]> = [
  // A home-link audience (`HomeLinkAudience`), resolved on the server from
  // the tier carrying staff.access.
  ['components/HomeLinkManagement.vue', '<option value="staff">Staff (Staff or higher)</option>'],
  // A tool's usage basis (`UsageBasis`), nothing to do with roles.
  ['components/ToolEditModal.vue', '<option value="active">Time the machine was working</option>'],
]

const SRC = join(process.cwd(), 'src')

function files(dir: string): string[] {
  return readdirSync(dir).flatMap((name) => {
    const p = join(dir, name)
    if (statSync(p).isDirectory()) return files(p)
    return /\.(ts|vue)$/.test(name) ? [p] : []
  })
}

function offences(text: string): string[] {
  const out: string[] = []
  text.split('\n').forEach((line, i) => {
    for (const [what, re] of FORBIDDEN)
      if (re.test(line)) out.push(`${i + 1}: ${what}: ${line.trim()}`)
  })
  return out
}

describe('roles are not names in the client', () => {
  it('src/ makes no decision by a seeded role name', () => {
    const found = files(SRC).flatMap((f) => {
      const rel = relative(SRC, f)
      const text = readFileSync(f, 'utf8')
        .split('\n')
        .map((line) =>
          NOT_ROLES.some(([file, ok]) => file === rel && line.trim() === ok) ? '' : line
        )
        .join('\n')
      return offences(text).map((o) => `src/${rel}:${o}`)
    })
    expect(found).toEqual([])
  })

  // Self-test: each pattern fires on the shape it exists to catch, taken from
  // the code #301 removed, and stays quiet on the look-alikes it must allow.
  it.each([
    "  return userRole === 'staff' || userRole === 'admin'",
    "    return currentUser.role === 'admin'",
    '  const roleHierarchy: Record<string, number> = {',
    '          <option value="active">Active</option>',
    '  return user && user.role === UserRoleEnum.Admin',
    "      if ('staff' === user.role) return true",
  ])('fires on %s', (line) => {
    expect(offences(line)).toHaveLength(1)
  })

  it.each([
    "  return status === 'active' || status === 'trialing' ? 'badge-success' : 'badge-ghost'",
    "const kioskBindings = computed(() => bindings.value.filter((b) => b.role === 'kiosk'))",
    "  return t.modules.some((m) => m.role === 'power')",
    '<option value="monthly">Monthly</option>',
  ])('stays quiet on %s', (line) => {
    expect(offences(line)).toEqual([])
  })
})
