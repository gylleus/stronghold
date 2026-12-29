// The Stronghold panel: Stronghold draws its hold offscreen and the worker relays each frame
// as a PNG. Pointer input goes back with the next frame request, so hover, click, drag and
// zoom act on the real hold.
import type { Dwarf, HoldEvent, Keys, Summary } from './protocol'

/** Frames are drawn at most this often while nothing is happening. */
const IDLE_FRAME_MS = 120
/** Upper bound on a frame's pixels, to stay well inside the 1 MiB answer limit. */
const MAX_FRAME_PIXELS = 2_400_000

const canvas = document.getElementById('hold') as HTMLCanvasElement
const context = canvas.getContext('2d')!
const overlay = document.getElementById('overlay')!
const message = document.getElementById('message')!
const needsBar = document.getElementById('needs')!
const who = document.getElementById('who')!
const text = document.getElementById('text') as HTMLInputElement
const send = document.getElementById('send') as HTMLButtonElement

let pending: HoldEvent[] = []
let lastInputAt = 0
let selected: Dwarf | null = null

const sleep = (ms: number) => new Promise((resolve) => setTimeout(resolve, ms))

function keys(e: MouseEvent | WheelEvent): Keys {
  return { shift: e.shiftKey, ctrl: e.ctrlKey, alt: e.altKey, cmd: e.metaKey }
}

function queue(event: HoldEvent) {
  lastInputAt = performance.now()
  // Only the latest pointer position matters between two frames.
  const last = pending[pending.length - 1]
  if (event.type === 'move' && last?.type === 'move') pending[pending.length - 1] = event
  else pending.push(event)
}

function at(e: MouseEvent) {
  const rect = canvas.getBoundingClientRect()
  return { x: e.clientX - rect.left, y: e.clientY - rect.top }
}

canvas.addEventListener('pointermove', (e) => queue({ type: 'move', ...at(e) }))
canvas.addEventListener('pointerdown', (e) => {
  if (e.button !== 0) return
  canvas.setPointerCapture(e.pointerId)
  canvas.focus()
  queue({ type: 'down', ...at(e), keys: keys(e) })
})
canvas.addEventListener('pointerup', (e) => {
  if (e.button !== 0) return
  queue({ type: 'up', ...at(e), keys: keys(e) })
})
canvas.addEventListener('pointerleave', () => queue({ type: 'leave' }))
canvas.addEventListener('contextmenu', (e) => e.preventDefault())
canvas.addEventListener(
  'wheel',
  (e) => {
    e.preventDefault()
    const unit = e.deltaMode === 1 ? 16 : e.deltaMode === 2 ? canvas.clientHeight : 1
    queue({ type: 'wheel', dx: -e.deltaX * unit, dy: -e.deltaY * unit, keys: keys(e) })
  },
  { passive: false }
)

/** Points and scale for the next frame: the panel's CSS size, at most 2× and the pixel cap. */
function frameSize() {
  const width = Math.max(1, Math.floor(canvas.clientWidth))
  const height = Math.max(1, Math.floor(canvas.clientHeight))
  let scale = Math.min(2, Math.max(1, window.devicePixelRatio || 1))
  while (scale > 1 && width * height * scale * scale > MAX_FRAME_PIXELS) scale -= 0.25
  return { width, height, scale }
}

function showOverlay(text: string | null, offerStart = false) {
  overlay.classList.toggle('shown', text !== null)
  message.textContent = text ?? ''
  ;(document.getElementById('start') as HTMLButtonElement).style.display = offerStart
    ? ''
    : 'none'
}

function setSelected(dwarf: Dwarf | null) {
  if (dwarf?.id === selected?.id && dwarf?.handle === selected?.handle) return
  selected = dwarf
  who.textContent = dwarf ? dwarf.label : 'Click a dwarf'
  const canSend = Boolean(dwarf?.handle)
  text.disabled = !canSend
  send.disabled = !canSend
  text.placeholder = canSend
    ? `Message ${dwarf!.label}`
    : dwarf
      ? 'This dwarf has no terminal'
      : 'Message the selected dwarf'
}

async function draw(png: string, width: number, height: number) {
  const image = new Image()
  image.src = `data:image/png;base64,${png}`
  await image.decode()
  if (canvas.width !== width || canvas.height !== height) {
    canvas.width = width
    canvas.height = height
  }
  context.imageSmoothingEnabled = false
  context.drawImage(image, 0, 0, width, height)
}

async function frames() {
  for (;;) {
    if (canvas.clientWidth < 2 || canvas.clientHeight < 2) {
      await sleep(250)
      continue
    }
    const started = performance.now()
    const events = pending
    pending = []
    try {
      const frame = await orca.plugin.request(
        'hold.frame',
        { ...frameSize(), events },
        { timeoutMs: 20000 }
      )
      await draw(frame.png, frame.width, frame.height)
      showOverlay(null)
      setSelected(frame.selected)
      canvas.style.cursor = frame.hovered ? 'pointer' : 'grab'
    } catch (error) {
      const e = error as { code?: string; message?: string }
      const offline = e.code === 'unavailable' || /ENOENT|ECONNREFUSED/.test(e.message ?? '')
      showOverlay(
        offline
          ? 'Stronghold is not running.'
          : /unknown_method|no method|hold_frame/.test(e.message ?? '')
            ? 'This Stronghold is too old to draw its hold here. Update it with `just install`.'
            : `The hold could not be drawn: ${e.message ?? e.code}`,
        offline
      )
      await sleep(1500)
      continue
    }
    // Draw as fast as Stronghold answers while the pointer is busy; slower when idle.
    const busy = performance.now() - lastInputAt < 1500 || pending.length > 0
    await sleep(Math.max(0, (busy ? 0 : IDLE_FRAME_MS) - (performance.now() - started)))
  }
}

function renderNeeds(summary: Summary) {
  needsBar.replaceChildren()
  if (!summary.connected) {
    const span = document.createElement('span')
    span.className = 'state'
    span.textContent = 'Stronghold is not reachable'
    needsBar.append(span)
    return
  }
  if (!summary.needs.length) {
    const span = document.createElement('span')
    span.className = 'state'
    span.textContent = `Nobody needs you · ${summary.live ?? 0} live`
    needsBar.append(span)
    return
  }
  for (const need of summary.needs) {
    const button = document.createElement('button')
    button.type = 'button'
    button.textContent = need.label
    button.title = `${need.label}: ${need.reason}`
    button.onclick = () => void orca.plugin.request('dwarf.focus', { id: need.id })
    needsBar.append(button)
  }
}

document.getElementById('composer')!.addEventListener('submit', async (e) => {
  e.preventDefault()
  const body = text.value.trim()
  if (!selected || !body) return
  send.disabled = true
  try {
    await orca.plugin.request('dwarf.send', { id: selected.id, text: body }, { timeoutMs: 60000 })
    text.value = ''
  } catch (error) {
    text.title = `Not sent: ${(error as Error).message}`
  } finally {
    send.disabled = !selected?.handle
  }
})

document.getElementById('start')!.addEventListener('click', () => {
  showOverlay('Starting Stronghold…')
  void orca.plugin.request('stronghold.start')
})

orca.plugin.on('clan.summary', renderNeeds)
void orca.plugin.request('clan.summary').then(renderNeeds, () => {})
void frames()
