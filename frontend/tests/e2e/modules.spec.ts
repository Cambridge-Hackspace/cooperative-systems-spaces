// A module switched off is gone, not hidden (#306).
//
// The visitors module, both ways, in a real browser: on, the admin dashboard
// has its card and its pages open, by the card and by a deep link; off, the
// card is absent and the same deep link reaches the not-found page, because
// the router never learned the route. The switch is the fake's config, set
// before each page load, since the app reads its modules once, on boot.
//
// What this does not prove: anything about the server's own gate on the
// visitors API. That is the stack battery's visitors stage.

import { expect, test } from '@playwright/test'

import { requests, reset, setModules, signIn } from './fake'

test.beforeEach(async ({ request }) => {
  await reset(request)
})

test.describe('the visitors module', () => {
  test('on: the dashboard has its card, and its page opens by the card and by link', async ({
    page,
    request,
  }) => {
    await setModules(request, { visitors: true })
    await signIn(page, 'ada')

    await page.goto('/admin')
    const card = page.locator('[data-test="visitors-card"]')
    await expect(card).toBeVisible()
    await card.getByRole('link', { name: 'Visitor documents' }).click()
    await expect(page).toHaveURL(/\/admin\/visitors$/)
    await expect(page.getByRole('heading', { name: 'Visitor documents' })).toBeVisible()

    await page.goto('/admin/visitors')
    await expect(page.getByRole('heading', { name: 'Visitor documents' })).toBeVisible()
    await expect(page.getByRole('heading', { name: 'Page Not Found' })).toHaveCount(0)
  })

  test('off: no card, and the same link reaches not-found', async ({ page, request }) => {
    await setModules(request, { visitors: false })
    await signIn(page, 'ada')

    await page.goto('/admin')
    // The dashboard itself rendered -- so the card's absence is the module's,
    // not a page that never drew.
    await expect(page.getByRole('heading', { level: 1 }).first()).toBeVisible()
    await expect(page.locator('[data-test="visitors-card"]')).toHaveCount(0)

    await page.goto('/admin/visitors')
    await expect(page.getByRole('heading', { name: 'Page Not Found' })).toBeVisible()
    await expect(page.getByRole('heading', { name: 'Visitor documents' })).toHaveCount(0)
  })
})

test('a page load asks for the public config once, for the router and the shell both', async ({
  page,
  request,
}) => {
  // The router waits on the config to install the modules, and the shell
  // waits on it to draw; both share one request (#306). Two would mean
  // the first load stopped being shared.
  await setModules(request, { visitors: true })
  await page.goto('/')
  await expect(page.locator('nav').first()).toBeVisible()
  await page.waitForLoadState('networkidle')
  const configs = (await requests(request)).filter((r) => r.path === '/config/public')
  expect(configs).toHaveLength(1)
})
