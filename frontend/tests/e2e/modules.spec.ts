// A module switched off is gone, not hidden (#306).
//
// Each module, both ways, in a real browser: on, the admin dashboard
// has its card and its pages open, by the card and by a deep link; off, the
// card is absent and the same deep link reaches the not-found page, because
// the router never learned the route. The switch is the fake's config, set
// before each page load, since the app reads its modules once, on boot.
//
// What this does not prove: anything about the server's own gate on a
// module's API. That is each module's stage in the stack battery.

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

// The three admin-only modules, both ways. Their pages need APIs the fake
// does not serve, so the page's own heading is the proof the route resolved;
// what the page then shows is its own component spec's business.
const ADMIN_MODULES = [
  {
    key: 'groupsio',
    card: 'groupsio-card',
    link: 'Manage Mailing List',
    path: '/admin/groupsio',
    heading: 'Groups.io Mailing List',
  },
  {
    key: 'membership',
    card: 'membership-card',
    link: 'Manage Membership',
    path: '/admin/membership',
    heading: 'Membership Billing',
  },
  {
    key: 'tool_billing',
    card: 'tool-billing-card',
    link: 'Manage Tool Billing',
    path: '/admin/tool-billing',
    heading: 'Tool Billing',
  },
] as const

for (const m of ADMIN_MODULES) {
  test.describe(`the ${m.key} module`, () => {
    test('on: its card leads to its page, which also opens by link', async ({ page, request }) => {
      await setModules(request, { [m.key]: true })
      await signIn(page, 'ada')

      await page.goto('/admin')
      const card = page.locator(`[data-test="${m.card}"]`)
      await expect(card).toBeVisible()
      await card.getByRole('link', { name: m.link }).click()
      await expect(page).toHaveURL(new RegExp(`${m.path}$`))
      await expect(page.getByRole('heading', { level: 1, name: m.heading })).toBeVisible()

      await page.goto(m.path)
      await expect(page.getByRole('heading', { level: 1, name: m.heading })).toBeVisible()
      await expect(page.getByRole('heading', { name: 'Page Not Found' })).toHaveCount(0)
    })

    test('off: no card, and its link reaches not-found', async ({ page, request }) => {
      // Every other module on, so the dashboard has module cards and this
      // one's absence is its own switch.
      const others = Object.fromEntries(
        ADMIN_MODULES.filter((o) => o.key !== m.key).map((o) => [o.key, true])
      )
      await setModules(request, { ...others, visitors: true, [m.key]: false })
      await signIn(page, 'ada')

      await page.goto('/admin')
      await expect(page.locator('[data-test="visitors-card"]')).toBeVisible()
      await expect(page.locator(`[data-test="${m.card}"]`)).toHaveCount(0)

      await page.goto(m.path)
      await expect(page.getByRole('heading', { name: 'Page Not Found' })).toBeVisible()
      await expect(page.getByRole('heading', { level: 1, name: m.heading })).toHaveCount(0)
    })
  })
}

test.describe('the calendar module', () => {
  // Signed out: the calendar is public, and its entry is everyone's.
  test('on: Events is in the navigation and opens, and the home page lists what is coming', async ({
    page,
    request,
  }) => {
    await setModules(request, { calendar: true })
    await page.goto('/')
    await expect(page.getByRole('heading', { name: 'Coming up' })).toBeVisible()
    await page.locator('footer').getByRole('link', { name: 'Events' }).click()
    await expect(page).toHaveURL(/\/events$/)
    await expect(page.getByRole('heading', { level: 1, name: 'Events' })).toBeVisible()
  })

  test('off: no Events anywhere, no events on the home page, and its link reaches not-found', async ({
    page,
    request,
  }) => {
    await setModules(request, { calendar: false })
    await page.goto('/')
    // The page and its footer drew -- About is there -- so the absences are
    // the module's.
    await expect(page.locator('footer').getByRole('link', { name: 'About' })).toBeVisible()
    await expect(page.getByRole('link', { name: 'Events', exact: true })).toHaveCount(0)
    await expect(page.getByRole('heading', { name: 'Coming up' })).toHaveCount(0)

    await page.goto('/events')
    await expect(page.getByRole('heading', { name: 'Page Not Found' })).toBeVisible()
  })
})

test.describe('the wiki module', () => {
  // Two different "not found"s here, told apart by level: the router's own
  // page (an h1, NotFoundView) when no route matches, and the wiki viewer's
  // answer for a page its repository lacks (an h2, PageViewer). The fake
  // serves no wiki pages, so with the wiki on the second is what proves the
  // route resolved to the wiki. What a real wiki page shows is the pages
  // driver's, against the stack's repository.
  test('on: Wiki is in the navigation and its pages are routes', async ({ page, request }) => {
    await setModules(request, { wiki: true })
    await page.goto('/')
    await expect(page.locator('nav a[href="/wiki"]').first()).toBeAttached()
    await page.goto('/wiki/Home')
    await expect(page.getByRole('heading', { level: 2, name: 'Page Not Found' })).toBeVisible()
    await expect(page.getByRole('heading', { level: 1, name: 'Page Not Found' })).toHaveCount(0)
  })

  test('off: no Wiki in the navigation, and its pages reach not-found', async ({
    page,
    request,
  }) => {
    await setModules(request, { wiki: false })
    await page.goto('/')
    await expect(page.locator('footer').getByRole('link', { name: 'About' })).toBeVisible()
    await expect(page.locator('a[href="/wiki"]')).toHaveCount(0)
    await page.goto('/wiki/Home')
    await expect(page.getByRole('heading', { level: 1, name: 'Page Not Found' })).toBeVisible()
  })
})

test.describe('the cmi5 module', () => {
  // On is cmi5-player.spec, which switches it on and takes a module to
  // completion. This is the other way: an admin, so both of its entries
  // would show if anything did.
  test('off: no My Modules or Training Modules, and both pages reach not-found', async ({
    page,
    request,
  }) => {
    await setModules(request, { cmi5: false })
    await signIn(page, 'ada')
    await page.goto('/')
    await expect(page.locator('a[href="/admin/roster"]').first()).toBeAttached()
    await expect(page.locator('a[href="/modules"]')).toHaveCount(0)
    await expect(page.locator('a[href="/admin/cmi5"]')).toHaveCount(0)
    for (const path of ['/modules', '/admin/cmi5']) {
      await page.goto(path)
      await expect(page.getByRole('heading', { level: 1, name: 'Page Not Found' })).toBeVisible()
    }
  })
})

test.describe("the member's own profile", () => {
  // One module's profile card both ways, in the real bundle: the card is
  // loaded on demand, and this is where that load is seen to work. Which
  // module gets which card, and where, is ProfileView-modules.spec.
  test('has the visitor pass when visitors is on, and not when it is off', async ({
    page,
    request,
  }) => {
    await setModules(request, { visitors: true })
    await signIn(page, 'ada')
    await page.goto('/profile/me')
    await expect(page.getByRole('heading', { name: 'Your visitor pass' })).toBeVisible()

    await setModules(request, { visitors: false })
    await page.goto('/profile/me')
    // The profile drew -- its password link is there -- so the pass's
    // absence is the module's.
    await expect(page.locator('a[href="/profile/password"]')).toBeVisible()
    await expect(page.getByRole('heading', { name: 'Your visitor pass' })).toHaveCount(0)
  })
})

test("the fake's module switch refuses a key it does not know", async ({ request }) => {
  // The apparatus's own check: a misspelt module would otherwise switch
  // nothing, and an 'off' test would pass against a module that was never on.
  const res = await request.post('/__fake/modules', { data: { visitor: true } })
  expect(res.status()).toBe(400)
  const good = await request.post('/__fake/modules', { data: { tool_billing: true } })
  expect(good.ok()).toBe(true)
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
