// Tier: the visitor kiosk's documents (#256), against a real stack.
//
// What a visitor agrees to must be provable later, exactly. So this proves,
// against real Postgres:
//
//   * a document is made with its first version, and each change of wording
//     is a new version, numbered on, while every earlier version stays as it
//     was published -- title, HTML and digest;
//   * the digest is the published scheme, recomputed here from what the API
//     returned (an oracle apart from the server's code);
//   * the public read serves the current version of each document that is not
//     retired, and nothing an admin wrote that a visitor is not shown;
//   * republishing the same wording is refused, as is a name already taken,
//     and a bad name, title, kind or agreement period;
//   * raw HTML in a document never reaches what the kiosk shows;
//   * writing documents needs visitor_documents.manage;
//   * deleting the admin who wrote a version leaves the version, unchanged,
//     with no author: the database's immutability trigger lets created_by
//     alone change, and this is the one path that changes it.
//
// What this does not prove: that the trigger refuses an edit to a version's
// text. Nothing in the application edits one, and this tier never writes SQL
// (e2e/lint.sh). That the trigger exists is asserted by run.sh's stage from
// the catalog; that it guards every column but created_by, by
// checks/tests/visitor_document_versions_are_immutable.rs.

import { createHash } from 'node:crypto'
import { main, ok, assertEq, GET, POST, PATCH, PUT, DELETE, account, adminAccount, RUN_TAG } from './lib.mjs'

const tag = String(RUN_TAG).toLowerCase().replace(/[^a-z0-9]/g, '')
const WAIVER = `waiver-${tag}`
const CONSENT = `consent-${tag}`

/** The digest scheme, written out apart from server/src/visitor_documents.rs. */
function digest(title, html) {
  const t = Buffer.from(title, 'utf8')
  const h = Buffer.from(html, 'utf8')
  const len = (b) => {
    const out = Buffer.alloc(8)
    out.writeBigUInt64BE(BigInt(b.length))
    return out
  }
  return createHash('sha256')
    .update(Buffer.concat([Buffer.from('css-visitor-document-v1\0', 'utf8'), len(t), t, len(h), h]))
    .digest('hex')
}

const publicDocs = async () => {
  const res = await GET('/api/public/visitor-documents')
  assertEq('visitors/public-read', 200, res.status, res.text.slice(0, 200))
  return res.json?.data ?? []
}

main(async () => {
  const admin = await adminAccount('visitors')
  const member = await account('visitors-member')
  const as = (who) => ({ token: who.token })

  // --- who may write them -----------------------------------------------
  const refused = await GET('/api/admin/visitors/documents', as(member))
  assertEq('visitors/member-cannot-list', 403, refused.status, refused.text.slice(0, 200))
  const refusedMake = await POST('/api/admin/visitors/documents', {
    ...as(member),
    body: { slug: `nope-${tag}`, title: 'No', kind: 'required', body: 'No.' },
  })
  assertEq('visitors/member-cannot-create', 403, refusedMake.status, refusedMake.text.slice(0, 200))

  // --- what will not do ---------------------------------------------------
  const bad = async (name, body) => {
    const res = await POST('/api/admin/visitors/documents', { ...as(admin), body })
    assertEq(`visitors/refuses-${name}`, 400, res.status, res.text.slice(0, 200))
  }
  const good = { slug: `x-${tag}`, title: 'A title', kind: 'required', body: 'Some text.' }
  await bad('bad-slug', { ...good, slug: 'Not A Slug' })
  await bad('empty-title', { ...good, title: '   ' })
  await bad('bad-kind', { ...good, kind: 'maybe' })
  await bad('empty-body', { ...good, body: ' \n' })
  await bad('zero-days', { ...good, agreement_days: 0 })

  // --- made, with its first version --------------------------------------
  const body1 = '# Liability waiver\n\nYou use the space at your own risk.\n\n<script>alert(1)</script>'
  const made = await POST('/api/admin/visitors/documents', {
    ...as(admin),
    body: { slug: WAIVER, title: ' Liability waiver ', kind: 'required', body: body1, position: 20, agreement_days: 365 },
  })
  assertEq('visitors/created', 201, made.status, made.text.slice(0, 300))
  const doc = made.json?.data
  const v1 = doc?.current
  assertEq('visitors/first-version-is-1', 1, v1?.version)
  assertEq('visitors/title-trimmed', 'Liability waiver', v1?.title)
  ok('visitors/rendered', v1?.html?.includes('<h1>Liability waiver</h1>'), v1?.html)
  ok('visitors/raw-html-not-passed-through', !v1?.html?.includes('<script'), v1?.html)
  assertEq('visitors/digest-is-the-published-scheme', digest(v1?.title ?? '', v1?.html ?? ''), v1?.sha256)

  const again = await POST('/api/admin/visitors/documents', { ...as(admin), body: { ...good, slug: WAIVER } })
  assertEq('visitors/name-taken-is-409', 409, again.status, again.text.slice(0, 200))

  // --- the public read ----------------------------------------------------
  let shown = (await publicDocs()).find((d) => d.slug === WAIVER)
  ok('visitors/public-shows-it', !!shown, 'not listed')
  assertEq('visitors/public-version', v1?.id, shown?.version_id)
  assertEq('visitors/public-sha', v1?.sha256, shown?.sha256)
  assertEq('visitors/public-html', v1?.html, shown?.html)
  assertEq('visitors/public-agreement-days', 365, shown?.agreement_days)
  ok('visitors/public-has-no-markdown', shown && !('body_markdown' in shown), JSON.stringify(shown))

  // --- new wording, new version; the old one as it was --------------------
  const same = await POST(`/api/admin/visitors/documents/${doc?.id}/versions`, {
    ...as(admin),
    body: { title: 'Liability waiver', kind: 'required', body: body1 },
  })
  assertEq('visitors/same-wording-refused', 400, same.status, same.text.slice(0, 200))

  const body2 = '# Liability waiver\n\nYou use the space at your own risk, and follow the posted rules.'
  const pub = await POST(`/api/admin/visitors/documents/${doc?.id}/versions`, {
    ...as(admin),
    body: { title: 'Liability waiver', kind: 'required', body: body2 },
  })
  assertEq('visitors/published', 201, pub.status, pub.text.slice(0, 300))
  const v2 = pub.json?.data
  assertEq('visitors/second-version-is-2', 2, v2?.version)
  assertEq('visitors/second-digest', digest(v2?.title ?? '', v2?.html ?? ''), v2?.sha256)

  shown = (await publicDocs()).find((d) => d.slug === WAIVER)
  assertEq('visitors/public-shows-the-new-version', v2?.id, shown?.version_id)

  const hist = await GET(`/api/admin/visitors/documents/${doc?.id}/versions`, as(admin))
  assertEq('visitors/history', 200, hist.status)
  const versions = hist.json?.data ?? []
  assertEq('visitors/history-newest-first', '2,1', versions.map((v) => v.version).join(','))
  const old = versions.find((v) => v.version === 1)
  ok(
    'visitors/first-version-unchanged',
    old && old.id === v1.id && old.title === v1.title && old.html === v1.html && old.sha256 === v1.sha256 && old.body_markdown === body1,
    JSON.stringify(old),
  )

  // --- the preview is what the kiosk will show ------------------------------
  const pre = await POST('/api/admin/visitors/documents/preview', { ...as(admin), body: { body: body2 } })
  assertEq('visitors/preview', 200, pre.status, pre.text.slice(0, 200))
  assertEq('visitors/preview-matches-published', v2?.html, pre.json?.data?.html)

  // --- the agreement period, and retiring ---------------------------------
  const zero = await PATCH(`/api/admin/visitors/documents/${doc?.id}`, { ...as(admin), body: { agreement_days: 0 } })
  assertEq('visitors/patch-zero-days-refused', 400, zero.status, zero.text.slice(0, 200))
  const forever = await PATCH(`/api/admin/visitors/documents/${doc?.id}`, { ...as(admin), body: { agreement_days: null } })
  assertEq('visitors/patch-until-changed', 200, forever.status, forever.text.slice(0, 200))
  assertEq('visitors/patch-cleared-days', null, forever.json?.data?.agreement_days)

  const retired = await PATCH(`/api/admin/visitors/documents/${doc?.id}`, { ...as(admin), body: { retired: true } })
  assertEq('visitors/retired', 200, retired.status, retired.text.slice(0, 200))
  ok('visitors/retired-hidden', !(await publicDocs()).some((d) => d.slug === WAIVER), 'a retired document is still shown')
  const listed = await GET('/api/admin/visitors/documents', as(admin))
  ok(
    'visitors/retired-still-listed-for-admins',
    (listed.json?.data ?? []).some((d) => d.slug === WAIVER && d.retired_at),
    JSON.stringify(listed.json?.data),
  )
  await PATCH(`/api/admin/visitors/documents/${doc?.id}`, { ...as(admin), body: { retired: false } })
  ok('visitors/unretired-shown', (await publicDocs()).some((d) => d.slug === WAIVER), 'not shown again')

  // --- deleting a version's author ----------------------------------------
  const author = await account('visitors-author')
  const promoted = await PUT(`/api/admin/users/${author.user.id}/role`, { ...as(admin), body: { role: 'admin' } })
  assertEq('visitors/author-is-admin', 200, promoted.status, promoted.text.slice(0, 200))
  const made2 = await POST('/api/admin/visitors/documents', {
    ...as(author),
    body: { slug: CONSENT, title: 'Image consent', kind: 'choice', body: 'May we take pictures of you?' },
  })
  assertEq('visitors/author-created', 201, made2.status, made2.text.slice(0, 300))
  const c1 = made2.json?.data?.current
  assertEq('visitors/author-recorded', author.user.id, c1?.created_by)
  const gone = await DELETE(`/api/users/${author.user.id}`, as(admin))
  ok('visitors/author-deleted', gone.status < 300, `${gone.status}: ${gone.text.slice(0, 300)}`)
  const after = await GET(`/api/admin/visitors/documents/${made2.json?.data?.id}/versions`, as(admin))
  const c1after = (after.json?.data ?? [])[0]
  assertEq('visitors/author-cleared', null, c1after?.created_by)
  ok(
    'visitors/authorless-version-unchanged',
    c1after && c1after.id === c1.id && c1after.html === c1.html && c1after.sha256 === c1.sha256,
    JSON.stringify(c1after),
  )

  // --- audited --------------------------------------------------------------
  const audit = await GET('/api/admin/audit-logs?event_type=visitor_document_published&per_page=100', as(admin))
  ok(
    'visitors/publish-audited',
    (audit.json?.data ?? []).some((r) => r.event_data?.document_id === doc?.id && r.event_data?.version === 2),
    JSON.stringify(audit.json?.data?.slice?.(0, 3)),
  )
})
