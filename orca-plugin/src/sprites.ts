// Pixel dwarves, drawn in the panel: a 20×20 grid per frame, one look per dwarf name (hat,
// beard, skin), the coat in its agent's colour, and a pose per state. Frames are cached as
// small canvases and scaled up with smoothing off.
import type { DwarfState } from './protocol'

export const GRID = 20

const SKIN = ['#f1c7a5', '#e0ac85', '#c68a62', '#9b6748']
const BEARD = ['#d9d2c5', '#a86b3c', '#5a3a24', '#c9432c', '#e3b04b', '#2b2522', '#8c8c8c']
const COAT: Record<string, string> = { claude: '#c96442', codex: '#4f6fd6' }
const COAT_PLAIN = '#5f8f4e'
const INK = '#1d1a1a'
const IRON = '#8b929c'
const IRON_DARK = '#5d636b'
const WOOD = '#8a5a33'
const BONE = '#e8e0cc'
const PANTS = '#4a3b30'
const BOOTS = '#2a211b'
const BELT = '#6b4a2a'
const GOLD = '#e0b44c'

export function hash(text: string): number {
  let h = 2166136261
  for (let i = 0; i < text.length; i++) h = Math.imul(h ^ text.charCodeAt(i), 16777619)
  return h >>> 0
}

function shade(hex: string, amount: number): string {
  const n = parseInt(hex.slice(1), 16)
  const f = (c: number) => Math.max(0, Math.min(255, Math.round(c * (1 + amount))))
  const [r, g, b] = [f(n >> 16), f((n >> 8) & 255), f(n & 255)]
  return `#${((r << 16) | (g << 8) | b).toString(16).padStart(6, '0')}`
}

type Look = {
  skin: string
  beard: string
  hat: 'helm' | 'hood' | 'hair'
  horns: boolean
  longBeard: boolean
  coat: string
}

export function look(name: string, agent: string | null): Look {
  const h = hash(name)
  return {
    skin: SKIN[h % SKIN.length],
    beard: BEARD[(h >>> 3) % BEARD.length],
    hat: (['helm', 'hood', 'hair'] as const)[(h >>> 7) % 3],
    horns: ((h >>> 9) & 3) === 0,
    longBeard: ((h >>> 11) & 1) === 1,
    coat: (agent && COAT[agent]) || COAT_PLAIN
  }
}

/** Draws one frame of a dwarf into a GRID×GRID canvas context. */
function paint(g: CanvasRenderingContext2D, l: Look, state: DwarfState, frame: number) {
  const rect = (x: number, y: number, w: number, h: number, c: string) => {
    g.fillStyle = c
    g.fillRect(x + 2, y, w, h)
  }
  const px = (x: number, y: number, c: string) => rect(x, y, 1, 1, c)
  const coatDark = shade(l.coat, -0.3)
  const resting = state === 'resting'
  // A dwarf at work bobs with its swing; one waiting on Karl hops.
  const lift = state === 'needs' && frame === 1 ? -1 : 0
  const y0 = 1 + lift

  // Boots and legs.
  rect(3, y0 + 17, 4, 2, BOOTS)
  rect(9, y0 + 17, 4, 2, BOOTS)
  rect(4, y0 + 15, 3, 2, PANTS)
  rect(9, y0 + 15, 3, 2, PANTS)
  // Body and belt.
  rect(3, y0 + 9, 10, 5, l.coat)
  rect(3, y0 + 13, 10, 1, coatDark)
  rect(3, y0 + 14, 10, 1, BELT)
  rect(7, y0 + 14, 2, 1, GOLD)
  // Arms. The left one waves while the dwarf waits on Karl.
  if (state === 'needs') {
    const up = frame === 0 ? 0 : 1
    rect(1, y0 + 6 + up, 2, 4, l.coat)
    rect(1, y0 + 5 + up, 2, 1, l.skin)
  } else {
    rect(1, y0 + 10, 2, 4, l.coat)
    rect(1, y0 + 14, 2, 1, l.skin)
  }
  // The right arm holds the hammer: raised and struck while working, on the shoulder otherwise.
  if (state === 'working' && frame === 0) {
    rect(13, y0 + 7, 2, 4, l.coat)
    rect(13, y0 + 6, 2, 1, l.skin)
    rect(14, y0 + 1, 1, 5, WOOD)
    rect(12, y0 - 1, 5, 3, IRON)
    rect(12, y0 + 1, 5, 1, IRON_DARK)
  } else if (state === 'working') {
    rect(13, y0 + 10, 2, 3, l.coat)
    rect(13, y0 + 13, 2, 1, l.skin)
    rect(15, y0 + 13, 2, 1, WOOD)
    rect(16, y0 + 12, 2, 4, IRON)
    rect(16, y0 + 15, 2, 1, IRON_DARK)
  } else {
    rect(13, y0 + 10, 2, 4, l.coat)
    rect(13, y0 + 14, 2, 1, l.skin)
    if (!resting) {
      rect(14, y0 + 6, 1, 8, WOOD)
      rect(13, y0 + 4, 3, 2, IRON)
    }
  }
  // Face.
  rect(5, y0 + 4, 6, 5, l.skin)
  const closed = resting || (state === 'done' && frame === 1)
  if (closed) {
    rect(6, y0 + 6, 1, 1, shade(l.skin, -0.45))
    rect(9, y0 + 6, 1, 1, shade(l.skin, -0.45))
  } else {
    px(6, y0 + 6, INK)
    px(9, y0 + 6, INK)
  }
  rect(7, y0 + 7, 2, 1, shade(l.skin, -0.2))
  // Beard over the chest.
  rect(5, y0 + 8, 6, 1, l.beard)
  rect(4, y0 + 9, 8, 2, l.beard)
  rect(5, y0 + 11, 6, 1, l.beard)
  rect(6, y0 + 12, 4, 1, l.beard)
  if (l.longBeard) rect(7, y0 + 13, 2, 1, l.beard)
  px(7, y0 + 8, shade(l.beard, -0.35))
  px(8, y0 + 8, shade(l.beard, -0.35))
  // Headgear.
  if (l.hat === 'helm') {
    rect(6, y0 + 0, 4, 1, IRON)
    rect(5, y0 + 1, 6, 2, IRON)
    rect(4, y0 + 3, 8, 1, IRON_DARK)
    px(7, y0 + 1, '#c3c8cf')
    if (l.horns) {
      px(3, y0 + 2, BONE)
      px(2, y0 + 1, BONE)
      px(12, y0 + 2, BONE)
      px(13, y0 + 1, BONE)
    }
  } else if (l.hat === 'hood') {
    rect(5, y0 + 0, 6, 1, coatDark)
    rect(4, y0 + 1, 8, 3, coatDark)
    rect(4, y0 + 4, 1, 5, coatDark)
    rect(11, y0 + 4, 1, 5, coatDark)
    px(12, y0 + 2, coatDark)
    px(13, y0 + 3, coatDark)
  } else {
    rect(5, y0 + 2, 6, 2, l.skin)
    rect(4, y0 + 3, 1, 3, l.beard)
    rect(11, y0 + 3, 1, 3, l.beard)
    rect(5, y0 + 4, 6, 1, l.beard)
    rect(6, y0 + 4, 4, 1, l.skin)
    px(5, y0 + 5, shade(l.beard, -0.3))
    px(10, y0 + 5, shade(l.beard, -0.3))
  }
}

const cache = new Map<string, HTMLCanvasElement>()

/** One cached frame: a GRID×GRID canvas. */
export function sprite(name: string, agent: string | null, state: DwarfState, frame: number) {
  const key = `${name}|${agent}|${state}|${frame}`
  let canvas = cache.get(key)
  if (!canvas) {
    canvas = document.createElement('canvas')
    canvas.width = GRID
    canvas.height = GRID
    paint(canvas.getContext('2d')!, look(name, agent), state, frame)
    cache.set(key, canvas)
  }
  return canvas
}

/** Two-frame poses; working dwarves swing faster than the others breathe. */
export function frameAt(state: DwarfState, now: number, seed: number): number {
  const period = state === 'working' ? 420 : state === 'needs' ? 500 : 1800
  const blink = state === 'done' || state === 'resting' ? 140 : period / 2
  const t = (now + (seed % period)) % period
  return state === 'done' || state === 'resting' ? (t < blink ? 1 : 0) : t < period / 2 ? 0 : 1
}

const FIRST = ['Bram', 'Tova', 'Orrin', 'Dagna', 'Hilda', 'Korin', 'Runa', 'Thrain', 'Edda', 'Gorm', 'Sigrun', 'Balin', 'Ylva', 'Durik', 'Asta', 'Fenn', 'Marta', 'Odvar', 'Inga', 'Torvi']
const PART_A = ['Stone', 'Iron', 'Cinder', 'Deep', 'Ember', 'Granite', 'Copper', 'Rune', 'Thread', 'Anvil', 'Coal', 'Silver', 'Frost', 'Ash']
const PART_B = ['ledger', 'hall', 'wright', 'forge', 'delve', 'helm', 'mantle', 'loom', 'shaft', 'brand', 'vault', 'beard', 'hammer', 'reach']

/** A dwarf-flavoured name not already taken. */
export function suggestName(taken: Set<string>): string {
  for (let i = 0; i < 50; i++) {
    const pick = <T,>(list: T[]) => list[Math.floor(Math.random() * list.length)]
    const name = `${pick(FIRST)} ${pick(PART_A)}${pick(PART_B)}`
    if (!taken.has(name)) return name
  }
  return `Dwarf ${taken.size + 1}`
}
