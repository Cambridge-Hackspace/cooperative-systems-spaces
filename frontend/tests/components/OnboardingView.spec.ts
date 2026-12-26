// The member's onboarding page (#298): the space's course, what is done, and
// where to sign. A step counts as done exactly as the server counts it --
// completed and not expired (models::course_state) -- so the page never says
// "done" while the doors stay shut.

import { beforeEach, describe, expect, it, vi } from 'vitest'
import { flushPromises, mount } from '@vue/test-utils'

const getSpaceCourseOverview = vi.hoisted(() => vi.fn())
vi.mock('@/utils/api', () => ({ trainingApi: { getSpaceCourseOverview } }))

import OnboardingView from '@/views/OnboardingView.vue'

const step = (id: string, kind: 'standard' | 'signature', name = id) => ({
  id,
  kind,
  step_name: name,
  description: '',
  tool_id: null,
  course: 'space',
})
const progress = (status: string, expires_at?: string) => ({ status, expires_at })
const DAY = 86_400_000

async function page(data: unknown, success = true) {
  getSpaceCourseOverview.mockResolvedValue(
    success ? { success: true, data } : { success: false, error: 'the course is unavailable' }
  )
  const w = mount(OnboardingView, {
    global: { stubs: { RouterLink: { props: ['to'], template: '<a :href="to"><slot /></a>' } } },
  })
  await flushPromises()
  return w
}

const row = (w: Awaited<ReturnType<typeof page>>, id: string) =>
  w.find(`[data-test="onboarding-step-${id}"]`)

beforeEach(() => getSpaceCourseOverview.mockReset())

describe('OnboardingView', () => {
  it('leads to the signing page for a signing step not yet done', async () => {
    const w = await page({
      state: 'incomplete',
      steps: [{ step: step('w', 'signature', 'Sign the waiver'), prerequisites: [] }],
    })
    expect(row(w, 'w').attributes('data-done')).toBe('no')
    expect(row(w, 'w').find('a').attributes('href')).toBe('/sign/w')
    expect(w.find('[data-test="onboarding-complete"]').exists()).toBe(false)
  })

  it('says a step staff sign off is theirs, with no link to follow', async () => {
    const w = await page({
      state: 'incomplete',
      steps: [{ step: step('t', 'standard', 'Tour'), prerequisites: [] }],
    })
    expect(row(w, 't').find('a').exists()).toBe(false)
    expect(row(w, 't').text()).toContain('staff signs this one off')
  })

  it('counts a step done only when completed and not expired', async () => {
    const future = new Date(Date.now() + DAY).toISOString()
    const past = new Date(Date.now() - DAY).toISOString()
    const w = await page({
      state: 'incomplete',
      steps: [
        { step: step('a', 'standard'), user_progress: progress('completed'), prerequisites: [] },
        {
          step: step('b', 'standard'),
          user_progress: progress('completed', future),
          prerequisites: [],
        },
        {
          step: step('c', 'signature'),
          user_progress: progress('completed', past),
          prerequisites: [],
        },
        { step: step('d', 'standard'), user_progress: progress('in_progress'), prerequisites: [] },
        { step: step('e', 'signature'), user_progress: progress('expired'), prerequisites: [] },
      ],
    })
    expect(['a', 'b', 'c', 'd', 'e'].map((id) => row(w, id).attributes('data-done'))).toEqual([
      'yes',
      'yes',
      'no',
      'no',
      'no',
    ])
    // An expired signature asks to be signed again.
    expect(row(w, 'c').find('a').attributes('href')).toBe('/sign/c')
  })

  it('says so when onboarding is finished', async () => {
    const w = await page({
      state: 'complete',
      steps: [
        { step: step('w', 'signature'), user_progress: progress('completed'), prerequisites: [] },
      ],
    })
    expect(w.find('[data-test="onboarding-complete"]').text()).toContain('access is active')
  })

  it('says a space with no course has none, and shows a failed load', async () => {
    let w = await page({ state: 'no_course', steps: [] })
    expect(w.find('[data-test="onboarding-none"]').exists()).toBe(true)
    w = await page(null, false)
    expect(w.find('[role="alert"]').text()).toContain('the course is unavailable')
  })
})
