import { defineStore } from 'pinia'
import { ref } from 'vue'
import { apiClient } from '@/utils/api'

export enum LinkLocation {
  Navigation = 'Navigation',
  HomePage = 'HomePage',
  Both = 'Both',
}

export interface PublicPagesConfig {
  wiki_enabled: boolean
  wiki_link: string // Serialized from Rust enum
  site_enabled: boolean
  site_link: string // Serialized from Rust enum
}

export interface PublicSiteConfig {
  site_name: string
  // Org abbreviation for compact labels; optional so older servers still parse.
  site_short_name?: string
}

export interface PublicToolConfig {
  tool_categories: Array<{
    value: string
    label: string
  }>
}

export interface PublicRegistrationChallengeConfig {
  enabled: boolean
  hint: string
  throttle_enabled: boolean
  terms_of_service_checkbox: boolean
  terms_of_service_md: string
  recaptcha_enabled: boolean
  recaptcha_site_key: string
}

export interface PublicDoorsConfig {
  enabled: boolean
}

export interface PublicCalendarConfig {
  enabled: boolean
  /**
   * The space's timezone, as an IANA name. Event times are rendered in it
   * rather than in the viewer's own zone -- the events happen in one building.
   * Optional because an older server does not send it; `siteTimezone()` falls
   * back to the viewer's zone, which is what the page did before.
   */
  timezone?: string
}

export interface PublicToolGuardConfig {
  enabled: boolean
  // Name of the profile field that holds the user's RFID/NFC card id.
  profile_field: string
}

export interface PublicGroupsioConfig {
  enabled: boolean
}

export interface PublicMembershipConfig {
  enabled: boolean
  stripe_enabled: boolean
  currency: string
  due_amount: string
  due_period: string
  plan_name: string
}

export interface PublicVisitorsConfig {
  enabled: boolean
}

/** Whether the cmi5 training modules are on (#306). */
export interface PublicCmi5Config {
  enabled: boolean
}

export interface PublicToolBillingConfig {
  enabled: boolean
  billing_mode: string
  currency: string
}

export interface PublicAuthConfig {
  // Already ANDed with email.enabled server-side, so this is "can a member
  // actually recover an account", not "did the operator tick the box". The
  // shipped defaults are true and false respectively, so trusting the raw flag
  // would put a link on the login page to an endpoint that answers 403.
  password_reset_enabled: boolean
  require_email_verification: boolean
}

/** One `[[branding.links]]` entry (#304). The server passes only http(s)/mailto. */
export interface PublicBrandLink {
  label: string
  url: string
}

/** Who the space is (#304): contact details and links the space supplies. */
export interface PublicBrandingConfig {
  contact_email: string
  links: PublicBrandLink[]
}

/** The parts of `[theme]` the SPA reads. Logo and favicon are branding assets. */
export interface PublicThemeConfig {
  logo_url?: string | null
  favicon_url?: string | null
  /** The space's theme for anyone who has not chosen one (#305). */
  default_theme?: string | null
}

export interface PublicConfig {
  // Optional for the same reason as the flags below: a server older than this
  // change emits no auth block, and the login page must not offer recovery it
  // cannot deliver.
  auth?: PublicAuthConfig
  registration_challenge: PublicRegistrationChallengeConfig
  tools: PublicToolConfig
  site: PublicSiteConfig
  pages: PublicPagesConfig
  // Optional: a server older than #304 sends neither, and the pages then show
  // their neutral fallbacks and the name as a text wordmark.
  theme?: PublicThemeConfig
  branding?: PublicBrandingConfig
  // Feature flags surfaced from server config.toml. All default to false on
  // older servers that don't yet emit these blocks.
  doors?: PublicDoorsConfig
  calendar?: PublicCalendarConfig
  toolguard?: PublicToolGuardConfig
  groupsio?: PublicGroupsioConfig
  membership?: PublicMembershipConfig
  tool_billing?: PublicToolBillingConfig
  cmi5?: PublicCmi5Config
  visitors?: PublicVisitorsConfig
}

/**
 * Whether a pages link setting puts the link in the site's navigation. Shared
 * by the store's own checks and the wiki and site modules' entries (#306).
 */
export function linkInNav(link: string | undefined): boolean {
  return link === 'Navigation' || link === 'Both'
}

export const useConfigStore = defineStore('config', () => {
  // State
  const config = ref<PublicConfig | null>(null)
  const loading = ref(false)
  const error = ref<string | null>(null)

  // The first load, shared: the router's first navigation and App's boot both
  // wait on it, and only one request goes out (#306). fetchConfig() records a
  // failure in `error` rather than throwing, so a load that brought no config
  // is forgotten and the next caller asks again. fetchConfig() still refreshes.
  let firstLoad: Promise<void> | null = null
  function ensureLoaded(): Promise<void> {
    firstLoad ??= fetchConfig().then(() => {
      if (!config.value) firstLoad = null
    })
    return firstLoad
  }

  // Actions
  async function fetchConfig() {
    loading.value = true
    error.value = null

    try {
      console.log('Fetching config from /config/public...')
      const response = await apiClient.get<PublicConfig>('/config/public')
      console.log('Raw API response:', response)
      console.log('Response data:', response.data)

      // Check if data is wrapped in ApiResponse structure
      if (response.success && response.data) {
        // Wrapped response: { success: true, data: { ... } }
        config.value = response.data
      } else {
        // Handle error case
        if (!response.success) {
          console.error('API returned unsuccessful response:', response)
          throw new Error(response.error || 'Failed to fetch config')
        }

        // This shouldn't happen, but handle it just in case
        console.error('Invalid response structure:', response)
        throw new Error('Failed to fetch config - no data in response')
      }

      console.log('Config loaded successfully:', config.value)
      console.log('Pages config:', config.value.pages)
      console.log('Wiki enabled:', config.value.pages?.wiki_enabled)
      console.log('Wiki link:', config.value.pages?.wiki_link)
      console.log('Site enabled:', config.value.pages?.site_enabled)
      console.log('Site link:', config.value.pages?.site_link)
    } catch (err: any) {
      error.value = err.message || 'Failed to fetch configuration'
      console.error('Config fetch error:', err)
      console.error('Error details:', err.response?.data)
    } finally {
      loading.value = false
    }
  }

  // Helper computed values
  // `?.` on `pages` as well as on `config`, and the difference is the whole
  // application.
  //
  // These four guards used to read `config.value?.pages.wiki_enabled`: the
  // optional chain covered `config` and stopped there. A config object whose
  // `pages` block is absent therefore threw
  // `Cannot read properties of undefined` -- inside a computed, during render.
  //
  // Vue stops patching a component whose render function throws. So App.vue
  // froze on whatever it had last rendered, which is the full-screen
  // `fixed inset-0 ... z-50` loading overlay: the application drew itself
  // correctly and then accepted no input at all, with no error visible anywhere
  // except the console.
  //
  // The type's own comment says feature blocks "default to false on older
  // servers that don't yet emit these blocks" -- so a server that omits one is
  // an expected case, and the guard was one level too shallow to survive it.
  //
  // Found by the browser tier, whose fake happened to serve a config without
  // `pages`. The fake was wrong; that is what made it a good test.
  function shouldShowWikiInNav(): boolean {
    if (!config.value?.pages?.wiki_enabled) {
      console.log('Wiki not enabled:', config.value?.pages)
      return false
    }
    const link = config.value?.pages?.wiki_link
    console.log('Wiki link location:', link)
    return linkInNav(link)
  }

  function shouldShowSiteInNav(): boolean {
    if (!config.value?.pages?.site_enabled) {
      console.log('Site not enabled:', config.value?.pages)
      return false
    }
    const link = config.value?.pages?.site_link
    console.log('Site link location:', link)
    return linkInNav(link)
  }

  function shouldShowWikiOnHomePage(): boolean {
    if (!config.value?.pages?.wiki_enabled) return false
    const link = config.value?.pages?.wiki_link
    return link === 'HomePage' || link === 'Both'
  }

  function shouldShowSiteOnHomePage(): boolean {
    if (!config.value?.pages?.site_enabled) return false
    const link = config.value?.pages?.site_link
    return link === 'HomePage' || link === 'Both'
  }

  function doorsEnabled(): boolean {
    return !!config.value?.doors?.enabled
  }

  function calendarEnabled(): boolean {
    return !!config.value?.calendar?.enabled
  }

  /**
   * The timezone to render event times in: the space's own, or the viewer's
   * when the server has not said (an older build, or config not loaded yet).
   */
  function siteTimezone(): string {
    return (
      config.value?.calendar?.timezone || Intl.DateTimeFormat().resolvedOptions().timeZone || 'UTC'
    )
  }

  function toolguardEnabled(): boolean {
    return !!config.value?.toolguard?.enabled
  }

  function groupsioEnabled(): boolean {
    return !!config.value?.groupsio?.enabled
  }

  function membershipEnabled(): boolean {
    return !!config.value?.membership?.enabled
  }

  function stripeEnabled(): boolean {
    return !!config.value?.membership?.stripe_enabled
  }

  function membershipInfo(): PublicMembershipConfig | null {
    return config.value?.membership ?? null
  }

  function toolBillingEnabled(): boolean {
    return !!config.value?.tool_billing?.enabled
  }

  function toolBillingInfo(): PublicToolBillingConfig | null {
    return config.value?.tool_billing ?? null
  }

  function visitorsEnabled(): boolean {
    return !!config.value?.visitors?.enabled
  }

  // The organization's display name, and its short label. Configurable so no
  // view hardcodes the organization name; `siteShortName` falls back to the full
  // name when no abbreviation is set.
  function siteName(): string {
    return config.value?.site?.site_name || ''
  }

  function siteShortName(): string {
    return config.value?.site?.site_short_name || siteName()
  }

  // #304: who the space is, as the space configured it. Empty means "leave it
  // out", never a placeholder.
  function contactEmail(): string {
    return config.value?.branding?.contact_email?.trim() || ''
  }

  function brandLinks(): PublicBrandLink[] {
    return config.value?.branding?.links ?? []
  }

  function logoUrl(): string {
    return config.value?.theme?.logo_url?.trim() || ''
  }

  /** `[theme] default_theme`, or '' to follow each device's light/dark setting. */
  function defaultTheme(): string {
    return config.value?.theme?.default_theme?.trim() || ''
  }

  // Name of the profile field that holds the user's RFID/NFC card id, if
  // the server has one configured. Shared between ToolGuard and door access.
  function cardIdField(): string | null {
    return config.value?.toolguard?.profile_field || null
  }

  return {
    config,
    loading,
    error,
    fetchConfig,
    ensureLoaded,
    shouldShowWikiInNav,
    shouldShowSiteInNav,
    shouldShowWikiOnHomePage,
    shouldShowSiteOnHomePage,
    doorsEnabled,
    calendarEnabled,
    siteTimezone,
    toolguardEnabled,
    groupsioEnabled,
    membershipEnabled,
    stripeEnabled,
    membershipInfo,
    toolBillingEnabled,
    toolBillingInfo,
    visitorsEnabled,
    siteName,
    siteShortName,
    contactEmail,
    brandLinks,
    logoUrl,
    defaultTheme,
    cardIdField,
  }
})
