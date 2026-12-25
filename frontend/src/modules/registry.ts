// Features are modules the app is assembled from (#306).
//
// A module is a feature a server can switch on or off: visitors, doors, the
// calendar, and so on. Each one declares what it adds to the app -- its
// routes, its cards on the admin dashboard -- and the shell builds itself from
// the modules the server reports as enabled. A module that is off registers no
// routes, so its URLs reach the not-found page instead of rendering an empty
// one, and contributes no cards.
//
// Modules are in-repo: loading one from outside the bundle is out of scope
// until a space needs it.

import type { AsyncComponentLoader } from 'vue'
import type { RouteRecordRaw, Router } from 'vue-router'
import type { PublicConfig } from '@/stores/config'
import { calendar } from './calendar'
import { cmi5 } from './cmi5'
import { groupsio } from './groupsio'
import { membership } from './membership'
import { site } from './site'
import { toolBilling } from './tool-billing'
import { visitors } from './visitors'
import { wiki } from './wiki'

export interface AdminCard {
  /** Unique across modules; the dashboard keys and tests by it. */
  id: string
  /** The permission a member needs to see the card (#301). */
  permission: string
  /** Loads the card, as a route loads its page, so a module's cards cost nothing until shown. */
  load: AsyncComponentLoader
}

/**
 * Where on a member's own profile a module's card goes: `lead` above the
 * account's own cards (email addresses and the rest), `body` with the
 * features' cards below them.
 */
export type ProfilePlacement = 'lead' | 'body'

export interface ProfileCard {
  /** Unique across modules; the profile keys and tests by it. */
  id: string
  placement: ProfilePlacement
  /** Loads the card on demand, as an admin card is loaded. */
  load: AsyncComponentLoader
}

/** A link in the site's navigation: the desktop bar, the mobile menu and the footer. */
export interface NavEntry {
  /** Unique across modules; the navigation keys and tests by it. */
  id: string
  label: string
  to: string
  /** The route that marks this entry as the page you are on. */
  routeName: string
  /** A permission the member needs to see it; none means everyone, signed in or not. */
  permission?: string
  /**
   * Whether the server's config puts this entry in the navigation, beyond the
   * module being on (the wiki's link setting, say). Absent means always.
   */
  shown?: (config: PublicConfig | null) => boolean
  /** Whether the footer carries it too. The footer is short, so only by choice. */
  footer?: boolean
  /** Shown only to a signed-in member, whatever they hold. */
  signedIn?: boolean
  /** Which menu: the main navigation (the default) or the Admin submenu. */
  menu?: 'main' | 'admin'
}

/** Who is looking at the navigation. */
export interface Viewer {
  signedIn: boolean
  can: (permission: string) => boolean
}

/** A section a module adds to the home page, below the space's own. */
export interface HomeSlot {
  id: string
  load: AsyncComponentLoader
}

export interface AppModule {
  id: string
  /** Whether the server has this module switched on, read off /config/public. */
  enabled: (config: PublicConfig | null) => boolean
  routes: RouteRecordRaw[]
  adminCards?: AdminCard[]
  /** Cards on the member's own profile. Shown only there, never on someone else's. */
  profileCards?: ProfileCard[]
  navEntries?: NavEntry[]
  homeSlots?: HomeSlot[]
}

// prettier-ignore
export const MODULES: readonly AppModule[] = [
  calendar,
  wiki,
  site,
  cmi5,
  membership,
  toolBilling,
  groupsio,
  visitors,
]

export function enabledModules(
  config: PublicConfig | null,
  modules: readonly AppModule[] = MODULES
): AppModule[] {
  return modules.filter((m) => m.enabled(config))
}

/**
 * Add each enabled module's routes to `router`, once. Returns the names of the
 * routes it added; a route already present is left alone, so calling this
 * again is harmless.
 */
export function installModuleRoutes(
  router: Router,
  config: PublicConfig | null,
  modules: readonly AppModule[] = MODULES
): string[] {
  const added: string[] = []
  for (const m of enabledModules(config, modules)) {
    for (const route of m.routes) {
      const name = route.name
      if (typeof name !== 'string') {
        throw new Error(`module ${m.id}: every route needs a string name, so it is added once`)
      }
      if (router.hasRoute(name)) continue
      router.addRoute(route)
      added.push(name)
    }
  }
  return added
}

/** The admin dashboard's module cards this member may see, in module order. */
export function adminCards(
  config: PublicConfig | null,
  can: (permission: string) => boolean,
  modules: readonly AppModule[] = MODULES
): AdminCard[] {
  return enabledModules(config, modules)
    .flatMap((m) => m.adminCards ?? [])
    .filter((card) => can(card.permission))
}

/** The enabled modules' cards for one place on a member's own profile, in module order. */
export function profileCards(
  config: PublicConfig | null,
  placement: ProfilePlacement,
  modules: readonly AppModule[] = MODULES
): ProfileCard[] {
  return enabledModules(config, modules)
    .flatMap((m) => m.profileCards ?? [])
    .filter((card) => card.placement === placement)
}

/** The navigation entries of enabled modules that this member may see, in module order. */
export function navEntries(
  config: PublicConfig | null,
  viewer: Viewer,
  modules: readonly AppModule[] = MODULES
): NavEntry[] {
  return enabledModules(config, modules)
    .flatMap((m) => m.navEntries ?? [])
    .filter((entry) => entry.shown?.(config) ?? true)
    .filter((entry) => !entry.signedIn || viewer.signedIn)
    .filter((entry) => entry.permission === undefined || viewer.can(entry.permission))
}

/** The home-page sections of enabled modules, in module order. */
export function homeSlots(
  config: PublicConfig | null,
  modules: readonly AppModule[] = MODULES
): HomeSlot[] {
  return enabledModules(config, modules).flatMap((m) => m.homeSlots ?? [])
}
