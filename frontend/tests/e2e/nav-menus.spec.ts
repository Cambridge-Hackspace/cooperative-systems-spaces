// The header's menus work, and the logo is not painted over (workshop theme).
//
// Under the workshop theme every child of #app was its own stacking context at
// the same z-index, so the page, coming after the header, sat on top of the
// header's drop-down menus: the Admin submenu and the avatar menu showed
// through the page but every click landed on the page. Playwright's click
// refuses an element another one covers, so a covered menu item fails here by
// name ("intercepts pointer events") rather than by a missing navigation.
//
// The logo is a link to "/", and on the home page it took the active-link
// highlight -- the theme's gold, which is the logo's own yellow.
//
// Run under workshop and under the stock theme, since the stacking bug was the
// workshop theme's and a fix there must not be the only thing holding the
// menus up. What this does not prove: the mobile menu (below the xl
// breakpoint), which has its own spec in NavMenuDismissal.

import { expect, test } from '@playwright/test'

import { reset, setDefaultTheme, signIn } from './fake'

test.use({ viewport: { width: 1440, height: 900 } })

for (const theme of ['workshop', '']) {
  const name = theme || 'the stock theme'

  test.describe(`header menus under ${name}`, () => {
    test.beforeEach(async ({ request }) => {
      await reset(request)
      await setDefaultTheme(request, theme)
    })

    test('an Admin submenu item can be clicked', async ({ page }) => {
      await signIn(page, 'ada')
      await page.goto('/')
      // The desktop bar's Admin menu; the mobile menu has its own, hidden here.
      const bar = page.locator('nav.navbar .navbar-center')
      await bar.locator('summary', { hasText: 'Admin' }).click()
      await bar.getByRole('link', { name: 'Audit Log' }).click()
      await expect(page).toHaveURL(/\/admin\/audit$/)
    })

    test('an avatar menu item can be clicked', async ({ page }) => {
      await signIn(page, 'ada')
      await page.goto('/admin')
      const nav = page.locator('nav.navbar')
      await nav.locator('.navbar-end [role="button"]').click()
      await nav.locator('.navbar-end').getByRole('link', { name: 'Settings' }).click()
      await expect(page).toHaveURL(/\/profile\/me$/)
    })

    test('the logo is not highlighted on the home page', async ({ page }) => {
      await page.goto('/')
      if (theme) await expect(page.locator('html')).toHaveAttribute('data-theme', theme)
      const logo = page.locator('[data-test="nav-logo"]')
      const home = page.locator('nav .navbar-center').getByRole('link', { name: 'Home' })
      // Precondition first: the highlight exists on this page, so its absence
      // from the logo is the logo's and not a page with no highlight at all.
      await expect(home).toHaveClass(/router-link-exact-active/)
      await expect(logo).not.toHaveClass(/router-link-active/)
      const bg = (el: Element) => getComputedStyle(el).backgroundColor
      expect(await logo.evaluate(bg)).not.toBe(await home.evaluate(bg))
    })
  })
}
