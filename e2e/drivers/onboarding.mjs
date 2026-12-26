// Tier: the onboarding gate (#297), against a real stack. Two phases.
//
// `refuse`, in the stripe stage, while the space has no course yet:
//   * with the gate off -- as shipped -- a payer becomes a member exactly as
//     before: the deploy changes nobody's role;
//   * the gate refuses to switch on while the space has no course, since nobody
//     could ever finish it (a 400 from the reload that says why; the running
//     config kept, so a payer is still a member).
//
// `main`, at the end of the visitors stage, after the drivers that make the
// space's course (spacecourse.mjs, signing.mjs) and before cmi5.mjs adds a
// signing step with no documents, which nobody could finish:
//   * switched on, a payer who has not finished the course holds the
//     onboarding tier, and a door whose rule asks for the member role refuses
//     them;
//   * an existing member who has not finished is held back on the next cycle;
//   * finishing it -- the last step is signing a waiver -- makes them a member,
//     and the door opens, at once, not on the next cycle;
//   * new wording everyone must sign again takes them back to the onboarding
//     tier and shuts the door, until they sign it;
//   * a lapse is still a lapse.
// The member finishes the course as it stands, whatever steps the earlier
// drivers made: a signing step by signing its documents, any other by an
// admin's sign-off.
//
// Each role is read twice: through the API and, for the claims that matter,
// at the door itself, which is the reason the role exists. The config is
// restored whatever happens. The waiver step made here stays: a step with
// progress cannot be deleted, and nothing after this stage asks what the
// space's course adds up to.
//
// What this does NOT prove: the edge's offline cache. A member's tier reaches
// it through the same republish every tier change makes; doors.mjs and
// cards.mjs own that path.

import { readdirSync, readFileSync, writeFileSync } from 'node:fs'
import { join } from 'node:path'
import { main, ok, assertEq, GET, POST, PUT, account, adminAccount, RUN_TAG, boundDevice } from './lib.mjs'

const STACK_DIR = process.env.CSS_STACK_DIR ?? '/stack'
const CONFIG = join(STACK_DIR, 'config.toml')
const tag = String(RUN_TAG)
  .toLowerCase()
  .replace(/[^a-z0-9]/g, '')

// The onboarding emails' subjects, restated from src/onboarding.rs on purpose:
// an account gets other mail too (confirming its address), which is not what
// these checks are about.
const ONBOARDING_SUBJECTS = [
  'Sign the membership waiver to activate your access',
  'Reminder: your door access is waiting on your waiver',
]

// The smtp sink's store (#298), read as mail.mjs reads it.
const MAILDIR = join(STACK_DIR, 'mail')
const messagesTo = (addr) => {
  let names
  try {
    names = readdirSync(MAILDIR).filter((n) => n.endsWith('.eml'))
  } catch {
    return []
  }
  return names
    .sort()
    .map((n) => readFileSync(join(MAILDIR, n), 'utf8'))
    .filter((m) => m.includes(`X-Sink-Rcpt-To: <${addr}>`))
    .filter((m) => ONBOARDING_SUBJECTS.includes(m.match(/^Subject: (.*?)\r?$/m)?.[1]))
}
const waitForMailTo = async (addr, count, timeoutMs = 5000) => {
  const deadline = Date.now() + timeoutMs
  for (;;) {
    const found = messagesTo(addr)
    if (found.length >= count || Date.now() > deadline) return found
    await new Promise((r) => setTimeout(r, 100))
  }
}
/** Undo quoted-printable, as a mail client does (see mail.mjs). */
const decodeQP = (text) =>
  text
    .replace(/=\r?\n/g, '')
    .replace(/=([0-9A-Fa-f]{2})/g, (_, hex) => String.fromCharCode(parseInt(hex, 16)))
/** Absence with time allowed: the sink stays empty for `addr` for `ms`. */
const noMailTo = async (addr, ms = 3000) => {
  await new Promise((r) => setTimeout(r, ms))
  return messagesTo(addr).length === 0
}

/** The shared pieces: an admin, roles, payments, the config switch. */
async function setup(level, suffix) {
  const admin = await adminAccount(`onboarding_${suffix}`)
  const T = { token: admin.token }
  const as = (who) => ({ token: who.token })
  const roleOf = async (who) => (await GET(`/api/users/${who.user.id}`, as(who))).json?.data?.role
  const member = async (kind) => {
    const who = await account(kind)
    // The person's own rule, so a site-wide rule an earlier driver left
    // cannot turn these changes into proposals.
    await PUT(`/api/admin/membership/users/${who.user.id}/automation`, {
      ...T,
      body: { grant: 'automatic', removal: 'automatic' },
    })
    return who
  }
  const pay = (who) =>
    POST('/api/admin/membership/payments', {
      ...T,
      body: { user_id: who.user.id, amount: '10.00', entry_type: 'cash_payment' },
    })

  // A tier between historical (20) and active (30), carrying nothing.
  const tierName = `onboarding-${suffix}-${tag}`
  const tier = await POST('/api/admin/rbac/roles', {
    ...T,
    body: { name: tierName, description: 'e2e onboarding tier', level, is_tier: true },
  })
  assertEq(`onboarding/${suffix}/the-tier-is-made`, 200, tier.status, tier.text.slice(0, 200))

  const original = readFileSync(CONFIG, 'utf8')
  // The role stays named when the gate goes off again: that is how an
  // operator switches it off and releases whoever it held.
  const setGate = async (on, { emails = false } = {}) => {
    const text = original
      .replace(/^onboarding_required = .*/m, `onboarding_required = ${on}`)
      .replace(/^onboarding_role = .*/m, `onboarding_role = "${tierName}"`)
      .replace(/^onboarding_emails = .*/m, `onboarding_emails = ${emails}`)
    if (text === original) throw new Error('the stack config has no onboarding keys')
    writeFileSync(CONFIG, text)
    return POST('/api/admin/reload-config', T)
  }
  const restore = async () => {
    writeFileSync(CONFIG, original)
    const restored = await POST('/api/admin/reload-config', T)
    ok(`onboarding/${suffix}/config-restored`, restored.status === 200, restored.text.slice(0, 200))
  }
  return { admin, T, as, roleOf, member, pay, tierName, setGate, restore }
}

async function refusePhase() {
  const { T, roleOf, member, pay, setGate, restore } = await setup(24, 'refuse')
  const before = await GET('/api/training/space/overview/me', T)
  assertEq('onboarding/refuse/the-space-has-no-course-yet', 'no_course', before.json?.data?.state)

  // Off, as shipped: nothing changes.
  const early = await member('onb_early')
  assertEq('onboarding/off-a-payment-is-taken', 200, (await pay(early)).status)
  assertEq('onboarding/off-a-payer-is-a-member-as-before', 'active', await roleOf(early))

  try {
    const refused = await setGate(true)
    assertEq('onboarding/no-course-the-gate-will-not-switch-on', 400, refused.status)
    ok(
      'onboarding/no-course-it-says-why',
      /no course/.test(refused.text),
      refused.text.slice(0, 300)
    )
    // The running config kept the gate off.
    const meanwhile = await member('onb_meanwhile')
    await pay(meanwhile)
    assertEq('onboarding/a-refused-switch-changes-nothing', 'active', await roleOf(meanwhile))
  } finally {
    await restore()
  }
}

async function mainPhase() {
  const { T, as, roleOf, member, pay, tierName, setGate, restore } = await setup(26, 'main')
  const reconcile = () => POST('/api/admin/membership/reconcile', T)

  // --- a door for members ---------------------------------------------------
  const place = async (name) =>
    (
      await POST('/api/admin/places', {
        ...T,
        body: { name: `${name}-${tag}`, place_type: 'Outside', is_special: true },
      })
    ).json?.data?.id
  const [outside, inside] = [await place('onb-outside'), await place('onb-inside')]
  const door = (
    await POST('/api/admin/doors', {
      ...T,
      body: { name: `onb-door-${tag}`, place_id_from: outside, place_id_to: inside },
    })
  ).json?.data
  ok('onboarding/the-door-is-made', !!door?.id)
  const rule = await POST(`/api/admin/doors/${door?.id}/rules`, {
    ...T,
    body: { kind: 'role', value: 'active', effect: 'allow' },
  })
  assertEq('onboarding/the-door-asks-for-members', 201, rule.status, rule.text.slice(0, 200))
  const opens = async (who) =>
    (await POST(`/api/doors/${door?.id}/checkin`, as(who))).json?.data?.unlocked

  // --- the course gains a waiver step ------------------------------------------
  const waiver = (
    await POST('/api/admin/visitors/documents', {
      ...T,
      body: {
        slug: `onbwaiver-${tag}`,
        title: 'Onboarding waiver',
        kind: 'required',
        body: 'Onboarding waiver. Example wording.',
        audience: 'members',
        members_sign_again: true,
      },
    })
  ).json?.data
  const made = await POST('/api/training/steps', {
    ...T,
    body: { course: 'space', kind: 'signature', step_number: 911, step_name: 'Sign the waiver' },
  })
  assertEq('onboarding/the-step-is-made', 200, made.status, made.text.slice(0, 200))
  const waiverStep = made.json?.data?.id
  const set = await PUT(`/api/member-documents/steps/${waiverStep}/documents`, {
    ...T,
    body: { document_ids: [waiver?.id] },
  })
  assertEq('onboarding/the-step-asks-for-the-waiver', 200, set.status, set.text.slice(0, 200))

  /** Sign every document a signing step still wants from `who`. */
  const signStep = async (who, stepId) => {
    const view = (await GET(`/api/member-documents/steps/${stepId}`, as(who))).json?.data
    let last = null
    for (const doc of view?.documents ?? []) {
      if (doc.signed && doc.signed.version_id === doc.version_id) continue
      last = await POST(`/api/member-documents/steps/${stepId}/sign`, {
        ...as(who),
        body: {
          version_id: doc.version_id,
          sha256: doc.sha256,
          method: 'typed',
          typed_name: 'Ona Boarding',
        },
      })
    }
    return last
  }
  /** Finish every space step but the waiver, as the course stands. */
  const finishAllButTheWaiver = async (who) => {
    const course = (await GET(`/api/training/space/overview/${who.user.id}`, T)).json?.data
    for (const { step } of course?.steps ?? []) {
      if (step.id === waiverStep) continue
      if (step.kind === 'signature') {
        await signStep(who, step.id)
      } else {
        await POST(`/api/training/progress/${who.user.id}/start`, {
          ...T,
          body: { training_step_id: step.id },
        })
        await POST(`/api/training/progress/${who.user.id}/complete`, {
          ...T,
          body: { training_step_id: step.id, passed: true },
        })
      }
    }
  }
  const courseState = async (who) =>
    (await GET(`/api/training/space/overview/${who.user.id}`, T)).json?.data?.state

  // An existing member, paid before the gate, who will never finish.
  const early = await member('onb_main_early')
  await pay(early)
  assertEq('onboarding/before-the-gate-a-payer-is-a-member', 'active', await roleOf(early))

  try {
    const on = await setGate(true)
    assertEq('onboarding/the-gate-switches-on-with-a-course', 200, on.status, on.text.slice(0, 300))

    // A payer who has not finished waits, and the door says so too.
    const ona = await member('onb_ona')
    await pay(ona)
    assertEq('onboarding/a-payer-who-has-not-finished-waits', tierName, await roleOf(ona))
    assertEq('onboarding/the-door-refuses-them', false, await opens(ona))

    // #298, emails off (as shipped): nothing is sent, but the list and the
    // preview work.
    // #298: their own view says they wait -- what the home page's prompt reads.
    const waitingFlag = async (who) =>
      (await GET('/api/membership', as(who))).json?.data?.onboarding_waiting
    assertEq('onboarding/a-held-member-is-told-they-wait', true, await waitingFlag(ona))

    // #298: the visitor kiosk tells them too, and where to finish -- it does
    // not ask them to sign there.
    const kioskId = (
      await POST('/api/admin/visitors/kiosks', { ...T, body: { name: `Onboarding kiosk ${tag}` } })
    ).json?.data?.id
    const display = await boundDevice(T.token, kioskId, {
      role: 'kiosk',
      name: `onb-display-${tag}`,
      mac: '02:00:00:00:29:81',
    })
    const reader = await boundDevice(T.token, kioskId, {
      role: 'reader',
      name: `onb-reader-${tag}`,
      mac: '02:00:00:00:29:82',
    })
    ok('onboarding/the-kiosk-is-set-up', display.bindStatus === 201 && reader.bindStatus === 201)
    const onaCard = `KO${tag}`.slice(0, 16)
    await POST(`/api/cards/user/${ona.user.id}`, { ...T, body: { code: onaCard } })
    const tapAtKiosk = async () => {
      await POST(`/api/resources/${kioskId}/scan`, {
        token: reader.token,
        body: { card: onaCard },
      })
      return (await GET('/api/visitors/kiosk/tap', { token: display.token })).json?.data
    }
    const heldTap = await tapAtKiosk()
    assertEq('onboarding/the-kiosk-says-a-held-member-waits', true, heldTap?.onboarding_waiting)
    ok(
      'onboarding/the-kiosk-says-where-to-finish',
      String(heldTap?.onboarding_link ?? '').endsWith('/onboarding'),
      JSON.stringify(heldTap)
    )
    ok('onboarding/emails-off-a-held-payer-is-sent-nothing', await noMailTo(ona.user.email))
    const listed = (await GET('/api/admin/membership/onboarding', T)).json?.data
    assertEq('onboarding/the-list-says-emails-are-off', false, listed?.emails)
    const onaRow = (listed?.waiting ?? []).find((w) => w.user_id === ona.user.id)
    ok('onboarding/the-list-shows-who-waits', !!onaRow, JSON.stringify(listed?.waiting ?? []))
    assertEq('onboarding/the-list-says-nothing-was-sent', 0, onaRow?.emails_sent)
    const preview = (await GET('/api/admin/membership/onboarding/preview', T)).json?.data ?? []
    assertEq(
      'onboarding/the-preview-is-the-first-email-and-a-reminder',
      'first,reminder',
      preview.map((p) => p.kind).join(',')
    )
    ok(
      'onboarding/the-preview-says-where-to-go',
      (preview[0]?.body ?? '').includes('/onboarding'),
      preview[0]?.body
    )

    // Everything but the waiver: still waiting.
    await finishAllButTheWaiver(ona)
    assertEq('onboarding/all-but-one-step-is-not-finished', 'incomplete', await courseState(ona))
    assertEq('onboarding/so-they-still-wait', tierName, await roleOf(ona))

    // An existing member who never finished is held back on the next cycle.
    assertEq('onboarding/a-cycle-runs', 200, (await reconcile()).status)
    assertEq(
      'onboarding/an-unfinished-member-is-held-back-by-the-cycle',
      tierName,
      await roleOf(early)
    )
    assertEq('onboarding/and-their-door-shuts', false, await opens(early))

    // #298, emails on: a new payer is emailed at once, exactly the preview.
    const mailing = await setGate(true, { emails: true })
    assertEq('onboarding/emails-switch-on', 200, mailing.status, mailing.text.slice(0, 300))
    const mo = await member('onb_mo')
    await pay(mo)
    const [first] = await waitForMailTo(mo.user.email, 1)
    ok('onboarding/emails-on-a-payer-gets-the-first-email-at-once', !!first)
    ok(
      'onboarding/the-first-email-is-the-preview',
      !!first && decodeQP(first).includes(preview[0]?.body ?? '\u0000'),
      first?.slice(0, 600)
    )
    // The cycle sends a held member their first email, and no reminder to
    // someone emailed a moment ago.
    await reconcile()
    ok(
      'onboarding/the-cycle-emails-a-held-member',
      (await waitForMailTo(ona.user.email, 1)).length === 1
    )
    assertEq(
      'onboarding/no-reminder-before-its-time',
      1,
      (await waitForMailTo(mo.user.email, 2, 2000)).length
    )

    // Signing the waiver finishes the course, and makes a member at once.
    assertEq('onboarding/the-waiver-is-signed', 201, (await signStep(ona, waiverStep))?.status)
    assertEq('onboarding/the-course-is-finished', 'complete', await courseState(ona))
    assertEq('onboarding/finishing-makes-a-member-at-once', 'active', await roleOf(ona))
    assertEq('onboarding/and-the-door-opens', true, await opens(ona))
    assertEq('onboarding/a-member-who-finishes-is-not-told-to-wait', false, await waitingFlag(ona))
    const doneTap = await tapAtKiosk()
    assertEq(
      'onboarding/the-kiosk-says-nothing-once-they-finish',
      false,
      doneTap?.onboarding_waiting
    )
    assertEq('onboarding/and-gives-no-link', null, doneTap?.onboarding_link)
    // #298: and their reminders stop -- they are off the list.
    const after = (await GET('/api/admin/membership/onboarding', T)).json?.data?.waiting ?? []
    ok(
      'onboarding/a-member-who-finishes-is-off-the-list',
      !after.some((w) => w.user_id === ona.user.id)
    )

    // New wording everyone must sign again: back to waiting, door shut.
    const v2 = await POST(`/api/admin/visitors/documents/${waiver?.id}/versions`, {
      ...T,
      body: {
        title: 'Onboarding waiver',
        kind: 'required',
        body: 'Onboarding waiver. Example wording, revised.',
      },
    })
    assertEq('onboarding/new-wording-is-published', 201, v2.status, v2.text.slice(0, 200))
    assertEq('onboarding/new-wording-takes-a-member-back-to-waiting', tierName, await roleOf(ona))
    assertEq('onboarding/and-shuts-the-door', false, await opens(ona))
    assertEq('onboarding/the-new-wording-is-signed', 201, (await signStep(ona, waiverStep))?.status)
    assertEq('onboarding/signing-it-makes-a-member-again', 'active', await roleOf(ona))
    assertEq('onboarding/and-the-door-opens-again', true, await opens(ona))

    // A lapse is a lapse.
    await POST(`/api/admin/membership/users/${ona.user.id}/next-due`, {
      ...T,
      body: { next_due_at: '2020-01-01T00:00:00Z' },
    })
    await reconcile()
    assertEq('onboarding/a-lapse-is-still-a-lapse', 'historical', await roleOf(ona))
    assertEq('onboarding/and-the-door-refuses-again', false, await opens(ona))

    // Switched off, the role still named: the next cycle releases whoever the
    // gate held -- and only them: the lapsed member stays lapsed.
    const off = await setGate(false)
    assertEq('onboarding/the-gate-switches-off', 200, off.status, off.text.slice(0, 300))
    assertEq('onboarding/a-cycle-runs-with-the-gate-off', 200, (await reconcile()).status)
    assertEq('onboarding/switching-off-releases-whoever-it-held', 'active', await roleOf(early))
    assertEq('onboarding/and-their-door-opens', true, await opens(early))
    assertEq('onboarding/a-lapsed-member-is-not-released', 'historical', await roleOf(ona))
  } finally {
    await restore()
  }
}

main(async () => {
  const phase = process.argv[2]
  if (phase === 'refuse') return refusePhase()
  if (phase === 'main') return mainPhase()
  throw new Error(`onboarding.mjs wants a phase: refuse or main, not ${phase}`)
})
