// The plugin's worker: talks to the running Stronghold over its control socket
// (docs/control-api.md) and to Orca through the host API. Stronghold does the work; this only
// relays frames and input, and starts Stronghold hidden when it is not running.
import { execFile } from 'node:child_process'
import { existsSync } from 'node:fs'
import { createConnection, type Socket } from 'node:net'
import { homedir } from 'node:os'
import { join } from 'node:path'
import type { OrcaWorkerApi } from 'orca/worker'
import type { Dwarf, Need, Summary } from './protocol'

const DEFAULT_SOCKET = join(homedir(), 'Library/Application Support/Stronghold/control.sock')
/** How often the status bar and the panel's needs list refresh. */
const SUMMARY_EVERY_MS = 4000
/** Stronghold answers a frame within its UI timeout; past this the socket is reset. */
const CALL_TIMEOUT_MS = 15000

type ControlReply = { ok: boolean; result?: any; error?: { code: string; message: string } }

class ControlError extends Error {
  constructor(
    readonly code: string,
    message: string
  ) {
    super(message)
  }
}

/** One connection to the control socket; requests are answered in order, one line each. */
class Control {
  /** The socket path; a change drops the open connection. */
  path = DEFAULT_SOCKET
  private socket: Socket | null = null
  private buffer = ''
  private waiting: { resolve: (r: ControlReply) => void; reject: (e: Error) => void }[] = []

  private connect(): Socket {
    if (this.socket) return this.socket
    const socket = createConnection(this.path)
    socket.setEncoding('utf8')
    socket.on('data', (chunk: string) => {
      this.buffer += chunk
      let newline: number
      while ((newline = this.buffer.indexOf('\n')) >= 0) {
        const line = this.buffer.slice(0, newline)
        this.buffer = this.buffer.slice(newline + 1)
        const next = this.waiting.shift()
        if (!next) continue
        try {
          next.resolve(JSON.parse(line))
        } catch (error) {
          next.reject(error as Error)
        }
      }
    })
    const fail = (error: Error) => this.reset(error)
    socket.on('error', fail)
    socket.on('close', () => fail(new ControlError('unavailable', 'Stronghold closed the connection')))
    this.socket = socket
    return socket
  }

  setPath(path: string) {
    const next = path.trim().replace(/^~(?=\/)/, homedir()) || DEFAULT_SOCKET
    if (next === this.path) return
    this.path = next
    this.reset(new ControlError('unavailable', 'the control socket changed'))
  }

  reset(error: Error) {
    this.socket?.destroy()
    this.socket = null
    this.buffer = ''
    for (const w of this.waiting.splice(0)) w.reject(error)
  }

  async call(method: string, params?: unknown): Promise<any> {
    const socket = this.connect()
    const reply = await new Promise<ControlReply>((resolve, reject) => {
      const timer = setTimeout(
        () => this.reset(new ControlError('timeout', `Stronghold did not answer ${method}`)),
        CALL_TIMEOUT_MS
      )
      this.waiting.push({
        resolve: (r) => (clearTimeout(timer), resolve(r)),
        reject: (e) => (clearTimeout(timer), reject(e))
      })
      socket.write(JSON.stringify({ v: 1, method, params: params ?? null }) + '\n')
    })
    if (!reply.ok) {
      throw new ControlError(reply.error?.code ?? 'failed', reply.error?.message ?? 'failed')
    }
    return reply.result
  }
}

/** Starts Stronghold hidden (`open -g -j`), unless its socket is already there. */
function startStronghold(socket: string): Promise<boolean> {
  if (existsSync(socket)) return Promise.resolve(false)
  return new Promise((resolve) => {
    execFile('/usr/bin/open', ['-g', '-j', '-b', 'com.gylleus.stronghold'], (error) =>
      resolve(!error)
    )
  })
}

function dwarf(node: any): Dwarf | null {
  if (!node || typeof node.id !== 'string') return null
  return { id: node.id, label: node.label ?? node.id, handle: node.handle ?? null, live: node.live }
}

function reasonOf(needsInput: any): string {
  if (!needsInput) return 'waiting'
  if (typeof needsInput.question === 'string' && needsInput.question) return needsInput.question
  return (
    {
      permission: 'asks permission',
      choice: 'asks you to choose',
      multi_select: 'asks you to choose',
      confirm: 'asks you to confirm',
      freeform_question: 'asks a question'
    }[needsInput.kind as string] ?? 'waiting on you'
  )
}

let timer: ReturnType<typeof setInterval> | undefined

export function deactivate(): void {
  clearInterval(timer)
}

export default async function activate(orca: OrcaWorkerApi): Promise<void> {
  const control = new Control()
  const readSocket = async () => {
    const value = await orca.settings.get('controlSocket').catch(() => undefined)
    control.setPath(typeof value === 'string' ? value : '')
  }
  await readSocket()
  orca.settings.onDidChange(() => void readSocket())
  let lastSummary = ''
  let started = false

  async function focusTerminal(handle: string | null): Promise<boolean> {
    if (!handle) return false
    try {
      const { focused } = await orca.host.call('terminal.focus', { terminalId: handle })
      if (focused) return true
    } catch (error) {
      orca.log(`terminal.focus ${handle}: ${(error as Error).message}`)
    }
    // Stronghold knows terminals by the CLI's runtime handle; the CLI shows those directly.
    const cli = process.env.ORCA_CLI_COMMAND || 'orca'
    return new Promise((resolve) =>
      execFile(cli, ['terminal', 'switch', '--terminal', handle, '--json'], (error) => {
        if (error) orca.log(`orca terminal switch ${handle}: ${error.message}`)
        resolve(!error)
      })
    )
  }

  async function summary(): Promise<Summary> {
    try {
      const status = await control.call('status')
      const waiting = await control.call('agents', { needs_input: true })
      const queue = await control.call('attention_queue')
      const needs: Need[] = (waiting.agents ?? []).map((a: any) => ({
        id: a.id,
        label: a.label,
        reason: reasonOf(a.needs_input),
        handle: a.terminal_handle ?? null
      }))
      for (const r of queue.reports ?? []) {
        if (r.kind !== 'question' && r.kind !== 'blocked') continue
        if (needs.some((n) => n.id === r.node_id)) continue
        needs.push({
          id: r.node_id ?? r.handle ?? r.label,
          label: r.agent_label ?? r.label ?? 'a dwarf',
          reason: r.summary ?? r.kind,
          handle: r.handle ?? null
        })
      }
      return { connected: true, agents: status.clan?.agents, live: status.clan?.live, needs }
    } catch (error) {
      return { connected: false, error: (error as Error).message, needs: [] }
    }
  }

  async function refresh() {
    const next = await summary()
    if (!next.connected && !started) {
      started = true
      if (await startStronghold(control.path)) orca.log('started Stronghold in the background')
    }
    const text = !next.connected
      ? 'Stronghold offline'
      : next.needs.length
        ? `${next.needs.length} need${next.needs.length === 1 ? 's' : ''} you`
        : `${next.live ?? 0} dwarves at work`
    try {
      await orca.host.call('statusBar.update', {
        id: 'needs',
        text,
        tone: !next.connected ? 'danger' : next.needs.length ? 'warning' : 'neutral',
        tooltip: next.needs.length
          ? next.needs.map((n) => `${n.label}: ${n.reason}`).join('\n').slice(0, 256)
          : 'Stronghold'
      })
    } catch (error) {
      orca.log(`statusBar.update: ${(error as Error).message}`)
    }
    const json = JSON.stringify(next)
    if (json !== lastSummary) {
      lastSummary = json
      orca.panels.post('clan.summary', next)
    }
  }

  timer = setInterval(() => void refresh(), SUMMARY_EVERY_MS)
  void refresh()

  orca.panels.handle('hold.frame', async (input) => {
    const frame = await control.call('hold_frame', input)
    const clicked = dwarf(frame.clicked)
    // A click on a dwarf jumps to its terminal, as clicking it in Orca's sidebar would.
    if (clicked?.handle) void focusTerminal(clicked.handle)
    return {
      png: frame.png,
      width: frame.width,
      height: frame.height,
      selected: dwarf(frame.selected),
      hovered: dwarf(frame.hovered),
      clicked
    }
  })

  orca.panels.handle('clan.summary', () => summary())

  orca.panels.handle('dwarf.focus', async ({ id }) => {
    const { agent } = await control.call('agent', { id, screen: false })
    await control.call('select', { id })
    return { focused: await focusTerminal(agent?.terminal_handle ?? null) }
  })

  orca.panels.handle('dwarf.send', async ({ id, text }) => {
    await control.call('send', { id, text, enter: true })
    return { sent: true }
  })

  orca.panels.handle('stronghold.start', async () => ({ started: await startStronghold(control.path) }))

  // `orca plugin dev request <dir> stronghold.socket '{"path":"…"}'` points a development copy
  // at another Stronghold (a test instance); an empty path restores the default.
  orca.panels.handle('stronghold.socket', async (input) => {
    const path = (input as { path?: unknown } | undefined)?.path
    if (typeof path === 'string') await orca.settings.set('controlSocket', path)
    await readSocket()
    return { path: control.path }
  })

  orca.commands.register('stronghold.start', async () => {
    const didStart = await startStronghold(control.path)
    return didStart ? 'Starting Stronghold in the background.' : 'Stronghold is running.'
  })
}
