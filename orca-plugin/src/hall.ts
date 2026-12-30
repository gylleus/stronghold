// The Clan panel. Everything is drawn here: the worker only sends the clan (a few KB of JSON)
// when it changes, so hovering, clicking and the animation never wait on anything.
import type { Clan, Dwarf, DwarfState, Project } from './protocol'
import { GRID, frameAt, hash, sprite, suggestName } from './sprites'

const HALL_CSS_HEIGHT = 132
/** Art pixels per CSS pixel in the hall. */
const ART_SCALE = 3
const SPACING = 26
const FLOOR = 10
const TICK_MS = 100

const hallCanvas = document.getElementById('hall') as HTMLCanvasElement
const hall = hallCanvas.getContext('2d')!
const art = document.createElement('canvas')
const artCtx = art.getContext('2d')!
const list = document.getElementById('list')!
const counts = document.getElementById('counts')!
const errorBox = document.getElementById('error')!
const tip = document.getElementById('tip')!
const composer = document.getElementById('composer') as HTMLFormElement
const to = document.getElementById('to')!
const text = document.getElementById('text') as HTMLInputElement
const send = document.getElementById('send') as HTMLButtonElement
const spawnForm = document.getElementById('spawn') as HTMLFormElement
const projectSelect = document.getElementById('project') as HTMLSelectElement
const agentSelect = document.getElementById('agent') as HTMLSelectElement
const nameInput = document.getElementById('dwarfName') as HTMLInputElement
const promptInput = document.getElementById('prompt') as HTMLTextAreaElement
const startButton = document.getElementById('start') as HTMLButtonElement

let clan: Clan = { dwarves: [] }
let selectedId: string | null = null
let showResting = false
let placed: { dwarf: Dwarf; x: number; y: number }[] = []
let hoverId: string | null = null
let artWidth = 0
let artHeight = 0

const LABEL: Record<DwarfState, string> = {
  needs: 'Needs you',
  working: 'Working',
  done: 'Finished',
  resting: 'Resting'
}

function age(since: number | null): string {
  if (!since) return ''
  const s = Math.max(0, (Date.now() - since) / 1000)
  if (s < 60) return 'now'
  if (s < 3600) return `${Math.floor(s / 60)}m`
  if (s < 86400) return `${Math.floor(s / 3600)}h`
  return `${Math.floor(s / 86400)}d`
}

function line(d: Dwarf): string {
  if (d.state === 'needs') return d.said ?? 'Waiting on you.'
  if (d.state === 'working') return d.doing ?? d.asked ?? 'Working…'
  if (d.state === 'done') return d.said ?? d.asked ?? 'At its prompt.'
  return d.branch ?? ''
}

// --- The hall ---------------------------------------------------------------------------

function fitHall() {
  const dpr = window.devicePixelRatio || 1
  const width = Math.max(1, hallCanvas.clientWidth)
  hallCanvas.width = Math.round(width * dpr)
  hallCanvas.height = Math.round(HALL_CSS_HEIGHT * dpr)
  artWidth = Math.ceil(width / ART_SCALE)
  artHeight = Math.ceil(HALL_CSS_HEIGHT / ART_SCALE)
  art.width = artWidth
  art.height = artHeight
}

function drawWall(g: CanvasRenderingContext2D, now: number) {
  const floorTop = artHeight - FLOOR
  g.fillStyle = '#2b2830'
  g.fillRect(0, 0, artWidth, floorTop)
  for (let y = 0; y < floorTop; y += 5) {
    const offset = (y / 5) % 2 ? 4 : 0
    for (let x = -offset; x < artWidth; x += 9) {
      const tone = hash(`${x},${y}`) % 3
      g.fillStyle = ['#35313b', '#322e37', '#383440'][tone]
      g.fillRect(x, y, 8, 4)
      g.fillStyle = '#3f3a47'
      g.fillRect(x, y, 8, 1)
    }
  }
  // Floor planks.
  g.fillStyle = '#4a3b2c'
  g.fillRect(0, floorTop, artWidth, FLOOR)
  g.fillStyle = '#3a2e23'
  g.fillRect(0, floorTop, artWidth, 1)
  for (let x = 0; x < artWidth; x += 14) g.fillRect(x + ((x / 14) % 2) * 5, floorTop + 4, 1, FLOOR - 4)
  g.fillRect(0, floorTop + 4, artWidth, 1)
  // Torches, flickering.
  for (let x = 18; x < artWidth; x += 52) {
    const flick = hash(`${x}:${Math.floor(now / 140)}`) % 3
    const glow = g.createRadialGradient(x + 1, 9, 1, x + 1, 9, 16)
    glow.addColorStop(0, 'rgba(244,168,58,0.28)')
    glow.addColorStop(1, 'rgba(244,168,58,0)')
    g.fillStyle = glow
    g.fillRect(x - 16, -7, 34, 34)
    g.fillStyle = '#5a4632'
    g.fillRect(x, 11, 3, 5)
    g.fillStyle = '#7a6046'
    g.fillRect(x - 1, 10, 5, 1)
    g.fillStyle = '#f4a83a'
    g.fillRect(x, 7 - (flick === 0 ? 1 : 0), 3, 3)
    g.fillStyle = '#f7d26b'
    g.fillRect(x + (flick === 2 ? 0 : 1), 6 + (flick === 1 ? 1 : 0), 1, 2)
  }
}

function drawBubble(g: CanvasRenderingContext2D, x: number, y: number) {
  g.fillStyle = '#f3efe6'
  g.fillRect(x, y, 5, 7)
  g.fillRect(x + 1, y + 7, 2, 1)
  g.fillStyle = '#e0a84a'
  g.fillRect(x + 2, y + 1, 1, 3)
  g.fillRect(x + 2, y + 5, 1, 1)
}

function drawHall(now: number) {
  if (!artWidth) fitHall()
  const g = artCtx
  g.imageSmoothingEnabled = false
  drawWall(g, now)
  const floorTop = artHeight - FLOOR
  const live = clan.dwarves.filter((d) => d.state !== 'resting')
  const spacing = Math.max(12, Math.min(SPACING, (artWidth - 10) / Math.max(1, live.length)))
  placed = []
  live.forEach((d, i) => {
    const x = Math.round(4 + i * spacing)
    const y = floorTop - GRID + 2
    const seed = hash(d.id)
    const frame = frameAt(d.state, now, seed)
    if (d.state === 'working') {
      // An anvil under the hammer, sparks when it strikes.
      g.fillStyle = '#4b5057'
      g.fillRect(x + 16, floorTop - 3, 5, 2)
      g.fillRect(x + 17, floorTop - 1, 3, 1)
      if (frame === 1) {
        g.fillStyle = '#f7d26b'
        g.fillRect(x + 21, floorTop - 6, 1, 1)
        g.fillRect(x + 15, floorTop - 7, 1, 1)
        g.fillStyle = '#f4a83a'
        g.fillRect(x + 20, floorTop - 8, 1, 1)
      }
    }
    if (d.id === selectedId || d.id === hoverId) {
      g.fillStyle = d.id === selectedId ? 'rgba(224,168,74,0.35)' : 'rgba(255,255,255,0.12)'
      g.fillRect(x + 2, floorTop + 1, 16, 2)
    }
    g.drawImage(sprite(d.name, d.agent, d.state, frame), x, y)
    if (d.state === 'needs') drawBubble(g, x + 7, y - 9 + (frame === 1 ? -1 : 0))
    placed.push({ dwarf: d, x, y })
  })
  if (!live.length) {
    g.fillStyle = 'rgba(232,230,227,0.45)'
    g.font = '5px monospace'
    g.fillText('The hall is quiet.', 6, floorTop - 6)
  }
  hall.imageSmoothingEnabled = false
  hall.drawImage(art, 0, 0, artWidth * ART_SCALE * (window.devicePixelRatio || 1), artHeight * ART_SCALE * (window.devicePixelRatio || 1))
}

function hit(event: MouseEvent): Dwarf | null {
  const rect = hallCanvas.getBoundingClientRect()
  const ax = (event.clientX - rect.left) / ART_SCALE
  const ay = (event.clientY - rect.top) / ART_SCALE
  // Last drawn is on top.
  for (let i = placed.length - 1; i >= 0; i--) {
    const p = placed[i]
    if (ax >= p.x + 2 && ax < p.x + 18 && ay >= p.y - 9 && ay < p.y + GRID) return p.dwarf
  }
  return null
}

hallCanvas.addEventListener('mousemove', (event) => {
  const d = hit(event)
  hoverId = d?.id ?? null
  hallCanvas.style.cursor = d ? 'pointer' : 'default'
  if (d) {
    tip.textContent = `${d.name} · ${LABEL[d.state]}${d.since ? ` ${age(d.since)}` : ''}`
    tip.style.display = 'block'
    tip.style.left = `${Math.min(event.clientX + 10, window.innerWidth - tip.offsetWidth - 4)}px`
    tip.style.top = `${event.clientY + 14}px`
  } else {
    tip.style.display = 'none'
  }
})
hallCanvas.addEventListener('mouseleave', () => {
  hoverId = null
  tip.style.display = 'none'
})
hallCanvas.addEventListener('click', (event) => {
  const d = hit(event)
  if (d) select(d.id, true)
})
hallCanvas.addEventListener('dblclick', (event) => {
  const d = hit(event)
  if (d) void focus(d)
})

let lastTick = 0
function loop(now: number) {
  if (!document.hidden && now - lastTick >= TICK_MS) {
    lastTick = now
    drawHall(Date.now())
  }
  requestAnimationFrame(loop)
}
new ResizeObserver(() => {
  fitHall()
  drawHall(Date.now())
}).observe(hallCanvas)

// --- The list -----------------------------------------------------------------------------

function portrait(d: Dwarf): HTMLCanvasElement {
  const canvas = document.createElement('canvas')
  canvas.width = GRID * 2
  canvas.height = GRID * 2
  const g = canvas.getContext('2d')!
  g.imageSmoothingEnabled = false
  g.drawImage(sprite(d.name, d.agent, d.state, 0), 0, 0, GRID * 2, GRID * 2)
  return canvas
}

function row(d: Dwarf): HTMLElement {
  const el = document.createElement('div')
  el.className = `dwarf ${d.state}${d.id === selectedId ? ' selected' : ''}`
  el.dataset.id = d.id
  el.title = d.terminal ? 'Click to select, double-click to open' : 'Double-click to open its workspace'
  el.append(portrait(d))
  const top = document.createElement('div')
  top.className = 'top'
  const name = document.createElement('span')
  name.className = 'name'
  name.textContent = d.name
  const badge = document.createElement('span')
  badge.className = `badge ${d.state}`
  badge.textContent = `${LABEL[d.state]}${d.since ? ` · ${age(d.since)}` : ''}`
  const meta = document.createElement('span')
  meta.className = 'meta'
  meta.textContent = [d.repo, d.agent].filter(Boolean).join(' · ')
  top.append(name, badge, meta)
  if (d.pr) {
    const pr = document.createElement('a')
    pr.className = 'pr'
    pr.href = d.pr.url
    pr.textContent = `#${d.pr.number}${d.pr.checks ? ` ${d.pr.checks === 'failure' ? '✗' : d.pr.checks === 'success' ? '✓' : '…'}` : ''}`
    pr.title = d.pr.title
    pr.onclick = (event) => {
      event.preventDefault()
      event.stopPropagation()
      void orca.shell?.openExternal(d.pr!.url)
    }
    top.append(pr)
  }
  const body = document.createElement('div')
  body.className = 'line'
  body.textContent = line(d)
  el.append(top, body)
  el.onclick = () => select(d.id, false)
  el.ondblclick = () => void focus(d)
  return el
}

function renderList() {
  const groups: DwarfState[] = ['needs', 'working', 'done', 'resting']
  const fragment = document.createDocumentFragment()
  for (const state of groups) {
    const members = clan.dwarves.filter((d) => d.state === state)
    if (!members.length) continue
    const heading = document.createElement('div')
    heading.className = 'group'
    heading.textContent = `${LABEL[state]} · ${members.length} `
    if (state === 'resting') {
      const toggle = document.createElement('button')
      toggle.textContent = showResting ? 'hide' : 'show'
      toggle.onclick = () => {
        showResting = !showResting
        renderList()
      }
      heading.append(toggle)
    }
    fragment.append(heading)
    if (state === 'resting' && !showResting) continue
    for (const d of members) fragment.append(row(d))
  }
  list.replaceChildren(fragment)
  const needs = clan.dwarves.filter((d) => d.state === 'needs').length
  const working = clan.dwarves.filter((d) => d.state === 'working').length
  counts.innerHTML = ''
  if (needs) {
    const b = document.createElement('b')
    b.textContent = `${needs} need${needs === 1 ? 's' : ''} you`
    counts.append(b, ' · ')
  }
  counts.append(`${working} working · ${clan.dwarves.filter((d) => d.state === 'done').length} finished`)
  errorBox.textContent = clan.error ? `Could not read Orca: ${clan.error}` : ''
  renderComposer()
}

function select(id: string, scroll: boolean) {
  selectedId = id
  renderList()
  if (scroll) list.querySelector(`[data-id="${CSS.escape(id)}"]`)?.scrollIntoView({ block: 'nearest' })
  const d = clan.dwarves.find((x) => x.id === id)
  if (d?.terminal) text.focus()
}

function renderComposer() {
  const d = clan.dwarves.find((x) => x.id === selectedId)
  composer.hidden = !d?.terminal || !spawnForm.hidden
  if (d) to.textContent = `To ${d.name}`
}

async function focus(d: Dwarf) {
  try {
    await orca.plugin.request('dwarf.focus', { id: d.id })
  } catch (error) {
    errorBox.textContent = (error as Error).message
  }
}

composer.addEventListener('submit', async (event) => {
  event.preventDefault()
  const body = text.value.trim()
  if (!body || !selectedId) return
  send.disabled = true
  try {
    await orca.plugin.request('dwarf.send', { id: selectedId, text: body })
    text.value = ''
    errorBox.textContent = ''
  } catch (error) {
    errorBox.textContent = (error as Error).message
  } finally {
    send.disabled = false
  }
})

// --- New dwarf ----------------------------------------------------------------------------

let projects: Project[] = []

async function openSpawn() {
  spawnForm.hidden = false
  renderComposer()
  const taken = new Set(clan.dwarves.map((d) => d.name))
  if (!nameInput.value) nameInput.value = suggestName(taken)
  promptInput.focus()
  try {
    projects = (await orca.plugin.request('projects')).projects
  } catch (error) {
    errorBox.textContent = (error as Error).message
    return
  }
  const selectedRepo = clan.dwarves.find((d) => d.id === selectedId)?.repo
  const current = projectSelect.value
  projectSelect.replaceChildren(
    ...projects.map((p) => {
      const option = document.createElement('option')
      option.value = p.id
      option.textContent = p.name
      return option
    })
  )
  const pick = projects.find((p) => p.id === current) ?? projects.find((p) => p.name === selectedRepo)
  if (pick) projectSelect.value = pick.id
}

function closeSpawn() {
  spawnForm.hidden = true
  renderComposer()
}

document.getElementById('new')!.onclick = () => (spawnForm.hidden ? void openSpawn() : closeSpawn())
document.getElementById('cancel')!.onclick = closeSpawn
document.getElementById('reroll')!.onclick = () => {
  nameInput.value = suggestName(new Set(clan.dwarves.map((d) => d.name)))
}

spawnForm.addEventListener('submit', async (event) => {
  event.preventDefault()
  const project = projects.find((p) => p.id === projectSelect.value)
  const name = nameInput.value.trim()
  const prompt = promptInput.value.trim()
  if (!project || !name || !prompt) {
    errorBox.textContent = 'Pick a repo, a name and say what the dwarf should do.'
    return
  }
  startButton.disabled = true
  startButton.textContent = 'Starting…'
  try {
    await orca.plugin.request(
      'dwarf.spawn',
      { projectId: project.id, hostId: project.hostId, name, agent: agentSelect.value, prompt },
      { timeoutMs: 120000 }
    )
    errorBox.textContent = ''
    nameInput.value = ''
    promptInput.value = ''
    closeSpawn()
  } catch (error) {
    errorBox.textContent = `Could not start ${name}: ${(error as Error).message}`
  } finally {
    startButton.disabled = false
    startButton.textContent = 'Start dwarf'
  }
})

// --- Wiring -------------------------------------------------------------------------------

function receive(next: Clan) {
  clan = next
  if (selectedId && !clan.dwarves.some((d) => d.id === selectedId)) selectedId = null
  renderList()
}

orca.plugin.on('clan', receive)
void orca.plugin.request('clan').then(receive, (error: Error) => {
  errorBox.textContent = error.message
})
// Ages ("3m") move on without a change in the clan.
setInterval(renderList, 30000)
requestAnimationFrame(loop)
