/**
 * The tiers, as the server describes them (#301).
 *
 * The client keeps no list of role names. What a tier is called, how it is
 * labelled and what it means (member, staff, admin access) all come from
 * `GET /api/roles/tiers`, so an administrator can relabel a tier or add one
 * -- an onboarding tier below the member tier, say -- without a frontend
 * change.
 */
import { defineStore } from 'pinia'
import { computed, ref } from 'vue'
import { rolesApi } from '@/utils/api'
import type { Tier } from '@/types'

/** What to show for `name`: its display name, else the name itself. */
export function tierLabel(tiers: readonly Tier[], name: string | null | undefined): string {
  if (!name) return ''
  const tier = tiers.find((t) => t.name === name)
  return tier?.display_name || name
}

/**
 * The badge for `name`, by what the tier means rather than what it is
 * called: admin access, staff access, member access, or below membership
 * (the lowest tier plain, any other informational). A name that is not a
 * tier is plain.
 */
export function tierBadgeClass(tiers: readonly Tier[], name: string | null | undefined): string {
  const tier = tiers.find((t) => t.name === name)
  if (!tier) return 'badge-ghost'
  if (tier.admin) return 'badge-error'
  if (tier.staff) return 'badge-warning'
  if (tier.member) return 'badge-success'
  const lowest = tiers.reduce<Tier | null>((lo, t) => (!lo || t.level < lo.level ? t : lo), null)
  return lowest?.name === tier.name ? 'badge-ghost' : 'badge-info'
}

/** The member tier: the lowest tier carrying member access. */
export function memberTier(tiers: readonly Tier[]): Tier | undefined {
  return [...tiers].sort((a, b) => a.level - b.level).find((t) => t.member)
}

/**
 * The tiers billing may give, lowest first: no staff or admin access and no
 * higher than the member tier. The server enforces the same rule; this only
 * decides what a form offers.
 */
export function billableTiers(tiers: readonly Tier[]): Tier[] {
  const ceiling = memberTier(tiers)
  if (!ceiling) return []
  return [...tiers]
    .sort((a, b) => a.level - b.level)
    .filter((t) => !t.staff && !t.admin && t.level <= ceiling.level)
}

/** The tiers strictly below `name`, highest first (a lapse's choices). */
export function tiersBelow(tiers: readonly Tier[], name: string): Tier[] {
  const of = tiers.find((t) => t.name === name)
  if (!of) return []
  return [...tiers].sort((a, b) => b.level - a.level).filter((t) => t.level < of.level)
}

export const useTiersStore = defineStore('tiers', () => {
  const tiers = ref<Tier[]>([])
  const loaded = ref(false)
  let inflight: Promise<void> | null = null

  /** Load once; later calls share the first. `force` reloads. */
  const load = (force = false): Promise<void> => {
    if (loaded.value && !force) return Promise.resolve()
    if (inflight !== null && !force) return inflight
    inflight = rolesApi
      .tiers()
      .then((res) => {
        if (res.success && res.data) {
          tiers.value = [...res.data].sort((a, b) => a.level - b.level)
          loaded.value = true
        }
      })
      .finally(() => {
        inflight = null
      })
    return inflight
  }

  // Getters returning functions, not actions: they read state only, and a
  // testing pinia stubs actions but leaves getters live.
  const label = computed(() => (name: string | null | undefined) => tierLabel(tiers.value, name))
  const badgeClass = computed(
    () => (name: string | null | undefined) => tierBadgeClass(tiers.value, name)
  )
  const options = computed(() =>
    tiers.value.map((t) => ({ value: t.name, label: tierLabel(tiers.value, t.name) }))
  )
  const member = computed(() => memberTier(tiers.value))
  const billable = computed(() => billableTiers(tiers.value))
  const below = computed(() => (name: string) => tiersBelow(tiers.value, name))

  return { tiers, loaded, load, label, badgeClass, options, member, billable, below }
})
