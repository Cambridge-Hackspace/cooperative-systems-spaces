// Tier: the space's own training course (#295), the base of onboarding (#294).
//
// Before any space step exists a member's state is `no_course` (never
// `complete`); a space step is created with no tool and a tool step without one
// is refused, as are a space step naming a tool and an unknown course; the
// space's step numbers are its own; the step list filters by course and a
// tool's filter never returns a space step; a member completes the course (one
// step self-attested, one signed off by staff) and only then reads `complete`;
// a completion that has expired makes it `incomplete` again; another member's
// course is refused to a member, shown to an admin, and an unknown member is
// 404.
//
// The expiry is reached through the API, not by editing the database (the
// suite has no write path to it): the step is set to last zero days and signed
// off again, so the new completion's expiry is its own moment.
//
// What this does NOT prove: that anything is gated on the state. Nothing is in
// #295; the roles and the door rule are #297.
//
// The steps are left in place: a step with progress cannot be deleted, and the
// later onboarding stages build on a course that exists. They are numbered
// 901 and 902 so a later driver can add its own without colliding.

import { main, ok, assertEq, GET, POST, PUT, account, adminAccount } from './lib.mjs'

const overview = (token, who = 'me') => GET(`/api/training/space/overview/${who}`, { token })

// Completion updates the progress row a start creates, as the UI's own flow
// does: start, then complete. A start is not a completion, so it is not itself
// a case here.
async function startThenComplete(token, userId, stepId) {
  await POST(`/api/training/progress/${userId}/start`, {
    token,
    body: { training_step_id: stepId },
  })
  return POST(`/api/training/progress/${userId}/complete`, {
    token,
    body: { training_step_id: stepId, passed: true },
  })
}

async function step(admin, body) {
  return POST('/api/training/steps', { token: admin.token, body })
}

async function mainPhase() {
  const admin = await adminAccount('spacecourse')
  const mia = await account('spacecourse_mia')
  const max = await account('spacecourse_max')

  // No course yet. `no_course` must not read as done: a gate that took an
  // empty course for a completed one would let everybody in.
  const before = await GET('/api/training/steps?course=space', { token: admin.token })
  assertEq('spacecourse/starts-with-no-space-steps', 0, before.json?.data?.length)
  const none = await overview(mia.token)
  assertEq('spacecourse/no-course-is-not-complete', 'no_course', none.json?.data?.state)

  // A tool to tell a tool's course from the space's.
  const tool = await POST('/api/tools', {
    token: admin.token,
    body: {
      name: `E2E space-course tool ${Date.now()}`,
      category: 'other',
      requires_training: true,
    },
  })
  const toolId = tool.json?.data?.id
  ok('spacecourse/tool-created', !!toolId, tool.text.slice(0, 200))
  const toolStep = await step(admin, { tool_id: toolId, step_number: 1, step_name: 'Lathe basics' })
  assertEq('spacecourse/a-tool-step-still-works', 200, toolStep.status, toolStep.text.slice(0, 200))
  assertEq('spacecourse/a-tool-step-says-tool', 'tool', toolStep.json?.data?.course)

  // Refusals, each by name rather than by the database CHECK's 500.
  const noTool = await step(admin, { step_number: 5, step_name: 'orphan' })
  assertEq('spacecourse/a-tool-step-needs-its-tool', 400, noTool.status, noTool.text.slice(0, 200))
  const spaceWithTool = await step(admin, {
    course: 'space',
    tool_id: toolId,
    step_number: 5,
    step_name: 'both',
  })
  assertEq(
    'spacecourse/a-space-step-names-no-tool',
    400,
    spaceWithTool.status,
    spaceWithTool.text.slice(0, 200)
  )
  const door = await step(admin, { course: 'door', step_number: 5, step_name: 'door' })
  assertEq('spacecourse/an-unknown-course-is-refused', 400, door.status, door.text.slice(0, 200))

  // The course itself: one step the member confirms, one staff sign off.
  const read = await step(admin, {
    course: 'space',
    step_number: 901,
    step_name: 'Read the house rules',
    self_attestable: true,
  })
  assertEq('spacecourse/a-space-step-is-created', 200, read.status, read.text.slice(0, 200))
  assertEq('spacecourse/a-space-step-has-no-tool', null, read.json?.data?.tool_id)
  assertEq('spacecourse/a-space-step-says-space', 'space', read.json?.data?.course)
  const tour = await step(admin, {
    course: 'space',
    step_number: 902,
    step_name: 'Safety tour',
    expires_after_days: 365,
  })
  assertEq('spacecourse/a-second-space-step-is-created', 200, tour.status, tour.text.slice(0, 200))

  // The space's numbers are its own: a second 901 collides, a tool's 901 does not.
  const dup = await step(admin, { course: 'space', step_number: 901, step_name: 'again' })
  ok(
    'spacecourse/a-space-step-number-is-used-once',
    dup.status === 409 || dup.status === 400,
    `${dup.status} ${dup.text.slice(0, 200)}`
  )
  const toolSame = await step(admin, { tool_id: toolId, step_number: 901, step_name: 'tool 901' })
  assertEq(
    'spacecourse/a-tool-may-reuse-a-space-number',
    200,
    toolSame.status,
    toolSame.text.slice(0, 200)
  )

  // The step list, both ways.
  const spaceList = await GET('/api/training/steps?course=space', { token: admin.token })
  assertEq(
    'spacecourse/the-space-filter-lists-only-space-steps',
    'space,space',
    (spaceList.json?.data ?? []).map((s) => s.course).join(',')
  )
  const toolList = await GET(`/api/training/steps?tool_id=${toolId}`, { token: admin.token })
  ok(
    'spacecourse/a-tool-filter-never-lists-a-space-step',
    (toolList.json?.data ?? []).length === 2 &&
      (toolList.json?.data ?? []).every((s) => s.tool_id === toolId),
    toolList.text.slice(0, 300)
  )

  // Mia works through it.
  const started = await overview(mia.token)
  assertEq('spacecourse/an-unstarted-course-is-incomplete', 'incomplete', started.json?.data?.state)
  assertEq('spacecourse/the-overview-lists-the-space-steps', 2, started.json?.data?.steps?.length)

  const confirm = await startThenComplete(mia.token, mia.user.id, read.json?.data?.id)
  assertEq(
    'spacecourse/a-member-confirms-a-self-service-step',
    200,
    confirm.status,
    confirm.text.slice(0, 200)
  )
  const half = await overview(mia.token)
  assertEq('spacecourse/one-step-of-two-is-incomplete', 'incomplete', half.json?.data?.state)

  const selfTour = await startThenComplete(mia.token, mia.user.id, tour.json?.data?.id)
  assertEq(
    'spacecourse/a-member-cannot-sign-off-a-staff-step',
    403,
    selfTour.status,
    selfTour.text.slice(0, 200)
  )

  const signOff = await startThenComplete(admin.token, mia.user.id, tour.json?.data?.id)
  assertEq(
    'spacecourse/staff-sign-off-a-space-step',
    200,
    signOff.status,
    signOff.text.slice(0, 200)
  )
  const done = await overview(mia.token)
  assertEq('spacecourse/every-step-done-is-complete', 'complete', done.json?.data?.state)

  // Who may see whose.
  const peek = await overview(max.token, mia.user.id)
  assertEq('spacecourse/a-member-cannot-read-anothers-course', 403, peek.status)
  const asAdmin = await overview(admin.token, mia.user.id)
  assertEq('spacecourse/an-admin-reads-a-members-course', 'complete', asAdmin.json?.data?.state)
  const ghost = await overview(admin.token, '00000000-0000-4000-8000-0000000000ff')
  assertEq('spacecourse/an-unknown-member-is-404', 404, ghost.status)
  const maxOwn = await overview(max.token)
  assertEq('spacecourse/another-member-is-still-incomplete', 'incomplete', maxOwn.json?.data?.state)

  // Expiry. A completion lasting zero days has expired by the time it is read.
  const zero = await PUT(`/api/training/steps/${tour.json?.data?.id}`, {
    token: admin.token,
    body: { expires_after_days: 0 },
  })
  assertEq(
    'spacecourse/the-step-is-set-to-last-zero-days',
    200,
    zero.status,
    zero.text.slice(0, 200)
  )
  const again = await startThenComplete(admin.token, mia.user.id, tour.json?.data?.id)
  assertEq('spacecourse/staff-sign-off-again', 200, again.status, again.text.slice(0, 200))
  const expired = await overview(admin.token, mia.user.id)
  assertEq(
    'spacecourse/an-expired-step-makes-it-incomplete',
    'incomplete',
    expired.json?.data?.state
  )
  const tourNow = (expired.json?.data?.steps ?? []).find((x) => x.step?.step_number === 902)
  assertEq(
    'spacecourse/the-expired-step-still-reads-completed',
    'completed',
    tourNow?.user_progress?.status
  )

  // Leave the course as later drivers expect it: a step that expires the
  // moment it is signed off is one nobody can finish, and onboarding.mjs
  // finishes the course as it stands.
  const restored = await PUT(`/api/training/steps/${tour.json?.data?.id}`, {
    token: admin.token,
    body: { expires_after_days: 365 },
  })
  assertEq(
    'spacecourse/the-step-lasts-a-year-again',
    365,
    restored.json?.data?.expires_after_days,
    restored.text.slice(0, 200)
  )
}

main(mainPhase)
