// The `stripe-link` import's fixtures and its request-log oracle.
//
// `stripe-link` links the space's existing Stripe subscribers to their CS:S
// accounts. It is an operator tool, so the `stripe` stage runs it, from the
// shell, against this stack's own database and the fake Stripe; this driver
// only builds the world it runs in and reads back what it sent. Phases, one
// per invocation:
//
//   setup  -- accounts through the API (one with a confirmed added address,
//             one with an unconfirmed one), seven subscriptions in the fake
//             Stripe, a payer name on one customer's charges; then a manifest
//             of who is who for the stage to assert the database against.
//   move   -- between commits: one subscription falls past_due, and one
//             linked customer's address moves to another account.
//   check  -- every request the import made: GETs only, every one naming the
//             API version, and payer names looked up only where needed.
//
// Names are built from letters only: the import compares names word by word
// with digits dropped, so a numeric run tag would make this run's accounts
// look like every earlier run's.

import { readdirSync, readFileSync, statSync, writeFileSync } from 'node:fs'
import { join } from 'node:path'

import { assertEq, main, ok, GET, POST, RUN_TAG, PASSWORD, login, tokenOf } from './lib.mjs'

const SINK = process.env.CSS_STRIPE_SINK_URL ?? 'http://127.0.0.1:4391'
const DIR = process.env.CSS_STACK_DIR ?? '/stack'
const STATE = `${DIR}/stripelink-state.json`
const MANIFEST = `${DIR}/stripelink-manifest.env`
const phase = process.argv[2] ?? 'setup'

// The letters this run's names and Stripe ids carry. Setup derives them
// from RUN_TAG and records them; every later phase reads them back. RUN_TAG
// falls back to the driver's pid, which is the same in every container but
// differs per process on a host (CI's external provisioning), so a later
// phase deriving its own would address another run's subscriptions.
const L =
  phase === 'setup'
    ? [...String(RUN_TAG)]
        .map((c) => (/[0-9]/.test(c) ? 'abcdefghij'[Number(c)] : c.toLowerCase()))
        .join('')
        .replace(/[^a-z]/g, '')
    : JSON.parse(readFileSync(STATE, 'utf8')).tag

async function sink(path, body) {
  const r = await fetch(`${SINK}${path}`, {
    method: 'POST',
    headers: { 'content-type': 'application/json' },
    body: JSON.stringify(body),
  })
  if (!r.ok) throw new Error(`sink ${path} -> ${r.status}`)
}

async function person(kind, fullName, email) {
  const username = `e2e_sl${kind}_${RUN_TAG}`
  const reg = await POST('/api/auth/register', { body: { username, email, password: PASSWORD, full_name: fullName } })
  if (reg.status !== 200 && reg.status !== 201) {
    throw new Error(`register ${username} -> ${reg.status}: ${reg.text.slice(0, 300)}`)
  }
  const li = await login(username)
  if (li.status !== 200) throw new Error(`login ${username} -> ${li.status}`)
  return { id: li.json.data.user.id, email, token: tokenOf(li) }
}

// The sink's messages written at or after `since` (ms), oldest first. Only
// these: the mail directory outlives a run, the sink numbers its files from
// 0001 again when it restarts, and in a container RUN_TAG is the driver's
// pid, which is the same every run -- so an earlier run's message to the same
// address can sort after this run's and carry a token that is long spent.
function messagesSince(since) {
  const dir = join(DIR, 'mail')
  let names
  try {
    names = readdirSync(dir).filter((n) => n.endsWith('.eml'))
  } catch {
    return []
  }
  return names
    .map((n) => ({ n, at: statSync(join(dir, n)).mtimeMs }))
    .filter((m) => m.at >= since)
    .sort((a, b) => a.at - b.at || a.n.localeCompare(b.n))
    .map((m) => readFileSync(join(dir, m.n), 'utf8'))
}

async function confirmToken(addr, since) {
  const deadline = Date.now() + 8000
  for (;;) {
    const m = messagesSince(since)
      .filter((t) => t.includes(`X-Sink-Rcpt-To: <${addr}>`))
      .pop()
    if (m) {
      const text = m.replace(/=\r?\n/g, '').replace(/=([0-9A-Fa-f]{2})/g, (_, h) => String.fromCharCode(parseInt(h, 16)))
      const t = text.match(/[?&]token=([0-9a-f]+)/)
      if (t) return t[1]
    }
    if (Date.now() > deadline) return null
    await new Promise((r) => setTimeout(r, 100))
  }
}

async function addEmail(who, addr) {
  const r = await POST(`/api/users/${who.id}/emails`, {
    token: who.token,
    body: { email: addr, current_password: PASSWORD },
  })
  if (r.status !== 200) throw new Error(`add ${addr} -> ${r.status}: ${r.text.slice(0, 200)}`)
}

function sub(n, status, customer, price = `price_sl_${L}`) {
  return sink('/_control/subscription', {
    id: `sub_sl${n}_${L}`,
    status,
    customer: { id: `cus_sl${n}_${L}`, object: 'customer', email: customer.email ?? null, name: customer.name ?? null },
    price,
    unit_amount: 7500,
  })
}

await main(async () => {
  if (phase === 'setup') {
    // A clean list: only these seven subscriptions, and a request log that
    // starts with the import's first run.
    await sink('/_control/reset', {})

    const linda = await person('linda', `Linda Link${L}`, `linda.${L}@e2e.invalid`)
    const vera = await person('vera', `Vera Verified${L}`, `vera.${L}@e2e.invalid`)
    const uma = await person('uma', `Uma Unconfirmed${L}`, `uma.${L}@e2e.invalid`)
    const mona = await person('mona', `Mona Mailbox${L}`, `mona${L}@e2e.invalid`)
    const pat = await person('pat', `Patricia Payer${L}`, `pat.${L}@e2e.invalid`)
    const gus = await person('gus', `Gus Grace${L}`, `gus.${L}@e2e.invalid`)
    const hal = await person('hal', `Hal Holder${L}`, `hal.${L}@e2e.invalid`)
    const ivy = await person('ivy', `Ivy Inheritor${L}`, `ivy.${L}@e2e.invalid`)

    // Vera pays from an address she added and confirmed; Uma from one she
    // added and never confirmed.
    const veraPays = `vera.pays.${L}@other.invalid`
    // A second's slack below the request: file times are whole seconds on
    // some filesystems.
    const asked = Date.now() - 1000
    await addEmail(vera, veraPays)
    const token = await confirmToken(veraPays, asked)
    ok('stripelink/fixture-confirmation-arrived', !!token, `no confirmation mail for ${veraPays}`)
    if (token) {
      const v = await POST('/api/auth/email/verify', { body: { token } })
      assertEq('stripelink/fixture-added-address-confirmed', 200, v.status, v.text.slice(0, 200))
    }
    const umaPays = `uma.pays.${L}@other.invalid`
    await addEmail(uma, umaPays)

    // 1: the sign-in address, in another case. 2: a confirmed added address.
    // 3: an unconfirmed added address. 4: the same mailbox at another
    // domain. 5: no customer name; the payer's name is on a charge.
    // 6: past_due. 7: linked now, moved to Ivy's address later.
    await sub(1, 'active', { email: `LINDA.${L.toUpperCase()}@E2E.INVALID` })
    await sub(2, 'active', { email: veraPays })
    await sub(3, 'active', { email: umaPays })
    await sub(4, 'active', { email: `mona${L}@elsewhere.invalid`, name: `Someone Else${L}` })
    await sub(5, 'active', { email: `stranger.${L}@nowhere.invalid` })
    await sink('/_control/charge', { customer: `cus_sl5_${L}`, name: `Patricia Payer${L}` })
    await sub(6, 'past_due', { email: gus.email })
    await sub(7, 'active', { email: hal.email })

    const ids = { linda, vera, uma, mona, pat, gus, hal, ivy }
    writeFileSync(STATE, JSON.stringify({ tag: L, ivy: ivy.email, hal: hal.email }))
    const lines = [`tag=${L}`]
    for (const [k, v] of Object.entries(ids)) lines.push(`${k}=${v.id}`)
    writeFileSync(MANIFEST, lines.join('\n') + '\n')
    record_ok('stripelink/manifest-written')
  } else if (phase === 'move') {
    const st = JSON.parse(readFileSync(STATE, 'utf8'))
    await sub(1, 'past_due', { email: `LINDA.${L.toUpperCase()}@E2E.INVALID` })
    await sub(7, 'active', { email: st.ivy })
    record_ok('stripelink/moved')
  } else if (phase === 'check') {
    const runs = Number(process.argv[3] ?? '0')
    const r = await fetch(`${SINK}/_control/requests`)
    const all = (await r.json()).requests ?? []
    // The import's own paths. The server's renewal poll also reads
    // /v1/invoices from this sink; it is not the subject here.
    const mine = all.filter((q) => q.path === '/v1/subscriptions' || q.path === '/v1/charges')
    ok('stripelink/import-made-requests', mine.length > 0, 'the sink saw no request from the import')
    const notGet = all.filter((q) => q.method !== 'GET')
    assertEq('stripelink/nothing-but-gets-reached-stripe', '[]', JSON.stringify(notGet))
    const unversioned = mine.filter((q) => q.stripe_version !== '2022-11-15')
    assertEq('stripelink/every-import-request-names-the-api-version', '[]', JSON.stringify(unversioned))
    // Names are looked up only for an unmatched customer with none of its
    // own: subscriptions 3 and 5, once per run. Not 4 (it has a name), and
    // not any that matched.
    assertEq(
      'stripelink/payer-names-looked-up-only-where-needed',
      2 * runs,
      mine.filter((q) => q.path === '/v1/charges').length,
    )
  }
})

function record_ok(name) {
  ok(name, true)
}
