<template>
  <!--
    "Coming up" (#307): the next seven days as a strip of days, then every
    upcoming event under the day it starts. The strip is for scanning ("is
    anything on Thursday?"), the list for reading. Built from daisyUI components
    and theme tokens only; the one colour of its own is each calendar's, which is
    data.
  -->
  <section class="calendar-events card bg-base-200">
    <div class="card-body gap-6">
      <div class="calendar-header flex flex-wrap items-baseline justify-between gap-3">
        <div>
          <h2 class="card-title">Coming up</h2>
          <p v-if="!loading && !error" class="week-summary text-sm text-base-content/70">
            {{ weekSummary }}
          </p>
        </div>
        <button
          v-if="!loading"
          type="button"
          class="refresh-btn btn btn-sm btn-ghost"
          :disabled="refreshing"
          :aria-busy="refreshing"
          title="Refresh calendar events"
          @click="refreshEvents"
        >
          {{ refreshing ? 'Refreshing…' : 'Refresh' }}
        </button>
      </div>

      <div v-if="loading" class="loading-state flex items-center gap-3" aria-live="polite">
        <span class="spinner loading loading-spinner"></span>
        <p>Loading events...</p>
      </div>
      <div v-else-if="error" class="error-state alert alert-error" role="alert">
        <p>{{ error }}</p>
        <button type="button" class="retry-btn btn btn-sm" @click="() => fetchEvents()">
          Try Again
        </button>
      </div>
      <template v-else>
        <!-- The next seven days, today first. -->
        <ol class="week-strip grid grid-cols-7 gap-2" aria-label="The next seven days">
          <li
            v-for="day in week"
            :key="day.key"
            class="week-day flex min-h-24 flex-col gap-1 rounded-box border border-base-300 bg-base-100 p-2"
            :class="{ 'border-primary': day.isToday }"
            :data-day="day.key"
          >
            <div class="flex items-baseline justify-between gap-1">
              <span class="text-xs font-semibold uppercase tracking-wide text-base-content/70">{{
                day.weekday
              }}</span>
              <span
                class="day-number text-lg font-bold"
                :class="{ 'badge badge-primary': day.isToday }"
                >{{ day.number }}</span
              >
            </div>
            <span v-if="day.isToday" class="sr-only">today</span>
            <span
              v-for="e in day.shown"
              :key="e.title + e.start"
              class="strip-event truncate border-l-4 pl-1 text-xs"
              :style="{ borderLeftColor: e.calendar_color }"
              :title="e.title"
              >{{ e.all_day ? '' : formatTime(e.start) + ' ' }}{{ e.title }}</span
            >
            <span v-if="day.more" class="strip-more text-xs text-base-content/60"
              >+{{ day.more }} more</span
            >
          </li>
        </ol>

        <div v-if="events.length === 0" class="empty-state text-base-content/70">
          <p>No upcoming events scheduled</p>
        </div>
        <div v-else class="events-list flex flex-col gap-6">
          <section v-for="group in groups" :key="group.key" class="event-day-group">
            <h3
              class="day-heading mb-2 text-sm font-semibold uppercase tracking-wide text-base-content/70"
            >
              {{ dayHeading(group.key) }}
            </h3>
            <div class="flex flex-col gap-3">
              <article
                v-for="event in group.events"
                :key="event.title + event.start"
                class="event-card flex gap-4 rounded-box border-l-4 bg-base-100 p-4 text-base-content"
                :style="{ borderLeftColor: event.calendar_color }"
              >
                <div
                  class="event-date flex w-14 shrink-0 flex-col items-center justify-center rounded-box bg-base-300 py-2"
                >
                  <div class="event-day text-2xl font-bold leading-none">
                    {{ formatDay(event.start) }}
                  </div>
                  <div class="event-month text-xs font-semibold uppercase">
                    {{ formatMonth(event.start) }}
                  </div>
                </div>
                <div class="event-details min-w-0 flex-1">
                  <div class="flex flex-wrap items-center gap-2">
                    <h4 class="event-title text-lg font-bold">{{ event.title }}</h4>
                    <span v-if="weeklyDay(event)" class="weekly-badge badge badge-outline badge-sm"
                      >Weekly · {{ weeklyDay(event) }}s</span
                    >
                  </div>
                  <div
                    class="event-meta mt-1 flex flex-wrap gap-x-4 gap-y-1 text-sm text-base-content/80"
                  >
                    <span class="event-time">
                      <span v-if="event.all_day">All day</span>
                      <span v-else>
                        {{ formatTime(event.start) }}
                        <span v-if="event.end"> - {{ formatTime(event.end) }}</span>
                        <span class="event-zone ml-1 text-xs text-base-content/60">{{
                          zoneLabel(event.start, timezone)
                        }}</span>
                      </span>
                    </span>
                    <span v-if="event.location" class="event-location" :title="event.location">
                      {{ event.location }}
                    </span>
                  </div>
                  <!--
                `description_html` is rendered as markup; `description` never is.
                The distinction is the whole of #96.

                An ICS DESCRIPTION is nominally plain text, and Google Calendar
                puts HTML in it anyway -- so interpolating it showed members
                "<br><br><b>BEFORE YOU RSVP</b>" and swallowed the link to the
                pre-reading. Rendering it with v-html instead would let anyone who
                can edit a shared calendar put script on the public home page.

                So the server reduces it to Markdown and re-renders it with
                comrak's raw-HTML passthrough off (server/src/calendar/description.rs),
                and that output -- and only that output -- is what v-html gets.
                The raw field is still the fallback, interpolated, for a server
                that does not send the rendered form.
              -->
                  <!-- eslint-disable vue/no-v-html -- see above; the server renders it -->
                  <p
                    v-if="event.description_html"
                    class="event-description"
                    v-html="event.description_html"
                  ></p>
                  <!-- eslint-enable vue/no-v-html -->
                  <p v-else-if="event.description" class="event-description">
                    {{ event.description }}
                  </p>
                  <div
                    class="event-calendar-tag badge badge-sm mt-2 border-0"
                    :style="{
                      backgroundColor: event.calendar_color,
                      color: readableOn(event.calendar_color),
                    }"
                  >
                    {{ event.calendar_name }}
                  </div>
                </div>
              </article>
            </div>
          </section>
        </div>
      </template>
    </div>
  </section>
</template>

<script setup lang="ts">
import { computed, ref, onMounted, onBeforeUnmount } from 'vue'
import {
  dayNumber,
  eventsByDay,
  groupByStartDay,
  nextDays,
  weekdayLong,
  weekdayShort,
  weeklyKey,
  weeklyTitles,
} from '@/lib/coming-up'
import { clockTime, dayOfMonth, monthAbbreviation, todayKey, zoneLabel } from '@/lib/event-times'

interface CalendarEvent {
  title: string
  description?: string
  /** The description rendered by the server; see the template's comment. */
  description_html?: string
  start: string
  end?: string
  location?: string
  calendar_name: string
  calendar_color: string
  all_day: boolean
}

const props = defineProps<{
  /**
   * IANA zone to render event times in. The views pass the space's own
   * (`configStore.siteTimezone()`); left out, times render in the viewer's
   * zone, which is what this component did before #96.
   */
  timezone?: string
}>()

const events = ref<CalendarEvent[]>([])
const loading = ref(true)
const refreshing = ref(false)
const error = ref<string | null>(null)
let refreshInterval: number | null = null

onMounted(() => {
  void fetchEvents()
  // Auto-refresh every 15 minutes
  refreshInterval = window.setInterval(
    () => {
      today.value = todayKey(props.timezone)
      void fetchEvents(true) // Silent refresh
    },
    15 * 60 * 1000
  )
})

onBeforeUnmount(() => {
  if (refreshInterval) {
    clearInterval(refreshInterval)
  }
})

async function fetchEvents(silent = false) {
  if (!silent) {
    loading.value = true
  }
  error.value = null

  try {
    const response = await fetch('/api/calendar/events')

    if (!response.ok) {
      throw new Error(`Failed to fetch events: ${response.statusText}`)
    }

    events.value = asEventList(await response.json())
  } catch (err) {
    console.error('Error fetching calendar events:', err)
    error.value = err instanceof Error ? err.message : 'Failed to load calendar events'
  } finally {
    loading.value = false
  }
}

async function refreshEvents() {
  refreshing.value = true
  error.value = null

  try {
    const response = await fetch('/api/calendar/events/refresh')

    if (!response.ok) {
      throw new Error(`Failed to refresh events: ${response.statusText}`)
    }

    events.value = asEventList(await response.json())
  } catch (err) {
    console.error('Error refreshing calendar events:', err)
    error.value = err instanceof Error ? err.message : 'Failed to refresh calendar events'
  } finally {
    refreshing.value = false
  }
}

// Every one of these takes the zone from the prop. Reading an instant in the
// viewer's zone is what put an all-day event on the wrong date for everyone
// west of Greenwich and a 6:30pm class at 2:30pm for everyone.
// #307: the week strip, the day groups and the summary all derive from the
// one event list and the one "today", so they cannot disagree with each other.
const STRIP_SHOWN = 3
const today = ref(todayKey(props.timezone))

const week = computed(() => {
  const days = nextDays(today.value, 7)
  const byDay = eventsByDay(events.value, days, props.timezone)
  return days.map((key) => {
    const all = byDay.get(key) ?? []
    return {
      key,
      weekday: weekdayShort(key),
      number: dayNumber(key),
      isToday: key === today.value,
      shown: all.slice(0, STRIP_SHOWN),
      more: Math.max(0, all.length - STRIP_SHOWN),
      count: all.length,
    }
  })
})

/** Events that start or run within the next seven days, each counted once. */
const weekCount = computed(() => {
  const days = nextDays(today.value, 7)
  const byDay = eventsByDay(events.value, days, props.timezone)
  return new Set([...byDay.values()].flat()).size
})

const weekSummary = computed(() => {
  const n = weekCount.value
  if (n === 0) return 'Nothing on in the next seven days.'
  return `${n} ${n === 1 ? 'event' : 'events'} in the next seven days.`
})

const groups = computed(() => groupByStartDay(events.value, props.timezone))
const weekly = computed(() => weeklyTitles(events.value, props.timezone))

function weeklyDay(event: CalendarEvent): string {
  return weekly.value.get(weeklyKey(event.title)) ?? ''
}

/** `Today`, `Tomorrow`, or `Thursday 31 December`. */
function dayHeading(key: string): string {
  if (key === today.value) return 'Today'
  if (key === nextDays(today.value, 2)[1]) return 'Tomorrow'
  const month = new Intl.DateTimeFormat('en-US', { month: 'long', timeZone: 'UTC' }).format(
    new Date(`${key}T12:00:00Z`)
  )
  return `${weekdayLong(key)} ${dayNumber(key)} ${month}`
}

/**
 * Black or white, whichever reads on a calendar's colour. The colour is the
 * calendar's own (data), so the text on it cannot be a fixed choice: white on a
 * pale yellow calendar is unreadable.
 */
function readableOn(hex: string): string {
  const m = /^#?([0-9a-f]{6})$/i.exec(hex.trim())
  const digits = m?.[1]
  if (!digits) return 'inherit'
  const n = parseInt(digits, 16)
  const lin = (c: number) => {
    const v = c / 255
    return v <= 0.03928 ? v / 12.92 : ((v + 0.055) / 1.055) ** 2.4
  }
  const L = 0.2126 * lin((n >> 16) & 255) + 0.7152 * lin((n >> 8) & 255) + 0.0722 * lin(n & 255)
  // Black or white text, against a colour the theme did not choose (shared.css).
  return L > 0.179 ? 'var(--ink-on-light)' : 'var(--ink-on-dark)'
}

/**
 * The feed is a JSON array of events (server/src/api/calendar.rs). Anything
 * else -- an error envelope, an object, null -- is a failure to show as one,
 * not a value to iterate: the strip and the groups would throw on it and take
 * the whole section down with them.
 */
function asEventList(body: unknown): CalendarEvent[] {
  if (!Array.isArray(body))
    throw new Error('The calendar sent something that is not a list of events')
  return body as CalendarEvent[]
}

function formatDay(dateString: string): string {
  return dayOfMonth(dateString, props.timezone)
}

function formatMonth(dateString: string): string {
  return monthAbbreviation(dateString, props.timezone)
}

function formatTime(dateString: string): string {
  return clockTime(dateString, props.timezone)
}
</script>

<style scoped>
/* The description arrives as rendered markdown; Preflight flattens it, so it
   gets just enough shape to read. Colours come from the theme. */
.event-description {
  margin: 0.5rem 0;
  font-size: 0.875rem;
  line-height: 1.45;
  opacity: 0.85;
}
.event-description :deep(p) {
  margin: 0 0 0.5rem 0;
}
.event-description :deep(p:last-child) {
  margin-bottom: 0;
}
.event-description :deep(a) {
  text-decoration: underline;
}
.event-description :deep(ul),
.event-description :deep(ol) {
  margin: 0.25rem 0 0.5rem 1.25rem;
  list-style: disc;
}
/* Seven columns read on a phone only when they can scroll sideways. */
@media (max-width: 640px) {
  .week-strip {
    grid-template-columns: repeat(7, minmax(5.5rem, 1fr));
    overflow-x: auto;
  }
}
</style>
