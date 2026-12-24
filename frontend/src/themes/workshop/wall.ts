/**
 * The workshop theme's wall: circuit traces behind the page, with a soft
 * current running along them (#305).
 *
 * Design rules from the approved reference: nothing on the wall is random.
 * The traces come from a fixed seed, sit on one grid, and pulses start on a
 * fixed cadence in a fixed order. Colours are the theme's own (`--ws-*` in
 * skin.css), read once when the wall is drawn.
 *
 * Motion stops -- the loop is not even scheduled -- when the device asks for
 * reduced motion or the person switches it off (utils/motion.ts); the traces
 * stay, still.
 */
import { motionAllowed } from '@/utils/motion'

/** Grid pitch, px. Every trace corner sits on it. */
export const GRID = 32
/** One pulse starts this often, ms. */
export const BEAT_MS = 1400
/** At most this many pulses run at once. */
export const MAX_PULSES = 4
/** Pulse speed, px per second. */
const SPEED = 80

/** A small deterministic generator (an LCG): same seed, same wall. */
export function seeded(seed: number): () => number {
  let s = seed >>> 0
  return () => {
    s = (Math.imul(s, 1664525) + 1013904223) >>> 0
    return s / 4294967296
  }
}

type Point = readonly [number, number]
export interface Trace {
  pts: Point[]
  len: number
}

const DIRS: readonly Point[] = [
  [1, 0],
  [1, 1],
  [0, 1],
  [-1, 1],
  [-1, 0],
  [-1, -1],
  [0, -1],
  [1, -1],
]

/** The traces for a wall of this size: grid-aligned, from a fixed seed. */
export function layTraces(width: number, height: number, seed = 0x5eed): Trace[] {
  const r = seeded(seed)
  const traces: Trace[] = []
  const count = Math.round((width * height) / 30000)
  for (let i = 0; i < count; i++) {
    let x = Math.floor((r() * width) / GRID) * GRID
    let y = Math.floor((r() * height) / GRID) * GRID
    let d = Math.floor(r() * 4) * 2
    const pts: Point[] = [[x, y]]
    const legs = 3 + Math.floor(r() * 4)
    for (let s = 0; s < legs; s++) {
      const step = (1 + Math.floor(r() * 3)) * GRID
      const [dx, dy] = DIRS[d] ?? [1, 0]
      x += dx * step
      y += dy * step
      pts.push([x, y])
      d = (d + (r() < 0.5 ? 1 : 7)) % 8
    }
    let len = 0
    for (let k = 1; k < pts.length; k++) {
      const [px, py] = pts[k - 1] ?? [0, 0]
      const [qx, qy] = pts[k] ?? [0, 0]
      len += Math.hypot(qx - px, qy - py)
    }
    traces.push({ pts, len })
  }
  return traces
}

/** The point a fraction `f` of the way along a trace. */
export function along(t: Trace, f: number): Point {
  let want = f * t.len
  for (let k = 1; k < t.pts.length; k++) {
    const [px, py] = t.pts[k - 1] ?? [0, 0]
    const [qx, qy] = t.pts[k] ?? [0, 0]
    const l = Math.hypot(qx - px, qy - py)
    if (want <= l) {
      const u = l === 0 ? 0 : want / l
      return [px + (qx - px) * u, py + (qy - py) * u]
    }
    want -= l
  }
  return t.pts[t.pts.length - 1] ?? [0, 0]
}

/** The order pulses visit traces in: a fixed shuffle, so it never looks like a scan. */
export function pulseOrder(count: number, seed = 0xc0ffee): number[] {
  const o = seeded(seed)
  const order = Array.from({ length: count }, (_, i) => i)
  for (let i = order.length - 1; i > 0; i--) {
    const j = Math.floor(o() * (i + 1))
    const a = order[i] ?? 0
    order[i] = order[j] ?? 0
    order[j] = a
  }
  return order
}

function themeColour(name: string, fallback: string): string {
  const v = getComputedStyle(document.documentElement).getPropertyValue(name).trim()
  return v || fallback
}

/** Mount the wall; returns what removes it. */
export function installWorkshopWall(): () => void {
  const cv = document.createElement('canvas')
  const ctx = cv.getContext('2d')
  const base = document.createElement('canvas')
  const b = base.getContext('2d')
  // No 2D canvas (an old browser, a test DOM): the theme still applies, the
  // wall is simply absent.
  if (!ctx || !b) return () => {}

  cv.id = 'ws-wall'
  cv.setAttribute('aria-hidden', 'true')
  document.body.prepend(cv)

  const calm = window.matchMedia('(prefers-reduced-motion: reduce)')
  let traces: Trace[] = []
  let order: number[] = []
  let pulses: { t: Trace; t0: number; dur: number }[] = []
  let next = 0
  let last = 0
  let raf = 0
  let colours = { trace: '', pad: '', ground: '', core: '', glow: '' }
  const dpr = () => Math.min(2, window.devicePixelRatio || 1)

  const paint = () => {
    const W = window.innerWidth
    const H = window.innerHeight
    cv.width = base.width = W * dpr()
    cv.height = base.height = H * dpr()
    colours = {
      trace: themeColour('--ws-trace', 'transparent'),
      pad: themeColour('--ws-pad', 'transparent'),
      ground: themeColour('--ws-ground', 'transparent'),
      core: themeColour('--ws-pulse-core', 'transparent'),
      glow: themeColour('--ws-pulse', 'transparent'),
    }
    traces = layTraces(W, H)
    order = pulseOrder(traces.length)
    pulses = []
    b.setTransform(dpr(), 0, 0, dpr(), 0, 0)
    b.clearRect(0, 0, W, H)
    b.lineCap = 'round'
    b.lineJoin = 'round'
    for (const { pts } of traces) {
      b.strokeStyle = colours.trace
      b.lineWidth = 2
      b.beginPath()
      pts.forEach(([px, py], k) => (k ? b.lineTo(px, py) : b.moveTo(px, py)))
      b.stroke()
      for (const end of [pts[0], pts[pts.length - 1]]) {
        if (!end) continue
        b.fillStyle = colours.pad
        b.beginPath()
        b.arc(end[0], end[1], 4.5, 0, Math.PI * 2)
        b.fill()
        b.fillStyle = colours.ground
        b.beginPath()
        b.arc(end[0], end[1], 1.8, 0, Math.PI * 2)
        b.fill()
      }
    }
    draw(performance.now())
  }

  const draw = (now: number) => {
    ctx.setTransform(1, 0, 0, 1, 0, 0)
    ctx.clearRect(0, 0, cv.width, cv.height)
    ctx.drawImage(base, 0, 0)
    ctx.setTransform(dpr(), 0, 0, dpr(), 0, 0)
    for (const p of pulses) {
      const f = (now - p.t0) / p.dur
      const [x, y] = along(p.t, f)
      // Brightest mid-trace, gone at both ends.
      ctx.globalAlpha = Math.sin(Math.PI * f)
      const g = ctx.createRadialGradient(x, y, 0, x, y, 18)
      g.addColorStop(0, colours.core)
      g.addColorStop(0.35, colours.glow)
      g.addColorStop(1, 'transparent')
      ctx.fillStyle = g
      ctx.beginPath()
      ctx.arc(x, y, 18, 0, Math.PI * 2)
      ctx.fill()
    }
    ctx.globalAlpha = 1
  }

  const frame = (now: number) => {
    raf = 0
    if (!motionAllowed()) {
      pulses = []
      draw(now)
      return
    }
    if (order.length && now - last > BEAT_MS && pulses.length < MAX_PULSES) {
      const t = traces[order[next++ % order.length] ?? 0]
      if (t) pulses.push({ t, t0: now, dur: (t.len / SPEED) * 1000 })
      last = now
    }
    pulses = pulses.filter((p) => now - p.t0 < p.dur)
    draw(now)
    raf = requestAnimationFrame(frame)
  }

  /** Start the loop if motion is allowed and it is not already running. */
  const wake = () => {
    if (!raf) raf = requestAnimationFrame(frame)
  }

  let resizeTimer = 0
  const onResize = () => {
    window.clearTimeout(resizeTimer)
    resizeTimer = window.setTimeout(paint, 150)
  }
  const motionWatch = new MutationObserver(wake)
  motionWatch.observe(document.documentElement, {
    attributes: true,
    attributeFilter: ['data-motion'],
  })
  calm.addEventListener('change', wake)
  window.addEventListener('resize', onResize)
  paint()
  wake()

  return () => {
    if (raf) cancelAnimationFrame(raf)
    window.clearTimeout(resizeTimer)
    window.removeEventListener('resize', onResize)
    calm.removeEventListener('change', wake)
    motionWatch.disconnect()
    cv.remove()
  }
}
