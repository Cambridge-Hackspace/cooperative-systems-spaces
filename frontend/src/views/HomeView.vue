<template>
  <div class="container mx-auto px-4 py-8">
    <!--
      The space's own front page (#304): its index page from the site-pages
      repository. Everything below it on this page is live data, not wording.
    -->
    <!-- #298: a member waiting on onboarding is told first. -->
    <OnboardingPrompt />
    <div v-if="authStore.isAuthenticated" class="mb-8 flex flex-wrap items-center gap-4">
      <h2 class="text-2xl font-bold">Welcome back!</h2>
      <router-link to="/profile/me" class="btn btn-primary">Visit your dashboard</router-link>
    </div>
    <div v-else class="mb-8">
      <h2 class="text-2xl font-bold mb-2">Join {{ siteName }}</h2>
      <p class="text-base-content/70 mb-4">
        Become a {{ siteName }} member, join us and help support our efforts to get bigger and
        better.
      </p>
      <router-link to="/join" class="btn btn-primary">Become a Member</router-link>
    </div>
    <BrandPage slug="index">
      <template #fallback>
        <h1 class="text-4xl font-bold mb-4">{{ siteName }}</h1>
        <BrandContact />
      </template>
    </BrandPage>

    <!-- Hours today + Links — shown side by side when both have content. -->
    <section
      v-if="publicSchedules.length || homeLinks.length"
      class="mt-16 grid gap-8 max-w-5xl mx-auto md:grid-cols-2"
    >
      <!-- Hours today -->
      <div v-if="publicSchedules.length">
        <h2 class="text-2xl font-semibold mb-2">Hours today</h2>
        <p class="text-sm text-base-content/70 mb-4">
          Posted hours for {{ todayLabel }}. Times are local to the space.
        </p>
        <div class="grid gap-3">
          <div v-for="row in scheduleRowsToday" :key="row.id" class="card bg-base-200 shadow-sm">
            <div class="card-body py-4">
              <div class="flex items-center justify-between">
                <h3 class="font-semibold">{{ row.name }}</h3>
                <span class="badge badge-sm" :class="row.openNow ? 'badge-success' : 'badge-ghost'">
                  {{ row.openNow ? 'Open now' : 'Closed' }}
                </span>
              </div>
              <p v-if="row.description" class="text-xs text-base-content/70">
                {{ row.description }}
              </p>
              <div v-if="row.windows.length" class="font-mono text-sm">
                {{ row.windows.map((w) => `${w.start}–${w.end}`).join(', ') }}
              </div>
              <div v-else class="text-sm text-base-content/60 italic">Closed today</div>
            </div>
          </div>
        </div>
      </div>

      <!-- Links (audience-gated by the server). -->
      <div v-if="homeLinks.length">
        <h2 class="text-2xl font-semibold mb-2">Links</h2>
        <p class="text-sm text-base-content/70 mb-4">Useful destinations curated by your admins.</p>
        <div class="grid gap-3">
          <a
            v-for="l in homeLinks"
            :key="l.id"
            :href="l.url"
            target="_blank"
            rel="noopener"
            class="card bg-base-200 shadow-sm hover:bg-base-300 transition-colors"
          >
            <div class="card-body py-4">
              <div class="flex items-start justify-between gap-2">
                <h3 class="font-semibold">
                  <span v-if="l.icon" class="mr-1">{{ l.icon }}</span
                  >{{ l.label }}
                </h3>
                <span
                  v-if="l.audience !== 'everyone'"
                  class="badge badge-sm whitespace-nowrap"
                  :class="audienceBadgeClass(l.audience)"
                  :title="audienceTooltip(l.audience)"
                >
                  {{ audienceLabel(l.audience) }}
                </span>
              </div>
              <p v-if="l.description" class="text-xs text-base-content/70">{{ l.description }}</p>
            </div>
          </a>
        </div>
      </div>
    </section>

    <!-- Modules' sections: the calendar's coming events, when it is on (#306) -->
    <component :is="slot.component" v-for="slot in moduleSlots" :key="slot.id" />
  </div>
</template>

<script setup lang="ts">
import { ref, computed, defineAsyncComponent, onMounted } from 'vue'
import { useAuthStore } from '@/stores/auth'
import { useConfigStore } from '@/stores/config'
import BrandContact from '@/components/BrandContact.vue'
import OnboardingPrompt from '@/components/OnboardingPrompt.vue'
import BrandPage from '@/components/BrandPage.vue'
import { schedulesApi, homeLinksApi } from '@/utils/api'
import { homeSlots } from '@/modules/registry'
import type { DayOfWeek, HomeLink, HomeLinkAudience, Schedule } from '@/types'

const authStore = useAuthStore()
const configStore = useConfigStore()
const siteName = computed(() => configStore.siteName())
/** The enabled modules' sections, each loaded on demand (#306). */
const moduleSlots = computed(() =>
  homeSlots(configStore.config).map((slot) => ({
    id: slot.id,
    component: defineAsyncComponent(slot.load),
  }))
)

/** Public schedules drive the "Hours today" panel. */
const publicSchedules = ref<Schedule[]>([])

const dowMap: Record<number, DayOfWeek> = {
  0: 'sun',
  1: 'mon',
  2: 'tue',
  3: 'wed',
  4: 'thu',
  5: 'fri',
  6: 'sat',
}
const dowLabel: Record<DayOfWeek, string> = {
  mon: 'Monday',
  tue: 'Tuesday',
  wed: 'Wednesday',
  thu: 'Thursday',
  fri: 'Friday',
  sat: 'Saturday',
  sun: 'Sunday',
}
const today: DayOfWeek = dowMap[new Date().getDay()]
const todayLabel = dowLabel[today]

const scheduleRowsToday = computed(() =>
  publicSchedules.value.map((s) => {
    const windows = s.intervals
      .filter((iv) => iv.day === today)
      .sort((a, b) => a.start.localeCompare(b.start))
    return {
      id: s.id,
      name: s.name,
      description: s.description,
      windows,
      openNow: windows.some((w) => isNowBetween(w.start, w.end)),
    }
  })
)

function isNowBetween(start: string, end: string): boolean {
  const d = new Date()
  const nowMin = d.getHours() * 60 + d.getMinutes()
  return toMin(start) <= nowMin && nowMin < toMin(end)
}
function toMin(hhmm: string): number {
  const [h, m] = hhmm.split(':').map((n) => parseInt(n, 10))
  return (h || 0) * 60 + (m || 0)
}

async function loadPublicSchedules() {
  try {
    const r = await schedulesApi.publicList()
    if (r.success && r.data) publicSchedules.value = r.data
  } catch {
    publicSchedules.value = []
  }
}

/** Admin-curated home links; server filters by audience using any bearer token. */
const homeLinks = ref<HomeLink[]>([])

async function loadHomeLinks() {
  try {
    const r = await homeLinksApi.publicList()
    if (r.success && r.data) homeLinks.value = r.data
  } catch {
    homeLinks.value = []
  }
}

function audienceLabel(a: HomeLinkAudience): string {
  return {
    everyone: 'Everyone',
    anonymous: 'Anonymous',
    logged_in: 'Members & guests',
    member: 'Members+',
    staff: 'Staff+',
  }[a]
}
function audienceBadgeClass(a: HomeLinkAudience): string {
  return {
    everyone: 'badge-ghost',
    anonymous: 'badge-warning',
    logged_in: 'badge-info',
    member: 'badge-success',
    staff: 'badge-secondary',
  }[a]
}
function audienceTooltip(a: HomeLinkAudience): string {
  return {
    everyone: 'Visible to everyone',
    anonymous: 'Visible only to signed-out visitors',
    logged_in: 'Visible to any authenticated user',
    member: 'Visible to Members or higher',
    staff: 'Visible to Staff or higher',
  }[a]
}

onMounted(() => {
  void loadPublicSchedules()
  void loadHomeLinks()
})
</script>
