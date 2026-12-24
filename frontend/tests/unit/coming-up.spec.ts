import { describe, expect, it } from 'vitest'
import {
  dayNumber,
  eventsByDay,
  groupByStartDay,
  nextDays,
  weekdayLong,
  weekdayShort,
  weeklyTitles,
} from '@/lib/coming-up'

// #307's arithmetic. Every expectation here is written out by hand rather than
// computed by the functions under test: a calendar fact a test derives from
// the code it is checking agrees with that code whether or not it is right.

const NY = 'America/New_York'

function ev(title: string, start: string, end?: string, all_day = false) {
  return { title, start, end, all_day }
}

describe('days', () => {
  it('counts on from a key across a month and a year end', () => {
    expect(nextDays('2026-12-29', 7)).toEqual([
      '2026-12-29',
      '2026-12-30',
      '2026-12-31',
      '2027-01-01',
      '2027-01-02',
      '2027-01-03',
      '2027-01-04',
    ])
  })

  it('steps over the daylight-saving change without skipping or repeating a day', () => {
    // 8 March 2026 is the US spring-forward Sunday.
    expect(nextDays('2026-03-07', 3)).toEqual(['2026-03-07', '2026-03-08', '2026-03-09'])
  })

  it('names the weekday of a key and its day number without a leading zero', () => {
    expect(weekdayShort('2026-12-29')).toBe('Tue')
    expect(weekdayLong('2027-01-02')).toBe('Saturday')
    expect(dayNumber('2027-01-02')).toBe('2')
  })
})

describe("which day an event is on, in the space's zone", () => {
  it('files a late-evening event under its local day, not its UTC one', () => {
    // 23:30 in New York on the 29th is 04:30 UTC on the 30th. It ends at
    // local midnight exactly, which belongs to the day before (end is exclusive).
    const late = ev('Late build', '2026-12-30T04:30:00Z', '2026-12-30T05:00:00Z')
    const byDay = eventsByDay([late], ['2026-12-29', '2026-12-30'], NY)
    expect(byDay.get('2026-12-29')).toEqual([late])
    expect(byDay.get('2026-12-30')).toEqual([])
    expect(groupByStartDay([late], NY).map((g) => g.key)).toEqual(['2026-12-29'])
  })

  it('puts a two-day event on both of its days', () => {
    const weekend = ev('Weekend workshop', '2027-01-02T14:00:00Z', '2027-01-03T22:00:00Z')
    const byDay = eventsByDay([weekend], ['2027-01-02', '2027-01-03', '2027-01-04'], NY)
    expect(byDay.get('2027-01-02')).toEqual([weekend])
    expect(byDay.get('2027-01-03')).toEqual([weekend])
    expect(byDay.get('2027-01-04')).toEqual([])
  })

  it('groups by start day in date order, keeping feed order within a day', () => {
    const a = ev('A', '2026-12-31T20:00:00Z')
    const b = ev('B', '2026-12-29T23:00:00Z')
    const c = ev('C', '2026-12-31T15:00:00Z')
    expect(groupByStartDay([a, b, c], NY)).toEqual([
      { key: '2026-12-29', events: [b] },
      { key: '2026-12-31', events: [a, c] },
    ])
  })

  it('drops an event whose start cannot be read rather than filing it under no day', () => {
    expect(groupByStartDay([ev('Broken', 'not a date')], NY)).toEqual([])
  })
})

describe('weekly titles', () => {
  // Project night, 18:30 New York, on three Tuesdays (UTC 23:30).
  const tue = (d: string) => ev('Project Night', `${d}T23:30:00Z`)

  it('calls a title weekly when it recurs seven days apart at the same time', () => {
    const w = weeklyTitles([tue('2026-12-29'), tue('2027-01-05'), tue('2027-01-12')], NY)
    expect([...w.entries()]).toEqual([['project night', 'Tuesday']])
  })

  it('matches a title regardless of case and spacing', () => {
    const w = weeklyTitles(
      [ev('project  night', '2026-12-29T23:30:00Z'), ev('Project Night ', '2027-01-05T23:30:00Z')],
      NY
    )
    expect(w.get('project night')).toBe('Tuesday')
  })

  it('does not call a one-off weekly', () => {
    expect(weeklyTitles([tue('2026-12-29')], NY).size).toBe(0)
  })

  it('does not call a title weekly when it also falls on another weekday', () => {
    // Two Tuesdays seven days apart would qualify on their own; the Thursday
    // two days after the second makes "every Tuesday" false.
    const thursday = ev('Project Night', '2027-01-07T23:30:00Z')
    expect(weeklyTitles([tue('2026-12-29'), tue('2027-01-05'), thursday], NY).size).toBe(0)
  })

  it('does not call it weekly when the time moves', () => {
    // Half an hour earlier: still within the daylight-saving allowance on the
    // gap, so only the same-clock-time rule can refuse it.
    const earlier = ev('Project Night', '2027-01-05T23:00:00Z')
    expect(weeklyTitles([tue('2026-12-29'), earlier], NY).size).toBe(0)
  })

  it('does not call a fortnightly event weekly', () => {
    expect(weeklyTitles([tue('2026-12-29'), tue('2027-01-12')], NY).size).toBe(0)
  })

  it('holds across a daylight-saving change, where the UTC gap is not 168 hours', () => {
    // 18:30 New York on 3 and 10 March 2026: EST then EDT, 167 hours apart.
    const w = weeklyTitles(
      [ev('Project Night', '2026-03-03T23:30:00Z'), ev('Project Night', '2026-03-10T22:30:00Z')],
      NY
    )
    expect(w.get('project night')).toBe('Tuesday')
  })

  it('never calls an all-day event weekly', () => {
    const allDay = (d: string) => ev('Shop closed', `${d}T05:00:00Z`, undefined, true)
    expect(weeklyTitles([allDay('2026-12-29'), allDay('2027-01-05')], NY).size).toBe(0)
  })
})
