// Tier: the visitor kiosk's retention sweep and holds (#256, part 5).
//
// Runs after visitors.mjs, and after run.sh has read back what that stored:
// this removes most of it. The stack's [visitors] keep_visits is 20 seconds
// and keep_signatures and keep_photos are 0, so this proves, against real
// Postgres:
//
//   * holding needs visitors.hold and a reason;
//   * past keep_visits, a sweep removes every visit not held, each leaving a
//     tombstone that says there was one and when -- and not who;
//   * a visit newer than keep_visits stays, without its signature, and says
//     when retention took it;
//   * a held visit stays whole: its signature and photo still open;
//   * the sweep is audited with who ran it, and a release lets retention
//     apply again.
//
// What this does not prove: the daily schedule. main.rs runs the same
// VisitSweep::sweep_once once a day; this runs it through the admin route.

import { main, ok, assertEq, GET, POST, DELETE, account, adminAccount, boundDevice, RUN_TAG } from './lib.mjs'

const tag = String(RUN_TAG).toLowerCase().replace(/[^a-z0-9]/g, '')
const sleep = (ms) => new Promise((r) => setTimeout(r, ms))

main(async () => {
  const admin = await adminAccount('visitors-sweep')
  const member = await account('visitors-sweep-member')
  const as = (who) => ({ token: who.token })

  const before = await GET('/api/admin/visitors/visits?limit=200', as(admin))
  const visits0 = before.json?.data ?? []
  // The other driver's names carry its own run tag (its pid), not ours.
  const keep = visits0.find((v) => v.visitor_name.startsWith('E2E Photographed '))
  ok('visitors-sweep/the-photographed-visit-is-there', !!keep, JSON.stringify(visits0.map((v) => v.visitor_name)))
  ok('visitors-sweep/there-is-something-to-sweep', visits0.length >= 4, `${visits0.length} visits`)

  // --- holding --------------------------------------------------------------
  const notHolder = await POST(`/api/admin/visitors/visits/${keep?.id}/hold`, { ...as(member), body: { reason: 'x' } })
  assertEq('visitors-sweep/a-member-cannot-hold', 403, notHolder.status, notHolder.text.slice(0, 200))
  const noReason = await POST(`/api/admin/visitors/visits/${keep?.id}/hold`, { ...as(admin), body: { reason: '  ' } })
  assertEq('visitors-sweep/a-hold-needs-a-reason', 400, noReason.status, noReason.text.slice(0, 200))
  const held = await POST(`/api/admin/visitors/visits/${keep?.id}/hold`, { ...as(admin), body: { reason: `incident ${tag}` } })
  assertEq('visitors-sweep/held', 200, held.status, held.text.slice(0, 200))
  ok('visitors-sweep/held-with-its-reason', !!held.json?.data?.held_at && held.json?.data?.hold_reason === `incident ${tag}`, held.text)

  // --- past keep_visits, then one young visit ---------------------------------
  await sleep(21_000)
  const kiosk = await POST('/api/admin/visitors/kiosks', { ...as(admin), body: { name: `Sweep kiosk ${tag}` } })
  const display = await boundDevice(admin.token, kiosk.json?.data?.id, {
    role: 'kiosk',
    name: `sweep-display-${tag}`,
    mac: '02:00:00:00:56:09',
  })
  const view = await GET('/api/visitors/kiosk', { token: display.token })
  const docs = view.json?.data?.documents ?? []
  const png = Buffer.concat([Buffer.from('89504e470d0a1a0a', 'hex'), Buffer.from('young')])
  const young = await POST('/api/visitors/kiosk/visits', {
    token: display.token,
    body: {
      name: `E2E Young ${tag}`,
      phone: '+1 555 010 0199',
      answers: docs.map((d) => ({
        version_id: d.version_id,
        sha256: d.sha256,
        answer: d.kind === 'required' ? 'agreed' : d.kind === 'choice' ? 'no' : 'shown',
      })),
      signature: png.toString('base64'),
    },
  })
  assertEq('visitors-sweep/a-young-visit', 201, young.status, young.text.slice(0, 200))
  const youngId = young.json?.data?.visit_id

  // --- the sweep ---------------------------------------------------------------
  const notSweeper = await POST('/api/admin/visitors/sweep', { ...as(member), body: {} })
  assertEq('visitors-sweep/a-member-cannot-sweep', 403, notSweeper.status)
  const swept = await POST('/api/admin/visitors/sweep', { ...as(admin), body: {} })
  assertEq('visitors-sweep/swept', 200, swept.status, swept.text.slice(0, 200))
  const counts = swept.json?.data ?? {}
  assertEq('visitors-sweep/removed-every-old-visit-not-held', visits0.length - 1, counts.visits)
  // Every visit removed had its signature, taken in the media pass before the
  // visit itself; and the young one's, whose visit stays.
  assertEq('visitors-sweep/removed-every-signature-not-held', counts.visits + 1, counts.signatures)

  const after = await GET('/api/admin/visitors/visits?limit=200', as(admin))
  const left = (after.json?.data ?? []).map((v) => v.id).sort()
  assertEq('visitors-sweep/left-the-held-and-the-young', [keep?.id, youngId].sort().join(','), left.join(','))

  const y = await GET(`/api/admin/visitors/visits/${youngId}`, as(admin))
  assertEq('visitors-sweep/young-kept-without-media', '', (y.json?.data?.media ?? []).join(','))
  ok('visitors-sweep/young-says-when-its-media-went', !!y.json?.data?.media_removed_at, y.text.slice(0, 300))
  const k = await GET(`/api/admin/visitors/visits/${keep?.id}`, as(admin))
  assertEq('visitors-sweep/held-kept-whole', 'signature,photo', (k.json?.data?.media ?? []).join(','))
  assertEq('visitors-sweep/held-media-untouched', null, k.json?.data?.media_removed_at)
  const sig = await GET(`/api/admin/visitors/visits/${keep?.id}/media/signature`, as(admin))
  assertEq('visitors-sweep/held-signature-still-opens', 200, sig.status)

  const gone = visits0.find((v) => v.id !== keep?.id)
  const goneRecord = await GET(`/api/admin/visitors/visits/${gone?.id}`, as(admin))
  assertEq('visitors-sweep/a-removed-visit-is-gone', 404, goneRecord.status)
  const removed = await GET('/api/admin/visitors/removed', as(admin))
  const stones = removed.json?.data ?? []
  ok('visitors-sweep/each-removed-visit-has-a-tombstone', visits0.filter((v) => v.id !== keep?.id).every((v) => stones.some((t) => t.visit_id === v.id && t.visited_at === v.created_at && t.reason === 'retention')), JSON.stringify(stones.slice(0, 3)))
  ok('visitors-sweep/a-tombstone-names-nobody', !JSON.stringify(stones).includes('E2E '), JSON.stringify(stones.slice(0, 2)))

  const audit = await GET('/api/admin/audit-logs?event_type=visits_swept&per_page=20', as(admin))
  ok('visitors-sweep/the-sweep-audited-with-who-ran-it', (audit.json?.data ?? []).some((r) => r.actor_id === admin.user.id && r.event_data?.visits === counts.visits), JSON.stringify(audit.json?.data?.slice?.(0, 2)))

  const released = await DELETE(`/api/admin/visitors/visits/${keep?.id}/hold`, as(admin))
  assertEq('visitors-sweep/released', 200, released.status)
  assertEq('visitors-sweep/released-has-no-hold', null, released.json?.data?.held_at)
  const swept2 = await POST('/api/admin/visitors/sweep', { ...as(admin), body: {} })
  assertEq('visitors-sweep/released-then-swept', 1, swept2.json?.data?.visits)
})
