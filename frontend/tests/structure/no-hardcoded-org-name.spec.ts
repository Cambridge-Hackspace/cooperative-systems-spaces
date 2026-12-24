import { readFileSync, readdirSync } from 'node:fs'
import { join } from 'node:path'
import { describe, expect, it } from 'vitest'

/**
 * Who the space is lives in data, never in the bundle (#304).
 *
 * The name is `site.site_name` (the config store's `siteName()`); contact
 * details and links are `[branding]`; the logo is `theme.logo_url` or the
 * site-pages repository's `images/logo.png`; every page of the space's own
 * wording (home, about, contact, directions, events, terms, privacy,
 * non-profit) is a page in the site-pages repository, rendered by BrandPage.
 *
 * So no trace of any one space may be in the frontend: not its name, not its
 * domain or social handles, not its town or address, and not its photos.
 *
 * Before #304 this check looked only for the exact display name and let URLs,
 * email addresses and the lowercase "hackspace" through, because the pages
 * still carried them. They no longer do, so the needles below are the space's
 * identifying words in any case and any position: in a URL, an email, a file
 * name or a sentence.
 *
 * Scanned: everything under src/ (code, styles, templates), index.html, and
 * public/ -- file *names* everywhere in it, and the text of its text files.
 * `public/firmware` is scanned too: a reader's firmware has no business
 * carrying a space's name either.
 *
 * `process.cwd()` is the frontend directory under vitest, as in the sibling
 * audit-event-types.spec.ts.
 */
const FRONTEND_ROOT = process.cwd()

/** One space's identifying words. Matched case-insensitively. */
const NEEDLES = [
  'cambridge',
  'hackspace',
  'hackcambridge',
  'somerville',
  '440r',
  'union square',
  'market basket',
  'marketbasket',
]

const TEXT_EXTENSIONS = [
  '.vue',
  '.ts',
  '.js',
  '.mjs',
  '.css',
  '.html',
  '.json',
  '.svg',
  '.txt',
  '.md',
]

/** The needles a piece of text contains. The one matcher both tests use. */
function brandWordsIn(text: string): string[] {
  const lower = text.toLowerCase()
  return NEEDLES.filter((n) => lower.includes(n))
}

function walk(dir: string): string[] {
  const out: string[] = []
  for (const entry of readdirSync(dir, { withFileTypes: true })) {
    const full = join(dir, entry.name)
    if (entry.isDirectory()) out.push(...walk(full))
    else out.push(full)
  }
  return out
}

const rel = (f: string) => f.slice(FRONTEND_ROOT.length + 1)

describe('no trace of one space is built into the frontend', () => {
  it('no source file, page shell or public file names or mentions the space', () => {
    const src = walk(join(FRONTEND_ROOT, 'src'))
    const pub = walk(join(FRONTEND_ROOT, 'public'))
    const files = [...src, ...pub, join(FRONTEND_ROOT, 'index.html')]

    // Anti-vacuity: a walk that found nothing would pass while checking nothing.
    expect(src.length, 'no source files scanned; the walk is broken').toBeGreaterThan(50)

    const offenders: string[] = []
    for (const f of files) {
      const nameHits = brandWordsIn(rel(f))
      const textHits = TEXT_EXTENSIONS.some((e) => f.endsWith(e))
        ? brandWordsIn(readFileSync(f, 'utf8'))
        : []
      const hits = [...new Set([...nameHits, ...textHits])]
      if (hits.length) offenders.push(`${rel(f)}: ${hits.join(', ')}`)
    }
    expect(
      offenders,
      "these files carry one space's identity. Use siteName(), [branding], the " +
        'logo setting or a page in the site-pages repository (BrandPage) instead.'
    ).toEqual([])
  })

  it('the matcher catches each needle wherever a regression would put it (oracle self-test)', () => {
    // The shapes the pre-#304 pages actually had, one per needle, in the case
    // they were written in. A matcher that missed any of these would let that
    // page's regression through.
    const brokenWorld: Record<string, string> = {
      cambridge: '<h2>Welcome to Cambridge Hackspace</h2>',
      hackspace: '<a href="mailto:info@cambridgehackspace.com">',
      hackcambridge: '<a href="https://www.instagram.com/hackcambridge/">',
      somerville: 'a makerspace in the center of Somerville, MA',
      '440r': '<img src="/images/440r_door.jpg">',
      'union square': 'We are located in Union Square',
      'market basket': 'next to Market Basket',
      marketbasket: 'images/marketbasket.jpg',
    }
    for (const needle of NEEDLES) {
      expect(brokenWorld[needle], `no broken example for "${needle}"`).toBeDefined()
      expect(brandWordsIn(brokenWorld[needle] ?? ''), `missed "${needle}"`).toContain(needle)
    }
    expect(brandWordsIn('<h2>Welcome to {{ siteName }}</h2>')).toEqual([])
  })
})
