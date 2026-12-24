/**
 * The arithmetic behind the home page's "coming up" view (#307).
 *
 * Pure functions over `YYYY-MM-DD` keys and event instants, so the view is a
 * picture of these and a test can pin every rule without a clock or a store.
 * Every instant is placed in the space's timezone through `dayKey` -- the
 * building's calendar, not the reader's (see lib/event-times.ts).
 */
import { clockTime, dayKey, daysCovered } from './event-times'

export interface TimedEvent {
  title: string
  start: string
  end?: string
  all_day: boolean
}

/** Noon UTC on a key's date: a moment no timezone can push onto another day. */
function noonOf(key: string): Date {
  const [y, m, d] = key.split('-').map(Number)
  return new Date(Date.UTC(y ?? 1970, (m ?? 1) - 1, d ?? 1, 12))
}

/** `count` consecutive day keys starting at `firstKey`. */
export function nextDays(firstKey: string, count: number): string[] {
  const start = noonOf(firstKey).getTime()
  return Array.from({ length: count }, (_, i) =>
    new Date(start + i * 86_400_000).toISOString().slice(0, 10)
  )
}

/** `Tue` for a day key. */
export function weekdayShort(key: string): string {
  return new Intl.DateTimeFormat('en-US', { weekday: 'short', timeZone: 'UTC' }).format(noonOf(key))
}

/** `Tuesday` for a day key. */
export function weekdayLong(key: string): string {
  return new Intl.DateTimeFormat('en-US', { weekday: 'long', timeZone: 'UTC' }).format(noonOf(key))
}

/** `29` for a day key. */
export function dayNumber(key: string): string {
  return String(Number(key.slice(8, 10)))
}

/**
 * The events on each of `days`, in feed order. An event spanning several days
 * is on each of them -- a weekend workshop is on Saturday *and* Sunday.
 */
export function eventsByDay<E extends TimedEvent>(
  events: E[],
  days: string[],
  timeZone?: string
): Map<string, E[]> {
  const byDay = new Map<string, E[]>(days.map((d) => [d, []]))
  for (const e of events) {
    for (const d of daysCovered(e.start, e.end, timeZone)) byDay.get(d)?.push(e)
  }
  return byDay
}

/**
 * Feed events grouped under the day they start, days in date order and
 * events in feed order within a day. Events with an unreadable start are
 * dropped rather than filed under an empty day.
 */
export function groupByStartDay<E extends TimedEvent>(
  events: E[],
  timeZone?: string
): { key: string; events: E[] }[] {
  const groups = new Map<string, E[]>()
  for (const e of events) {
    const key = dayKey(e.start, timeZone)
    if (!key) continue
    const list = groups.get(key) ?? []
    list.push(e)
    groups.set(key, list)
  }
  return [...groups.entries()]
    .sort(([a], [b]) => (a < b ? -1 : a > b ? 1 : 0))
    .map(([key, list]) => ({ key, events: list }))
}

/**
 * Titles that recur weekly in the feed, mapped to their weekday (`Tuesday`).
 *
 * Derived from the feed rather than from the calendar's recurrence rule,
 * which the API does not send: a title counts as weekly when two of its
 * occurrences start exactly seven days apart at the same local clock time, and
 * every occurrence falls on that one weekday. Titles compare case- and
 * space-insensitively. A title that turns up on two weekdays is not called
 * weekly -- saying "every Tuesday" about something that also happens on
 * Thursdays would be wrong in a way a reader acts on.
 */
export function weeklyTitles<E extends TimedEvent>(
  events: E[],
  timeZone?: string
): Map<string, string> {
  const norm = (t: string) => t.trim().replace(/\s+/g, ' ').toLowerCase()
  const byTitle = new Map<string, E[]>()
  for (const e of events) {
    if (e.all_day || !dayKey(e.start, timeZone)) continue
    const list = byTitle.get(norm(e.title)) ?? []
    list.push(e)
    byTitle.set(norm(e.title), list)
  }
  const weekly = new Map<string, string>()
  for (const [title, list] of byTitle) {
    if (list.length < 2) continue
    const weekdays = new Set(list.map((e) => weekdayLong(dayKey(e.start, timeZone))))
    if (weekdays.size !== 1) continue
    const times = list.map((e) => new Date(e.start).getTime()).sort((a, b) => a - b)
    const [first] = list
    if (!first) continue
    const clock = clockTime(first.start, timeZone)
    const sameClock = list.every((e) => clockTime(e.start, timeZone) === clock)
    const sevenApart = times.some((t, i) => {
      const next = times[i + 1]
      if (next === undefined) return false
      // Seven local days, allowing for a daylight-saving hour in between.
      const gap = next - t
      return Math.abs(gap - 7 * 86_400_000) <= 3_600_000
    })
    const [weekday] = [...weekdays]
    if (sameClock && sevenApart && weekday) weekly.set(title, weekday)
  }
  return weekly
}

/** The key `weeklyTitles` files a title under. */
export function weeklyKey(title: string): string {
  return title.trim().replace(/\s+/g, ' ').toLowerCase()
}
