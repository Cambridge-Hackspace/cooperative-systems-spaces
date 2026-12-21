// Tier 10: issue #274's "done when", walked in a real browser against the real
// stack: an admin creates a plan, puts a member on it, gives that member a
// reduced rate with a reason, and sees all three reflected -- without leaving
// the browser.
//
// The component tier proves each screen sends what it should, and the e2e
// stripe stage proves the API does what it is sent. Neither proves the screens
// reach the real API in the real order with the real response shapes; this
// does, and only this.
//
// WHAT THIS DOES NOT PROVE. That the reduced rate is what gets charged: no
// money moves here. The e2e stripe stage's overrides section carries that.

import { expect, test, type Page } from '@playwright/test'

const ADMIN_EMAIL = 'admin@e2e.invalid'
const PASSWORD = 'e2e-password-1234'
const OVERLAY = '.fixed.inset-0'

test.describe.configure({ mode: 'serial' })

async function signInAsAdmin(page: Page, tag: string) {
  // Allowed to fail: on a full battery an earlier stage owns the address, and
  // every account the suite creates shares the password.
  await page.request.post('/api/auth/register', {
    data: {
      username: `admin_${tag}`,
      email: ADMIN_EMAIL,
      password: PASSWORD,
      full_name: 'Membership Admin',
    },
    failOnStatusCode: false,
  })
  await page.goto('/login')
  await page
    .getByLabel(/username|email/i)
    .first()
    .fill(ADMIN_EMAIL)
  await page
    .getByLabel(/password/i)
    .first()
    .fill(PASSWORD)
  await page
    .getByRole('button', { name: /sign in|log ?in/i })
    .first()
    .click()
  await page.waitForURL((url) => !url.pathname.startsWith('/login'), { timeout: 20_000 })
}

test('an admin creates a plan, moves a member onto it and reduces their rate', async ({
  page,
}, testInfo) => {
  // Unique per run and per project: both projects share one database.
  const tag = `mem${Date.now().toString(36)}${testInfo.project.name}`
  const planName = `Reduced ${tag}`
  const memberName = `${tag}_member`

  const serverErrors: string[] = []
  page.on('response', (res) => {
    if (res.status() >= 500) serverErrors.push(`${res.status()} ${res.url()}`)
  })

  const registered = await page.request.post('/api/auth/register', {
    data: {
      username: memberName,
      email: `${memberName}@e2e.invalid`,
      password: PASSWORD,
      full_name: `Live member ${tag}`,
    },
  })
  expect(registered.status(), 'registering the member').toBeLessThan(300)

  await signInAsAdmin(page, tag)

  // 1. Create a plan.
  await page.goto('/admin/membership')
  await expect(page.locator(OVERLAY)).toHaveCount(0, { timeout: 20_000 })
  const plans = page.getByTestId('membership-plans')
  await plans.locator('.new-plan').click()
  await plans.locator('.plan-name').fill(planName)
  await plans.locator('.plan-amount').fill('6.00')
  await plans.locator('.save-plan').click()
  const row = plans.locator('tr', { hasText: planName })
  await expect(row, 'the new plan is listed').toHaveCount(1)
  await expect(row.locator('.plan-dues')).toHaveText('6.00 a month')
  // Precondition for the last step: nobody is on it yet.
  await expect(row.locator('.plan-overridden')).toHaveText('0')

  // 2. Put the member on it, from their row in the roster.
  await page.goto('/admin/roster')
  await expect(page.locator(OVERLAY)).toHaveCount(0, { timeout: 20_000 })
  // Found by their row, not through the search box: the roster's search does
  // not filter (it refetches everyone), which this spec is not the place to
  // paper over or to depend on.
  const memberRow = page.locator('tr', { hasText: memberName })
  await expect(memberRow, 'the member has one row in the roster').toHaveCount(1, {
    timeout: 20_000,
  })

  // A page wider than the viewport is zoomed out by a phone browser, and under
  // that a tap does not land where the element is drawn. This page was 901px
  // wide in a 412px viewport (the duplicates table had no scroll box of its
  // own) and the walk could not get past here on the mobile project. Asserted,
  // so the next unwrapped table says what overflowed rather than failing as a
  // tap that never lands.
  const overflow = await page.evaluate(() => {
    const vw = document.documentElement.clientWidth
    const wide = [...document.querySelectorAll('body *')]
      .map((el) => ({ el, r: el.getBoundingClientRect() }))
      .filter(({ el, r }) => r.right > vw + 1 && !el.closest('.overflow-x-auto'))
      .slice(0, 6)
      .map(
        ({ el, r }) => `${el.tagName.toLowerCase()}.${el.className} right=${Math.round(r.right)}`
      )
    return { vw, sw: document.documentElement.scrollWidth, wide }
  })
  expect(
    overflow.sw,
    `the roster page is wider than the viewport; overflowing: ${overflow.wide.join(', ')}`
  ).toBeLessThanOrEqual(overflow.vw + 1)

  await memberRow.locator('[data-manage-membership]').click()
  const modal = page.getByRole('dialog')
  await expect(modal.locator('.member-owes')).toHaveText('10.00')
  await modal.locator('.member-plan').selectOption({ label: `${planName} (6.00)` })
  await modal.locator('.save-member-plan').click()
  await expect(modal.locator('.member-owes'), 'they now owe the plan dues').toHaveText('6.00')

  // 3. A reduced rate needs its reason, and then shows against the plan's.
  await modal.locator('.override-amount').fill('3.00')
  await expect(modal.locator('.save-override')).toBeDisabled()
  await modal.locator('.override-reason').fill(`hardship ${tag}`)
  await modal.locator('.save-override').click()
  await expect(modal.locator('.member-owes')).toContainText('3.00')
  await expect(modal.locator('.member-owes')).toContainText('plan: 6.00')
  await expect(modal.getByTestId('override-in-force')).toContainText(`hardship ${tag}`)
  await modal.locator('.close-member-membership').click()

  // And the plan's own row reflects it: one member on an override.
  await page.goto('/admin/membership')
  const after = page.getByTestId('membership-plans').locator('tr', { hasText: planName })
  await expect(after.locator('.plan-overridden')).toHaveText('1')

  // Reopened, the member's page still says all three: plan, rate, reason.
  await page.goto('/admin/roster')
  const rowAgain = page.locator('tr', { hasText: memberName })
  await expect(rowAgain).toHaveCount(1, { timeout: 20_000 })
  await rowAgain.locator('[data-manage-membership]').click()
  const again = page.getByRole('dialog')
  await expect(again.locator('.member-plan option:checked')).toHaveText(`${planName} (6.00)`)
  await expect(again.locator('.member-owes')).toContainText('3.00')
  await expect(again.getByTestId('override-in-force')).toContainText(`hardship ${tag}`)

  expect(serverErrors, 'the browser received a 5xx from the real server').toEqual([])
})
