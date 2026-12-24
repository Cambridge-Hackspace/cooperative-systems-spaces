// Tier: signing the membership documents on the page (#296).
//
// Against a real stack:
//
//   * a document is for visitors, members or both, and the kiosk's public read
//     lists only what visitors read -- a members' waiver never reaches it;
//   * a signing step is made in the space's course, never self-service, and
//     only documents for members (or both) can be put on it;
//   * nothing but a signature completes it: the generic completion and the
//     hand-set progress are each refused, staff included (a cmi5 binding is
//     refused too, and asserted in cmi5.mjs, where a module exists);
//   * a signature names the exact version and digest shown -- a stale digest or
//     an older version is refused (409), as are an empty name, a picture that
//     is not a PNG and a method the step does not allow (400);
//   * one document signed leaves the step in progress; every document signed
//     completes it, in the space course's own read;
//   * the signed copy is the member's own or an admin's to read, and nobody
//     else's (404, not 403); a drawn signature comes back as the PNG sent;
//   * new wording that everyone must sign again takes the step back to
//     incomplete; new wording that need not be signed again leaves it be.
//
// What this does NOT prove: that the database refuses an edit to a signature.
// The suite has no write path; run.sh reads from the catalog that the trigger
// is attached, and checks/tests/member_signatures_are_immutable.rs that it
// guards every column but user_id.

import {
  main,
  ok,
  assertEq,
  GET,
  POST,
  PUT,
  PATCH,
  account,
  adminAccount,
  RUN_TAG,
} from './lib.mjs'

// A 1x1 PNG.
const PNG =
  'iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNkYPhfDwAChwGA60e6kgAAAABJRU5ErkJggg=='
const tag = String(RUN_TAG)
  .toLowerCase()
  .replace(/[^a-z0-9]/g, '')

async function mainPhase() {
  const admin = await adminAccount('signing')
  const mel = await account('signing_mel')
  const ned = await account('signing_ned')
  const as = (who) => ({ token: who.token })

  // --- the pool: one for members, one for both, one for visitors ----------
  const make = async (slug, title, audience, extra = {}) => {
    const res = await POST('/api/admin/visitors/documents', {
      ...as(admin),
      body: {
        slug,
        title,
        kind: 'required',
        body: `${title}. Example wording.`,
        audience,
        ...extra,
      },
    })
    assertEq(`signing/document-made:${audience}`, 201, res.status, res.text.slice(0, 200))
    return res.json?.data
  }
  const waiver = await make(`mwaiver-${tag}`, 'Member waiver', 'members')
  const rules = await make(`mrules-${tag}`, 'House rules', 'both', { members_sign_again: false })
  const guest = await make(`mguest-${tag}`, 'Guest card', 'visitors')
  assertEq('signing/a-document-says-who-reads-it', 'members', waiver?.audience)
  const badAudience = await POST('/api/admin/visitors/documents', {
    ...as(admin),
    body: { slug: `mbad-${tag}`, title: 'x', kind: 'required', body: 'x', audience: 'staff' },
  })
  assertEq(
    'signing/an-unknown-audience-is-refused',
    400,
    badAudience.status,
    badAudience.text.slice(0, 200)
  )

  // The kiosk reads only what visitors read.
  const kiosk = await GET('/api/public/visitor-documents')
  const slugs = (kiosk.json?.data ?? []).map((d) => d.slug)
  ok(
    'signing/the-kiosk-never-lists-a-members-document',
    !slugs.includes(waiver?.slug),
    slugs.join(',')
  )
  ok('signing/the-kiosk-lists-a-document-for-both', slugs.includes(rules?.slug), slugs.join(','))
  ok('signing/the-kiosk-lists-a-visitors-document', slugs.includes(guest?.slug), slugs.join(','))

  // --- the step ------------------------------------------------------------
  const selfServe = await POST('/api/training/steps', {
    ...as(admin),
    body: {
      course: 'space',
      kind: 'signature',
      step_number: 903,
      step_name: 'x',
      self_attestable: true,
    },
  })
  assertEq(
    'signing/a-signing-step-is-never-self-service',
    400,
    selfServe.status,
    selfServe.text.slice(0, 200)
  )
  const made = await POST('/api/training/steps', {
    ...as(admin),
    body: {
      course: 'space',
      kind: 'signature',
      step_number: 903,
      step_name: 'Sign the membership documents',
    },
  })
  assertEq('signing/a-signing-step-is-made', 200, made.status, made.text.slice(0, 200))
  const step = made.json?.data
  assertEq('signing/the-step-says-signature', 'signature', step?.kind)
  assertEq('signing/the-step-is-signed-either-way-by-default', 'either', step?.signature_methods)

  const visitorsOnly = await PUT(`/api/member-documents/steps/${step?.id}/documents`, {
    ...as(admin),
    body: { document_ids: [guest?.id] },
  })
  assertEq(
    'signing/a-visitors-document-cannot-be-signed',
    400,
    visitorsOnly.status,
    visitorsOnly.text.slice(0, 200)
  )
  const byMember = await PUT(`/api/member-documents/steps/${step?.id}/documents`, {
    ...as(mel),
    body: { document_ids: [waiver?.id] },
  })
  assertEq('signing/a-member-cannot-set-the-documents', 403, byMember.status)
  const set = await PUT(`/api/member-documents/steps/${step?.id}/documents`, {
    ...as(admin),
    body: { document_ids: [waiver?.id, rules?.id] },
  })
  assertEq('signing/the-documents-are-set', 200, set.status, set.text.slice(0, 200))
  assertEq(
    'signing/in-the-order-given',
    'Member waiver,House rules',
    (set.json?.data?.documents ?? []).map((d) => d.title).join(',')
  )

  // --- nothing but a signature completes it --------------------------------
  await POST(`/api/training/progress/${mel.user.id}/start`, {
    ...as(mel),
    body: { training_step_id: step?.id },
  })
  const staffComplete = await POST(`/api/training/progress/${mel.user.id}/complete`, {
    ...as(admin),
    body: { training_step_id: step?.id, passed: true },
  })
  assertEq(
    'signing/staff-cannot-complete-a-signing-step',
    400,
    staffComplete.status,
    staffComplete.text.slice(0, 200)
  )
  const handSet = await PUT(`/api/training/progress/${mel.user.id}/${step?.id}`, {
    ...as(admin),
    body: { status: 'completed' },
  })
  assertEq('signing/nor-set-its-progress-by-hand', 400, handSet.status, handSet.text.slice(0, 200))

  // --- what Mel is asked ----------------------------------------------------
  const asked = await GET(`/api/member-documents/steps/${step?.id}`, as(mel))
  assertEq('signing/two-documents-to-sign', 2, asked.json?.data?.documents?.length)
  assertEq('signing/not-complete-before-signing', false, asked.json?.data?.complete)
  const [w, r] = asked.json?.data?.documents ?? []

  const sign = (who, body) =>
    POST(`/api/member-documents/steps/${step?.id}/sign`, { ...as(who), body })
  const stale = await sign(mel, {
    version_id: w?.version_id,
    sha256: '0'.repeat(64),
    method: 'typed',
    typed_name: 'Mel Ito',
  })
  assertEq('signing/a-digest-not-shown-is-refused', 409, stale.status, stale.text.slice(0, 200))
  const noName = await sign(mel, {
    version_id: w?.version_id,
    sha256: w?.sha256,
    method: 'typed',
    typed_name: ' ',
  })
  assertEq('signing/an-empty-name-is-refused', 400, noName.status, noName.text.slice(0, 200))
  const gif = await sign(mel, {
    version_id: w?.version_id,
    sha256: w?.sha256,
    method: 'drawn',
    drawing: 'R0lGODlhAQABAAAAACw=',
  })
  assertEq(
    'signing/a-picture-that-is-not-a-png-is-refused',
    400,
    gif.status,
    gif.text.slice(0, 200)
  )

  const first = await sign(mel, {
    version_id: w?.version_id,
    sha256: w?.sha256,
    method: 'typed',
    typed_name: ' Mel Ito ',
  })
  assertEq('signing/the-waiver-is-signed', 201, first.status, first.text.slice(0, 200))
  assertEq('signing/one-of-two-is-not-complete', false, first.json?.data?.complete)
  const signedW = first.json?.data?.documents?.[0]?.signed
  assertEq('signing/the-typed-name-is-trimmed', 'Mel Ito', signedW?.typed_name)
  assertEq('signing/the-signature-names-the-version-shown', w?.version_id, signedW?.version_id)

  const second = await sign(mel, {
    version_id: r?.version_id,
    sha256: r?.sha256,
    method: 'drawn',
    drawing: `data:image/png;base64,${PNG}`,
  })
  assertEq('signing/the-rules-are-signed-by-drawing', 201, second.status, second.text.slice(0, 200))
  assertEq('signing/every-document-signed-is-complete', true, second.json?.data?.complete)
  const signedR = second.json?.data?.documents?.[1]?.signed

  const course = await GET('/api/training/space/overview/me', as(mel))
  const row = (course.json?.data?.steps ?? []).find((s) => s.step?.id === step?.id)
  assertEq(
    'signing/the-space-course-reads-the-step-completed',
    'completed',
    row?.user_progress?.status
  )

  // --- only the methods a step allows ---------------------------------------
  const typedOnly = await PUT(`/api/training/steps/${step?.id}`, {
    ...as(admin),
    body: { signature_methods: 'typed' },
  })
  assertEq(
    'signing/the-methods-can-be-narrowed',
    200,
    typedOnly.status,
    typedOnly.text.slice(0, 200)
  )
  const drawnNow = await sign(ned, {
    version_id: w?.version_id,
    sha256: w?.sha256,
    method: 'drawn',
    drawing: PNG,
  })
  assertEq(
    'signing/a-method-the-step-does-not-allow-is-refused',
    400,
    drawnNow.status,
    drawnNow.text.slice(0, 200)
  )
  await PUT(`/api/training/steps/${step?.id}`, {
    ...as(admin),
    body: { signature_methods: 'either' },
  })

  // --- who may read a signature ---------------------------------------------
  const mine = await GET('/api/member-documents/signatures/me', as(mel))
  assertEq('signing/the-member-lists-their-two', 2, mine.json?.data?.length)
  const copy = await GET(`/api/member-documents/signatures/${signedW?.id}`, as(mel))
  assertEq('signing/the-member-reads-their-copy', 200, copy.status)
  ok(
    'signing/the-copy-is-the-version-signed',
    copy.json?.data?.html?.includes('Member waiver'),
    copy.text.slice(0, 200)
  )
  const peek = await GET(`/api/member-documents/signatures/${signedW?.id}`, as(ned))
  assertEq('signing/another-member-is-told-it-does-not-exist', 404, peek.status)
  const theirs = await GET(`/api/member-documents/users/${mel.user.id}/signatures`, as(ned))
  assertEq('signing/another-member-cannot-list-them', 403, theirs.status)
  const byAdmin = await GET(`/api/member-documents/users/${mel.user.id}/signatures`, as(admin))
  assertEq('signing/an-admin-lists-them', 2, byAdmin.json?.data?.length)
  const pic = await fetch(
    new URL(
      `/api/member-documents/signatures/${signedR?.id}/drawing`,
      process.env.CSS_BASE_URL ?? 'http://127.0.0.1:4399'
    ),
    {
      headers: { Authorization: `Bearer ${mel.token}` },
    }
  )
  const bytes = Buffer.from(await pic.arrayBuffer())
  assertEq('signing/the-drawing-is-a-png', 'image/png', pic.headers.get('content-type'))
  assertEq('signing/the-drawing-is-the-one-sent', PNG, bytes.toString('base64'))
  const typedPic = await GET(`/api/member-documents/signatures/${signedW?.id}/drawing`, as(mel))
  assertEq('signing/a-typed-signature-has-no-drawing', 404, typedPic.status)

  // --- new wording ------------------------------------------------------------
  // The rules need not be signed again: a new version leaves the step complete.
  const rulesV2 = await POST(`/api/admin/visitors/documents/${rules?.id}/versions`, {
    ...as(admin),
    body: {
      title: 'House rules',
      kind: 'required',
      body: 'House rules. Example wording, revised.',
    },
  })
  assertEq('signing/new-rules-published', 201, rulesV2.status, rulesV2.text.slice(0, 200))
  const still = await GET(`/api/member-documents/steps/${step?.id}`, as(mel))
  assertEq(
    'signing/wording-that-need-not-be-signed-again-leaves-it-complete',
    true,
    still.json?.data?.complete
  )

  // The waiver must be: a new version takes the step back to incomplete.
  const waiverV2 = await POST(`/api/admin/visitors/documents/${waiver?.id}/versions`, {
    ...as(admin),
    body: {
      title: 'Member waiver',
      kind: 'required',
      body: 'Member waiver. Example wording, revised.',
    },
  })
  assertEq('signing/new-waiver-published', 201, waiverV2.status, waiverV2.text.slice(0, 200))
  const reopened = await GET(`/api/member-documents/steps/${step?.id}`, as(mel))
  assertEq(
    'signing/wording-everyone-signs-again-reopens-the-step',
    false,
    reopened.json?.data?.complete
  )
  assertEq('signing/the-new-waiver-is-unsigned', null, reopened.json?.data?.documents?.[0]?.signed)
  const courseNow = await GET('/api/training/space/overview/me', as(mel))
  const rowNow = (courseNow.json?.data?.steps ?? []).find((s) => s.step?.id === step?.id)
  assertEq('signing/the-space-course-reads-it-reopened', 'expired', rowNow?.user_progress?.status)
  const oldCopy = await GET(`/api/member-documents/signatures/${signedW?.id}`, as(mel))
  assertEq('signing/the-old-copy-says-it-is-superseded', false, oldCopy.json?.data?.current)
  const staleNow = await sign(mel, {
    version_id: w?.version_id,
    sha256: w?.sha256,
    method: 'typed',
    typed_name: 'Mel Ito',
  })
  assertEq(
    'signing/the-old-version-can-no-longer-be-signed',
    409,
    staleNow.status,
    staleNow.text.slice(0, 200)
  )

  // Leave the kiosk as the later stages expect it: the shared document retired.
  const retired = await PATCH(`/api/admin/visitors/documents/${rules?.id}`, {
    ...as(admin),
    body: { retired: true },
  })
  assertEq(
    'signing/the-shared-document-is-retired-again',
    200,
    retired.status,
    retired.text.slice(0, 200)
  )
}

main(mainPhase)
