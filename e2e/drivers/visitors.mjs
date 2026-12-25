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
// And for part 2, the kiosk and its visits:
//
//   * a kiosk is set up by whoever holds visitor_kiosks.manage, and its
//     display is a device paired with a code and bound in the `kiosk` role;
//   * only that display, on its own device token, reads the kiosk and
//     records visits -- not a device that is not bound, not a member;
//   * a visit must answer every current document, at the version and digest
//     being served, as its kind allows; a kiosk out of date is told so (409);
//   * the name, contact details, the under-18 rule and the signature are
//     checked; the audit record of a visit names nobody.
//
// And for part 3, the security photo:
//
//   * a kiosk takes one only once the document named by [visitors]
//     photo_notice is current -- switching it on before is refused;
//   * a photo comes exactly when the kiosk says it was taken, is a JPEG of a
//     sane size, and a visit whose camera was refused or missing still
//     records, saying so; a kiosk that takes no photos keeps none.
//
// And for part 6, reading the visits:
//
//   * the visits are listed, newest first, to whoever holds visitors.read;
//   * a visit's record shows each document it agreed to, word for word, with
//     its digest checked again against the version it names;
//   * its signature and photo open, byte for byte as the kiosk sent them, to
//     whoever holds visitors.media -- not to visitors.read alone -- and each
//     view is audited, naming who looked.
//
// And for part 4a, a card at the kiosk's reader:
//
//   * only a device bound to the kiosk as its `reader` reports a tap -- not
//     the display -- and a card nobody holds is reported as not known;
//   * the display takes a tap once: a member's first name, and which current
//     documents they need not answer again;
//   * a recognized visit is the member's, answers what is not carried, and
//     records what is carried with the visit it came from;
//   * a kiosk that requires it records the member visited, from their tap.
//
// And for part 4b, signing up, passes and cards:
//
//   * an anonymous visit offers a sign-up link carrying a single-use claim:
//     it pre-fills the sign-up and makes the visit the new account's, once;
//   * a pass is made only for an account whose email is verified, works at
//     the kiosk's camera as a card does at its reader, and stops working when
//     replaced -- printed at the kiosk -- or revoked;
//   * a verified member recognized at the kiosk registers a card by tapping
//     it; a card already held is refused without saying whose.
//
// And for part 7, the name label: a visit prints one through BAM!'s
// print-from-values API -- here a fake BAM! this driver runs, which records
// what it was sent -- with the template, token and values configured; and a
// label BAM! refuses leaves the visit recorded, tells the kiosk to ask a
// member, and is audited without the visitor's name.
//
// run.sh's stage then reads, read-only, that the recorded agreements carry
// the digests of the versions they name, and that the signature is stored
// sealed: the marker inside the drawn PNG is not in the stored bytes.
//
// What this does not prove: that the trigger refuses an edit to a version's
// text. Nothing in the application edits one, and this tier never writes SQL
// (e2e/lint.sh). That the trigger exists is asserted by run.sh's stage from
// the catalog; that it guards every column but created_by, by
// checks/tests/visitor_document_versions_are_immutable.rs.

import { createHash } from 'node:crypto'
import { readdirSync, readFileSync } from 'node:fs'
import http from 'node:http'
import { join } from 'node:path'
import { main, ok, assertEq, GET, POST, PATCH, PUT, DELETE, BASE, PASSWORD, account, adminAccount, boundDevice, login, tokenOf, RUN_TAG } from './lib.mjs'

// The mail sink, as emails.mjs reads it (a copy, kept to what this needs).
const MAILDIR = join(process.env.CSS_STACK_DIR ?? '/stack', 'mail')
function messages() {
  try {
    return readdirSync(MAILDIR)
      .filter((n) => n.endsWith('.eml'))
      .sort()
      .map((n) => ({ name: n, text: readFileSync(join(MAILDIR, n), 'utf8') }))
  } catch {
    return []
  }
}
// Only mail that arrived after `before` (each file's text as it was then): the
// maildir outlives the database across runs on one stack, the sink numbers its
// files from 1 each run (so a name is reused, rewritten), and the run tag is a
// pid -- an older run's message to the same address, its token long spent, can
// sit under the very name this run's message is about to take.
async function verificationTokenFor(addr, before, timeoutMs = 8000) {
  const deadline = Date.now() + timeoutMs
  for (;;) {
    const m = messages()
      .filter((x) => before.get(x.name) !== x.text)
      .map((x) => x.text)
      .filter((t) => t.includes(`X-Sink-Rcpt-To: <${addr}>`) && t.includes('Subject: Confirm your email address'))
      .pop()
    if (m) {
      const text = m.replace(/=\r?\n/g, '').replace(/=([0-9A-Fa-f]{2})/g, (_, h) => String.fromCharCode(parseInt(h, 16)))
      return text.match(/[?&]token=([0-9a-f]+)/)?.[1] ?? null
    }
    if (Date.now() > deadline) return null
    await new Promise((r) => setTimeout(r, 100))
  }
}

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

/** A fake BAM!: records each print request, and refuses one for a name
 *  that asks to be refused. */
function fakeBam() {
  const got = []
  const server = http.createServer((req, res) => {
    let body = ''
    req.on('data', (c) => (body += c))
    req.on('end', () => {
      let json = null
      try {
        json = JSON.parse(body)
      } catch {}
      got.push({ method: req.method, url: req.url, auth: req.headers.authorization, body: json })
      const refuse = String(json?.values?.name ?? '').startsWith('E2E Label Fails')
      res.writeHead(refuse ? 502 : 200, { 'Content-Type': 'application/json' })
      res.end(refuse ? '{"error":"the printer is out of labels"}' : '{"labels":1}')
    })
  })
  return new Promise((resolve) =>
    server.listen(Number(process.env.CSS_BAM_SINK_PORT ?? 4393), '127.0.0.1', () => resolve({ got, close: () => server.close() })),
  )
}

main(async () => {
  const bam = await fakeBam()
  try {
    await visitorsDriver(bam)
  } finally {
    bam.close()
  }
})

async function visitorsDriver(bam) {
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

  // --- part 2: the kiosk -------------------------------------------------------
  const kioskRefused = await POST('/api/admin/visitors/kiosks', { ...as(member), body: { name: 'No' } })
  assertEq('visitors/member-cannot-make-a-kiosk', 403, kioskRefused.status, kioskRefused.text.slice(0, 200))
  const kiosk = await POST('/api/admin/visitors/kiosks', { ...as(admin), body: { name: ` Front door ${tag} ` } })
  assertEq('visitors/kiosk-created', 201, kiosk.status, kiosk.text.slice(0, 200))
  assertEq('visitors/kiosk-name-trimmed', `Front door ${tag}`, kiosk.json?.data?.name)
  const kioskId = kiosk.json?.data?.id

  const display = await boundDevice(admin.token, kioskId, {
    role: 'kiosk',
    name: `visitor-display-${tag}`,
    mac: '02:00:00:00:56:01',
  })
  ok('visitors/display-paired-and-bound', display.registerStatus < 300 && display.bindStatus === 201, display.text)
  const stray = await POST('/api/admin/devices/invite', { ...as(admin), body: { expires_in_hours: 1 } })
  const strayReg = await POST('/api/devices/register', {
    body: {
      device_code: stray.json?.data?.device_code,
      name: `unbound-display-${tag}`,
      capabilities: { roles: ['kiosk'] },
      mac_address: '02:00:00:00:56:02',
      software_version: '0.0.0-e2e',
      platform: 'other',
    },
  })
  const strayToken = strayReg.json?.data?.auth_token ?? strayReg.json?.auth_token

  const noToken = await GET('/api/visitors/kiosk')
  assertEq('visitors/kiosk-needs-a-device', 401, noToken.status)
  const asMember = await GET('/api/visitors/kiosk', as(member))
  assertEq('visitors/kiosk-not-for-members', 401, asMember.status, asMember.text.slice(0, 200))
  const unbound = await GET('/api/visitors/kiosk', { token: strayToken })
  assertEq('visitors/kiosk-not-for-an-unbound-device', 403, unbound.status, unbound.text.slice(0, 200))

  const kv = await GET('/api/visitors/kiosk', { token: display.token })
  assertEq('visitors/kiosk-read', 200, kv.status, kv.text.slice(0, 200))
  const kview = kv.json?.data
  assertEq('visitors/kiosk-is-this-kiosk', kioskId, kview?.kiosk?.id)
  ok('visitors/kiosk-serves-the-current-waiver', (kview?.documents ?? []).some((d) => d.version_id === v2?.id && d.sha256 === v2?.sha256), JSON.stringify(kview?.documents?.map?.((d) => d.slug)))
  assertEq('visitors/kiosk-asks-for-a-phone', 'required', kview?.ask_phone)

  // A drawn signature: a PNG with a marker inside, which run.sh then looks
  // for in the stored bytes. It is there in what was sent -- asserted -- so
  // not finding it stored means it was sealed, not that it was never sent.
  const marker = `e2e-signature-marker-${tag}`
  const png = Buffer.concat([Buffer.from('89504e470d0a1a0a', 'hex'), Buffer.from(`....tEXt${marker}....`)])
  ok('visitors/the-marker-is-in-the-signature', png.includes(Buffer.from(marker)), 'fixture')
  const answersFor = (docs, how = {}) =>
    docs.map((d) => ({
      version_id: d.version_id,
      sha256: d.sha256,
      answer: how[d.slug] ?? (d.kind === 'required' ? 'agreed' : d.kind === 'choice' ? 'yes' : 'shown'),
    }))
  const visitor = `E2E Visitor ${tag}`
  const visit = (body, token = display.token) =>
    POST('/api/visitors/kiosk/visits', {
      token,
      body: {
        name: visitor,
        email: 'visitor@e2e.invalid',
        phone: '+1 555 010 0100',
        minor: false,
        answers: answersFor(kview?.documents ?? []),
        signature: png.toString('base64'),
        ...body,
      },
    })
  const refuse = async (name, status, body, token) => {
    const res = await visit(body, token)
    assertEq(`visitors/visit-refuses-${name}`, status, res.status, res.text.slice(0, 200))
  }
  const docs0 = kview?.documents ?? []
  const required = docs0.find((d) => d.kind === 'required')
  await refuse('an-unbound-device', 403, {}, strayToken)
  await refuse('no-name', 400, { name: '  ' })
  await refuse('no-phone', 400, { phone: '' })
  await refuse('a-bad-email', 400, { email: 'not an email' })
  await refuse('a-required-document-refused', 400, { answers: answersFor(docs0, { [required?.slug]: 'no' }) })
  await refuse('a-document-unanswered', 409, { answers: answersFor(docs0).slice(1) })
  await refuse('a-changed-digest', 409, { answers: answersFor(docs0).map((a, i) => (i === 0 ? { ...a, sha256: 'f'.repeat(64) } : a)) })
  await refuse('a-minor-with-no-guardian', 400, { minor: true })
  await refuse('a-signature-that-is-not-a-png', 400, { signature: Buffer.from('GIF89a').toString('base64') })
  await refuse('a-signature-too-large', 400, { signature: Buffer.concat([png, Buffer.alloc(300 * 1024)]).toString('base64') })

  const recorded = await visit({})
  assertEq('visitors/visit-recorded', 201, recorded.status, recorded.text.slice(0, 300))

  // --- part 7: the name label ---------------------------------------------
  assertEq('visitors/label-printed', 'printed', recorded.json?.data?.label)
  const printed = bam.got.filter((r) => r.body?.values?.name === visitor)
  assertEq('visitors/label-sent-once', 1, printed.length)
  assertEq('visitors/label-to-the-printer', 'POST /api/v1/printers/e2e-printer/print', `${printed[0]?.method} ${printed[0]?.url}`)
  assertEq('visitors/label-with-the-token', 'Bearer e2e-bam-token', printed[0]?.auth)
  assertEq(
    'visitors/label-with-the-template-and-values',
    JSON.stringify({ template_id: 'e2e-badge', values: { first_name: 'E2E', kiosk: `Front door ${tag}`, name: visitor } }),
    JSON.stringify({ template_id: printed[0]?.body?.template_id, values: Object.fromEntries(Object.entries(printed[0]?.body?.values ?? {}).sort()) }),
  )
  const refusedLabel = await visit({ name: `E2E Label Fails ${tag}` })
  assertEq('visitors/a-label-refused-still-records-the-visit', 201, refusedLabel.status, refusedLabel.text.slice(0, 200))
  assertEq('visitors/a-label-refused-says-so', 'failed', refusedLabel.json?.data?.label)
  const labelAudit = await GET('/api/admin/audit-logs?event_type=visit_label_failed&per_page=50', as(admin))
  const labelRow = (labelAudit.json?.data ?? []).find((r) => r.event_data?.visit_id === refusedLabel.json?.data?.visit_id)
  ok('visitors/a-label-refused-is-audited', !!labelRow && String(labelRow.event_data?.problem).includes('502'), JSON.stringify(labelAudit.json?.data?.slice?.(0, 2)))
  ok('visitors/a-label-refused-audit-names-nobody', labelRow && !JSON.stringify(labelRow).includes('E2E Label Fails'), JSON.stringify(labelRow))
  const minorVisit = await visit({ name: `E2E Minor ${tag}`, minor: true, guardian_name: 'E2E Guardian' })
  assertEq('visitors/minor-visit-with-a-guardian', 201, minorVisit.status, minorVisit.text.slice(0, 300))

  // New wording while a visitor is mid-way: their kiosk is out of date.
  const changedWaiver = await POST(`/api/admin/visitors/documents/${doc?.id}/versions`, {
    ...as(admin),
    body: { title: 'Liability waiver', kind: 'required', body: `${body2}\n\nAnd one more line (${tag}).` },
  })
  assertEq('visitors/waiver-changed-mid-visit', 201, changedWaiver.status, changedWaiver.text.slice(0, 200))
  await refuse('a-kiosk-out-of-date', 409, {})

  const visitAudit = await GET('/api/admin/audit-logs?event_type=visit_recorded&per_page=100', as(admin))
  const visitRow = (visitAudit.json?.data ?? []).find((r) => r.event_data?.visit_id === recorded.json?.data?.visit_id)
  ok('visitors/visit-audited', !!visitRow, JSON.stringify(visitAudit.json?.data?.slice?.(0, 2)))
  ok('visitors/visit-audit-names-nobody', visitRow && !JSON.stringify(visitRow).includes(visitor), JSON.stringify(visitRow))

  // --- part 3: the security photo -----------------------------------------
  const early = await PATCH(`/api/admin/visitors/kiosks/${kioskId}`, { ...as(admin), body: { take_photo: true } })
  assertEq('visitors/photo-needs-its-notice', 400, early.status, early.text.slice(0, 200))
  const noPhotoYet = await visit({ photo_status: 'unavailable' })
  assertEq('visitors/no-photo-at-a-kiosk-that-takes-none', 400, noPhotoYet.status, noPhotoYet.text.slice(0, 200))

  const notice = await POST('/api/admin/visitors/documents', {
    ...as(admin),
    body: { slug: 'photo-notice', title: 'Security camera', kind: 'notice', body: 'A photo is taken of everyone who signs in.' },
  })
  assertEq('visitors/photo-notice-written', 201, notice.status, notice.text.slice(0, 200))
  const on = await PATCH(`/api/admin/visitors/kiosks/${kioskId}`, { ...as(admin), body: { take_photo: true } })
  assertEq('visitors/photo-switched-on', 200, on.status, on.text.slice(0, 200))
  const pv = await GET('/api/visitors/kiosk', { token: display.token })
  assertEq('visitors/kiosk-says-it-takes-photos', true, pv.json?.data?.take_photo)
  const docsNow = pv.json?.data?.documents ?? []
  const photoMarker = `e2e-photo-marker-${tag}`
  const jpeg = Buffer.concat([Buffer.from('ffd8ffe0', 'hex'), Buffer.from(`....${photoMarker}....`)])
  ok('visitors/the-marker-is-in-the-photo', jpeg.includes(Buffer.from(photoMarker)), 'fixture')
  const withPhoto = (body) => visit({ answers: answersFor(docsNow), ...body })
  const refusePhoto = async (name, body) => {
    const res = await withPhoto(body)
    assertEq(`visitors/photo-refuses-${name}`, 400, res.status, res.text.slice(0, 200))
  }
  await refusePhoto('no-status', {})
  await refusePhoto('taken-but-not-sent', { photo_status: 'taken' })
  await refusePhoto('sent-but-not-taken', { photo_status: 'denied', photo: jpeg.toString('base64') })
  await refusePhoto('not-a-jpeg', { photo_status: 'taken', photo: png.toString('base64') })
  await refusePhoto('too-large', { photo_status: 'taken', photo: Buffer.concat([jpeg, Buffer.alloc(600 * 1024)]).toString('base64') })
  const photographed = await withPhoto({ name: `E2E Photographed ${tag}`, photo_status: 'taken', photo: jpeg.toString('base64') })
  assertEq('visitors/visit-with-a-photo', 201, photographed.status, photographed.text.slice(0, 300))
  const refusedCamera = await withPhoto({ name: `E2E Camera Refused ${tag}`, photo_status: 'denied' })
  assertEq('visitors/visit-with-the-camera-refused', 201, refusedCamera.status, refusedCamera.text.slice(0, 300))

  // Retiring the notice stops the photo, whatever the kiosk is set to.
  const retireNotice = await PATCH(`/api/admin/visitors/documents/${notice.json?.data?.id}`, { ...as(admin), body: { retired: true } })
  assertEq('visitors/photo-notice-retired', 200, retireNotice.status)
  const pv2 = await GET('/api/visitors/kiosk', { token: display.token })
  assertEq('visitors/no-photo-without-its-notice', false, pv2.json?.data?.take_photo)
  const afterRetired = await visit({
    answers: answersFor(pv2.json?.data?.documents ?? []),
    photo_status: 'taken',
    photo: jpeg.toString('base64'),
  })
  assertEq('visitors/no-photo-kept-without-its-notice', 400, afterRetired.status, afterRetired.text.slice(0, 200))

  // --- part 4a: a card at the reader ---------------------------------------
  const memberCard = `KM${tag}`.slice(0, 16)
  const adminCard = `KA${tag}`.slice(0, 16)
  for (const [who, code] of [[member, memberCard], [admin, adminCard]]) {
    const issued = await POST(`/api/cards/user/${who.user.id}`, { ...as(admin), body: { code } })
    assertEq(`visitors/card-issued:${code === memberCard ? 'member' : 'admin'}`, 200, issued.status, issued.text.slice(0, 200))
  }
  const reader = await boundDevice(admin.token, kioskId, { role: 'reader', name: `kiosk-reader-${tag}`, mac: '02:00:00:00:56:03' })
  ok('visitors/reader-bound', reader.bindStatus === 201, reader.text)
  const scan = (token, card) => POST(`/api/resources/${kioskId}/scan`, { token, body: { card } })
  const takeTap = () => GET('/api/visitors/kiosk/tap', { token: display.token })

  const byDisplay = await scan(display.token, memberCard)
  assertEq('visitors/the-display-cannot-tap', 401, byDisplay.status, byDisplay.text.slice(0, 200))
  const stranger = await scan(reader.token, 'NOBODY-HAS-THIS')
  ok('visitors/an-unknown-card-is-read-not-known', stranger.status === 200 && stranger.json?.authorized === false, stranger.text.slice(0, 200))
  assertEq('visitors/the-display-hears-a-card-not-known', false, (await takeTap()).json?.data?.known)

  const docs4 = (await GET('/api/visitors/kiosk', { token: display.token })).json?.data?.documents ?? []
  const memberScan = await scan(reader.token, memberCard)
  ok('visitors/a-members-card-is-read', memberScan.status === 200 && memberScan.json?.authorized === true, memberScan.text.slice(0, 200))
  const t1 = (await takeTap()).json?.data
  ok('visitors/the-display-hears-the-member', t1?.known === true && typeof t1?.first_name === 'string' && t1.first_name.length > 0, JSON.stringify(t1))
  assertEq('visitors/a-first-visit-carries-nothing', '', (t1?.carried ?? []).join(','))
  // #298: with the onboarding gate off, as shipped, nobody is told they wait.
  assertEq('visitors/a-tap-with-onboarding-off-says-no-wait', false, t1?.onboarding_waiting)
  assertEq('visitors/a-tap-is-taken-once', null, (await takeTap()).json?.data)

  const recognize = (tapId, answers) =>
    POST('/api/visitors/kiosk/visits', { token: display.token, body: { name: '', tap_id: tapId, answers, signature: png.toString('base64') } })
  const firstVisit = await recognize(t1?.id, answersFor(docs4))
  assertEq('visitors/a-recognized-visit', 201, firstVisit.status, firstVisit.text.slice(0, 300))
  const firstRec = (await GET(`/api/admin/visitors/visits/${firstVisit.json?.data?.visit_id}`, as(admin))).json?.data
  assertEq('visitors/a-recognized-visit-is-the-members', member.user.id, firstRec?.user_id)
  ok('visitors/a-recognized-visit-has-the-members-name', firstRec?.visitor_name && firstRec.visitor_name !== '', JSON.stringify(firstRec?.visitor_name))
  ok('visitors/a-first-visit-answered-everything', (firstRec?.agreements ?? []).every((a) => a.carried_from === null), JSON.stringify(firstRec?.agreements?.map?.((a) => a.carried_from)))

  await scan(reader.token, memberCard)
  const t2 = (await takeTap()).json?.data
  assertEq(
    'visitors/a-second-visit-carries-what-still-holds',
    docs4.map((d) => d.version_id).sort().join(','),
    (t2?.carried ?? []).slice().sort().join(','),
    'every current document here has no agreement period, and the member agreed to each at the first visit',
  )
  const secondVisit = await recognize(t2?.id, [])
  assertEq('visitors/a-second-visit-asks-nothing-again', 201, secondVisit.status, secondVisit.text.slice(0, 300))
  const secondRec = (await GET(`/api/admin/visitors/visits/${secondVisit.json?.data?.visit_id}`, as(admin))).json?.data
  ok(
    'visitors/carried-from-the-first-visit',
    (secondRec?.agreements ?? []).length === docs4.length && secondRec.agreements.every((a) => a.carried_from === firstVisit.json?.data?.visit_id),
    JSON.stringify(secondRec?.agreements?.map?.((a) => a.carried_from)),
  )
  const reused = await recognize(t2?.id, answersFor(docs4))
  assertEq('visitors/a-tap-taken-is-usable-again-for-a-retry', 201, reused.status, 'a tap is usable for fifteen minutes after it is taken, so a visit the server sent back (409) can be made again')
  const bogus = await recognize('00000000-0000-4000-8000-000000000009', answersFor(docs4))
  assertEq('visitors/a-tap-that-is-not-there-is-refused', 400, bogus.status, bogus.text.slice(0, 200))

  const hostRequired = await PATCH(`/api/admin/visitors/kiosks/${kioskId}`, { ...as(admin), body: { host_tap: 'required' } })
  assertEq('visitors/host-tap-required', 200, hostRequired.status, hostRequired.text.slice(0, 200))
  const noHost = await visit({ name: `E2E Hosted ${tag}`, answers: answersFor(docs4) })
  assertEq('visitors/a-required-host-is-required', 400, noHost.status, noHost.text.slice(0, 200))
  await scan(reader.token, adminCard)
  const hostTap = (await takeTap()).json?.data
  const hosted = await visit({ name: `E2E Hosted ${tag}`, answers: answersFor(docs4), host_tap_id: hostTap?.id })
  assertEq('visitors/a-hosted-visit', 201, hosted.status, hosted.text.slice(0, 300))
  const hostedRec = (await GET(`/api/admin/visitors/visits/${hosted.json?.data?.visit_id}`, as(admin))).json?.data
  assertEq('visitors/the-host-is-recorded', admin.user.id, hostedRec?.host_user_id)
  await PATCH(`/api/admin/visitors/kiosks/${kioskId}`, { ...as(admin), body: { host_tap: 'off' } })
  const tapAudit = await GET('/api/admin/audit-logs?event_type=visitor_kiosk_tap&per_page=50', as(admin))
  ok('visitors/taps-audited', (tapAudit.json?.data ?? []).filter((r) => r.event_data?.kiosk_id === kioskId).length >= 4, JSON.stringify(tapAudit.json?.data?.length))

  // --- part 4b: signing up, passes and cards ----------------------------------
  const signUp = recorded.json?.data?.sign_up_url ?? ''
  ok('visitors/an-anonymous-visit-offers-sign-up', /\/register\?claim=[A-Za-z0-9_-]{43}$/.test(signUp), signUp)
  assertEq('visitors/a-recognized-visit-offers-none', null, firstVisit.json?.data?.sign_up_url)
  const claim = signUp.split('claim=')[1]
  const prefill = await GET(`/api/public/visitor-claims/${claim}`)
  assertEq('visitors/a-claim-prefills-the-name', visitor, prefill.json?.data?.name)
  assertEq('visitors/a-claim-prefills-the-email', 'visitor@e2e.invalid', prefill.json?.data?.email)
  const guestName = `e2e_guest_${RUN_TAG}`
  const guestEmail = `${guestName}@e2e.invalid`
  const mailBefore = new Map(messages().map((m) => [m.name, m.text]))
  const signed = await POST('/api/auth/register', {
    body: { username: guestName, email: guestEmail, password: PASSWORD, full_name: 'E2E Guest Person', visit_claim: claim },
  })
  ok('visitors/signed-up-with-the-claim', signed.status < 300, `${signed.status}: ${signed.text.slice(0, 200)}`)
  const guestLogin = await login(guestName)
  const guest = { token: tokenOf(guestLogin), user: guestLogin.json?.data?.user }
  const claimedRec = (await GET(`/api/admin/visitors/visits/${recorded.json?.data?.visit_id}`, as(admin))).json?.data
  assertEq('visitors/the-claimed-visit-is-the-new-accounts', guest.user?.id, claimedRec?.user_id)
  assertEq('visitors/a-claim-works-once', 404, (await GET(`/api/public/visitor-claims/${claim}`)).status)
  const second = await POST('/api/auth/register', {
    body: { username: `${guestName}_2`, email: `${guestName}_2@e2e.invalid`, password: PASSWORD, full_name: 'E2E Second', visit_claim: claim },
  })
  ok('visitors/a-used-claim-does-not-block-signing-up', second.status < 300, `${second.status}`)
  // The visit moving is guarded twice (the claim is spent, and the visit is
  // moved only while it has no one), so "moves nothing" alone cannot see the
  // first guard go. The audit can: only the account that spent the claim has
  // claimed a visit.
  const secondUser = (await login(`${guestName}_2`)).json?.data?.user
  const claimedAudit = (await GET('/api/admin/audit-logs?event_type=visit_claimed&per_page=100', as(admin))).json?.data ?? []
  assertEq('visitors/the-claimer-claimed-once', 1, claimedAudit.filter((r) => r.user_id === guest.user?.id).length)
  assertEq('visitors/a-used-claim-claims-nothing', 0, claimedAudit.filter((r) => r.user_id === secondUser?.id).length, `second: ${secondUser?.id}`)
  assertEq(
    'visitors/a-used-claim-moves-nothing',
    guest.user?.id,
    (await GET(`/api/admin/visitors/visits/${recorded.json?.data?.visit_id}`, as(admin))).json?.data?.user_id,
  )

  const unverified = await POST('/api/visitors/passes/mine', { token: guest.token, body: {} })
  assertEq('visitors/no-pass-before-the-email-is-verified', 403, unverified.status, unverified.text.slice(0, 200))
  const verifyToken = await verificationTokenFor(guestEmail, mailBefore)
  ok('visitors/the-guest-was-sent-a-confirmation', !!verifyToken, `nothing for ${guestEmail}`)
  assertEq('visitors/the-guest-confirms', 200, (await POST('/api/auth/email/verify', { body: { token: verifyToken } })).status)
  const madePass = await POST('/api/visitors/passes/mine', { token: guest.token, body: {} })
  assertEq('visitors/a-pass-made', 200, madePass.status, madePass.text.slice(0, 200))
  const pass1 = madePass.json?.data?.pass ?? ''
  ok('visitors/a-pass-says-what-it-is', /^csspass:[A-Za-z0-9_-]{43}$/.test(pass1), pass1)
  assertEq('visitors/the-member-has-a-pass', true, (await GET('/api/visitors/passes/mine', { token: guest.token })).json?.data?.active)

  const readPass = (code) => POST('/api/visitors/kiosk/pass', { token: display.token, body: { code } })
  assertEq('visitors/not-a-pass-is-refused', 400, (await readPass('https://example.org')).status)
  assertEq('visitors/a-made-up-pass-is-refused', 400, (await readPass(`csspass:${'A'.repeat(43)}`)).status)
  const byPass = await readPass(pass1)
  assertEq('visitors/a-pass-is-read', 200, byPass.status, byPass.text.slice(0, 200))
  const pt = byPass.json?.data
  ok('visitors/a-pass-recognizes-its-member', pt?.known === true && pt?.verified === true && pt?.can_print_pass === true, JSON.stringify(pt))

  const passPrinted = await POST('/api/visitors/kiosk/print-pass', { token: display.token, body: { tap_id: pt?.id } })
  assertEq('visitors/a-pass-printed', 'printed', passPrinted.json?.data?.label, passPrinted.text.slice(0, 200))
  const passLabel = bam.got.filter((r) => r.body?.template_id === 'e2e-pass-badge').pop()
  const pass2 = passLabel?.body?.values?.pass ?? ''
  ok('visitors/the-pass-label-carries-a-pass', /^csspass:[A-Za-z0-9_-]{43}$/.test(pass2) && pass2 !== pass1, pass2)
  assertEq('visitors/a-printed-pass-replaces-the-old', 400, (await readPass(pass1)).status)
  assertEq('visitors/the-printed-pass-works', true, (await readPass(pass2)).json?.data?.known)

  const tapG = (await readPass(pass2)).json?.data
  const asked = await POST('/api/visitors/kiosk/register-card', { token: display.token, body: { tap_id: tapG?.id } })
  assertEq('visitors/a-card-registration-waits', 200, asked.status, asked.text.slice(0, 200))
  assertEq('visitors/waiting-for-the-card', 'waiting', (await GET('/api/visitors/kiosk/register-card', { token: display.token })).json?.data?.outcome)
  const guestCard = `KG${tag}`.slice(0, 16)
  const registeredScan = await scan(reader.token, guestCard)
  ok('visitors/the-card-tapped-is-registered', registeredScan.json?.authorized === true && registeredScan.json?.message === 'Card registered', registeredScan.text)
  assertEq('visitors/the-display-hears-registered', 'registered', (await GET('/api/visitors/kiosk/register-card', { token: display.token })).json?.data?.outcome)
  await scan(reader.token, guestCard)
  const viaCard = (await takeTap()).json?.data
  ok('visitors/the-registered-card-recognizes-its-member', viaCard?.known === true && viaCard?.first_name === 'E2E', JSON.stringify(viaCard))

  await POST('/api/visitors/kiosk/register-card', { token: display.token, body: { tap_id: tapG?.id } })
  const takenScan = await scan(reader.token, memberCard)
  ok('visitors/a-card-already-held-is-refused', takenScan.json?.authorized === false, takenScan.text)
  ok('visitors/without-saying-whose', !takenScan.text.includes('E2E') && !takenScan.text.includes(member.username), takenScan.text)
  assertEq('visitors/the-display-hears-taken', 'taken', (await GET('/api/visitors/kiosk/register-card', { token: display.token })).json?.data?.outcome)

  await scan(reader.token, memberCard)
  const unverifiedTap = (await takeTap()).json?.data
  const notYet = await POST('/api/visitors/kiosk/register-card', { token: display.token, body: { tap_id: unverifiedTap?.id } })
  assertEq('visitors/an-unverified-member-registers-no-card', 403, notYet.status, notYet.text.slice(0, 200))

  const revoked = await DELETE('/api/visitors/passes/mine', { token: guest.token })
  assertEq('visitors/a-pass-revoked', 1, revoked.json?.data?.revoked)
  assertEq('visitors/a-revoked-pass-is-refused', 400, (await readPass(pass2)).status)
  const passAudit = await GET('/api/admin/audit-logs?event_type=pass_issued&per_page=50', as(admin))
  ok('visitors/passes-audited', (passAudit.json?.data ?? []).filter((r) => r.user_id === guest.user?.id).length === 2, JSON.stringify(passAudit.json?.data?.length))
  const cardAudit = await GET('/api/admin/audit-logs?event_type=visitor_card_registered&per_page=50', as(admin))
  ok('visitors/the-card-registration-audited', (cardAudit.json?.data ?? []).some((r) => r.user_id === guest.user?.id), JSON.stringify(cardAudit.json?.data?.slice?.(0, 2)))

  // --- part 6: reading the visits ------------------------------------------
  const notReader = await GET('/api/admin/visitors/visits', as(member))
  assertEq('visitors/member-cannot-list-visits', 403, notReader.status, notReader.text.slice(0, 200))
  const listed6 = await GET('/api/admin/visitors/visits?limit=200', as(admin))
  assertEq('visitors/visits-listed', 200, listed6.status, listed6.text.slice(0, 200))
  const rows6 = listed6.json?.data ?? []
  const shot = rows6.find((r) => r.visitor_name === `E2E Photographed ${tag}`)
  ok('visitors/visits-list-the-photographed-one', !!shot, JSON.stringify(rows6.slice(0, 3)))
  ok(
    'visitors/visits-newest-first',
    rows6.every((r, i) => i === 0 || rows6[i - 1].created_at >= r.created_at),
    JSON.stringify(rows6.map((r) => r.created_at)),
  )
  const page2 = await GET(`/api/admin/visitors/visits?limit=1&before=${encodeURIComponent(rows6[0]?.created_at)}`, as(admin))
  assertEq('visitors/visits-page-after', rows6[1]?.id, page2.json?.data?.[0]?.id)

  const record = await GET(`/api/admin/visitors/visits/${shot?.id}`, as(admin))
  assertEq('visitors/visit-record', 200, record.status, record.text.slice(0, 200))
  const rec = record.json?.data
  ok('visitors/record-shows-what-was-agreed', (rec?.agreements ?? []).length === docsNow.length, JSON.stringify(rec?.agreements?.map?.((a) => a.slug)))
  ok('visitors/record-verifies-every-digest', (rec?.agreements ?? []).every((a) => a.verified === true), JSON.stringify(rec?.agreements?.map?.((a) => a.verified)))
  ok(
    'visitors/record-shows-the-words',
    (rec?.agreements ?? []).every((a) => docsNow.some((d) => d.version_id === a.version_id && d.html === a.html && d.sha256 === a.sha256)),
    'an agreement does not match the version the kiosk showed',
  )
  assertEq('visitors/record-lists-the-media', 'signature,photo', (rec?.media ?? []).join(','))

  // visitors.read without visitors.media sees the record, not the pictures.
  const readerRole = await POST('/api/admin/rbac/roles', {
    ...as(admin),
    body: { name: `e2e_visit_reader_${RUN_TAG}`, description: 'visits, not their media', level: 2 },
  })
  const readerRoleId = readerRole.json?.data?.id
  await PUT(`/api/admin/rbac/roles/${readerRoleId}/permissions`, { ...as(admin), body: { permissions: ['visitors.read'] } })
  await POST(`/api/admin/users/${member.user.id}/roles`, { ...as(admin), body: { role_id: readerRoleId } })
  const asReader = await GET(`/api/admin/visitors/visits/${shot?.id}`, as(member))
  assertEq('visitors/a-reader-sees-the-record', 200, asReader.status, asReader.text.slice(0, 200))
  const readerMedia = await GET(`/api/admin/visitors/visits/${shot?.id}/media/signature`, as(member))
  assertEq('visitors/a-reader-cannot-see-the-signature', 403, readerMedia.status, readerMedia.text.slice(0, 200))

  const sig = await fetch(`${BASE}/api/admin/visitors/visits/${shot?.id}/media/signature`, { headers: { Authorization: `Bearer ${admin.token}` } })
  const sigBytes = Buffer.from(await sig.arrayBuffer())
  assertEq('visitors/signature-served', 200, sig.status)
  assertEq('visitors/signature-is-a-png', 'image/png', sig.headers.get('content-type'))
  ok('visitors/signature-opens-to-what-was-sent', sigBytes.equals(png), `${sigBytes.length} bytes, sent ${png.length}`)
  const ph = await fetch(`${BASE}/api/admin/visitors/visits/${shot?.id}/media/photo`, { headers: { Authorization: `Bearer ${admin.token}` } })
  const phBytes = Buffer.from(await ph.arrayBuffer())
  ok('visitors/photo-opens-to-what-was-sent', ph.status === 200 && phBytes.equals(jpeg), `${ph.status}, ${phBytes.length} bytes`)
  const noSuch = await GET(`/api/admin/visitors/visits/${shot?.id}/media/fingerprint`, as(admin))
  assertEq('visitors/no-such-media', 404, noSuch.status)
  const viewed = await GET('/api/admin/audit-logs?event_type=visit_media_viewed&per_page=100', as(admin))
  const views = (viewed.json?.data ?? []).filter((r) => r.event_data?.visit_id === shot?.id)
  ok(
    'visitors/every-view-audited-with-who-looked',
    views.length === 2 && views.every((r) => r.actor_id === admin.user.id),
    JSON.stringify(views),
  )

  // --- audited --------------------------------------------------------------
  const audit = await GET('/api/admin/audit-logs?event_type=visitor_document_published&per_page=100', as(admin))
  ok(
    'visitors/publish-audited',
    (audit.json?.data ?? []).some((r) => r.event_data?.document_id === doc?.id && r.event_data?.version === 2),
    JSON.stringify(audit.json?.data?.slice?.(0, 3)),
  )
}
