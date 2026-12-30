// The Clan worker: reads every workspace and agent from Orca (`orca worktree ps`, the same view
// as Orca's sidebar), posts the clan to the panel when it changes, keeps the status bar count, and
// runs the panel's actions through Orca's host API. Nothing here talks to Stronghold.
import { execFile } from 'node:child_process'
import type { OrcaWorkerApi } from 'orca/worker'
import type { Clan, Dwarf, DwarfState, Pr, Project } from './protocol'

/** Refresh at least this often, so "last said" and "doing" stay fresh between status events. */
const REFRESH_EVERY_MS = 4000
/** Status events arrive in bursts; refresh once per burst. */
const EVENT_DEBOUNCE_MS = 250

const ORDER: Record<DwarfState, number> = { needs: 0, working: 1, done: 2, resting: 3 }

let timer: ReturnType<typeof setInterval> | undefined

function orcaCli(args: string[]): Promise<any> {
  const cli = process.env.ORCA_CLI_COMMAND || 'orca'
  return new Promise((resolve, reject) => {
    execFile(cli, [...args, '--json'], { maxBuffer: 32 * 1024 * 1024 }, (error, stdout) => {
      if (error && !stdout) return reject(error)
      try {
        const answer = JSON.parse(stdout)
        if (answer.ok === false) return reject(new Error(answer.error?.message ?? 'orca failed'))
        resolve(answer.result)
      } catch {
        reject(error ?? new Error('orca printed no JSON'))
      }
    })
  })
}

const clip = (text: unknown, max = 400): string | null => {
  if (typeof text !== 'string') return null
  const flat = text.replace(/\s+/g, ' ').trim()
  return flat ? (flat.length > max ? `${flat.slice(0, max - 1)}…` : flat) : null
}

function agentState(state: string): DwarfState {
  if (state === 'blocked' || state === 'waiting') return 'needs'
  if (state === 'working') return 'working'
  return 'done'
}

function pr(linked: any): Pr | null {
  if (!linked?.url) return null
  return {
    number: linked.number,
    url: linked.url,
    title: clip(linked.title, 120) ?? '',
    state: linked.state ?? 'open',
    checks: linked.checksSummary?.state && linked.checksSummary.state !== 'none' ? linked.checksSummary.state : null
  }
}

export function clanFrom(worktrees: any[]): Dwarf[] {
  const dwarves: Dwarf[] = []
  for (const w of worktrees) {
    if (w.isArchived) continue
    const base = {
      name: w.displayName || w.branch?.replace('refs/heads/', '') || w.repo,
      repo: w.repo,
      branch: w.branch?.replace('refs/heads/', '') ?? null,
      workspaceId: w.worktreeId,
      pr: pr(w.linkedPR)
    }
    // Only the main agent of each pane: subagents show inside their parent's terminal.
    const agents = (w.agents ?? []).filter((a: any) => !a.parentPaneKey)
    if (!agents.length) {
      dwarves.push({
        ...base,
        id: w.worktreeId,
        terminal: null,
        agent: null,
        state: 'resting',
        since: w.lastActivityAt ?? null,
        asked: null,
        said: null,
        doing: null
      })
      continue
    }
    agents.forEach((a: any, index: number) => {
      const state = agentState(a.state)
      dwarves.push({
        ...base,
        name: agents.length > 1 ? `${base.name} · ${index + 1}` : base.name,
        id: `${w.worktreeId}|${a.paneKey}`,
        terminal: a.address ?? null,
        agent: a.agentType ?? null,
        state,
        since: a.stateStartedAt ?? null,
        asked: clip(a.prompt),
        said: clip(a.lastAssistantMessage),
        doing: state === 'working' ? clip(a.programStatus?.message ?? a.toolName, 120) : null
      })
    })
  }
  return dwarves.sort(
    (a, b) => ORDER[a.state] - ORDER[b.state] || (b.since ?? 0) - (a.since ?? 0)
  )
}

export default async function activate(orca: OrcaWorkerApi) {
  let clan: Clan = { dwarves: [] }
  let posted = ''
  let refreshing: Promise<void> | null = null
  let debounce: ReturnType<typeof setTimeout> | undefined

  async function load() {
    try {
      const result = await orcaCli(['worktree', 'ps', '--limit', '200'])
      clan = { dwarves: clanFrom(result.worktrees ?? []) }
    } catch (error) {
      clan = { dwarves: clan.dwarves, error: (error as Error).message }
    }
    const needs = clan.dwarves.filter((d) => d.state === 'needs')
    const working = clan.dwarves.filter((d) => d.state === 'working').length
    try {
      await orca.host.call('statusBar.update', {
        id: 'needs',
        text: needs.length ? `${needs.length} need${needs.length === 1 ? 's' : ''} you` : `${working} at work`,
        tone: clan.error ? 'danger' : needs.length ? 'warning' : 'neutral',
        tooltip: needs.length ? needs.map((d) => d.name).join(', ').slice(0, 256) : 'Clan: nobody needs you'
      })
    } catch (error) {
      orca.log(`statusBar.update: ${(error as Error).message}`)
    }
    const json = JSON.stringify(clan)
    if (json !== posted) {
      posted = json
      orca.panels.post('clan', clan)
    }
  }

  // One refresh at a time; a request during one waits for it.
  function refresh() {
    refreshing ??= load().finally(() => (refreshing = null))
    return refreshing
  }

  const soon = () => {
    clearTimeout(debounce)
    debounce = setTimeout(() => void refresh(), EVENT_DEBOUNCE_MS)
  }
  orca.events.on('agent.status.changed', soon)
  orca.events.on('workspace.created', soon)
  orca.events.on('workspace.removed', soon)
  timer = setInterval(() => void refresh(), REFRESH_EVERY_MS)
  void refresh()

  const find = (id: string) => {
    const dwarf = clan.dwarves.find((d) => d.id === id)
    if (!dwarf) throw new Error('That dwarf is gone.')
    return dwarf
  }

  orca.panels.handle('clan', async () => {
    await refresh()
    return clan
  })

  orca.panels.handle('dwarf.focus', async ({ id }) => {
    const dwarf = find(id)
    if (dwarf.terminal) {
      const { focused } = await orca.host.call('terminal.focus', { terminalId: dwarf.terminal })
      if (focused) return { focused }
    }
    await orca.host.call('workspace.open', { workspaceId: dwarf.workspaceId })
    return { focused: true }
  })

  orca.panels.handle('dwarf.send', async ({ id, text }) => {
    const dwarf = find(id)
    if (!dwarf.terminal) throw new Error(`${dwarf.name} has no terminal to type into.`)
    // The CLI, not terminal.sendText: the host method only reaches the focused workspace's
    // terminals, and the CLI pastes into a running agent's prompt the way Orca's own send does.
    try {
      await orcaCli(['terminal', 'send', '--terminal', dwarf.terminal, '--text', text, '--enter', '--wait-submit', '5'])
    } catch (error) {
      const message = (error as Error).message
      if (/agent_prompt_blocked|permission|trust menu/i.test(message)) {
        throw new Error(`${dwarf.name} is at a permission or choice menu: answer it in its terminal.`)
      }
      throw error
    }
    soon()
    return { sent: true }
  })

  orca.panels.handle('projects', async () => {
    const { projects } = await orca.host.call('project.list', {})
    return {
      projects: projects
        .filter((p: any) => p.kind === 'git' && !p.hidden)
        .map((p: any): Project => ({ id: p.id, name: p.name, hostId: p.hostId ?? null }))
        .sort((a: Project, b: Project) => a.name.localeCompare(b.name))
    }
  })

  orca.panels.handle('dwarf.spawn', async ({ projectId, hostId, name, agent, prompt }) => {
    const kickoff = `You are ${name}, a dwarf in Karl's clan. Sign Slack/#agent-comms posts "— ${name}, Karl's AI agent".\n\n${prompt}`
    const { workspaceId } = await orca.host.call('workspace.create', {
      projectId,
      ...(hostId ? { hostId } : {}),
      name,
      agent,
      prompt: kickoff
    })
    soon()
    return { workspaceId }
  })

  orca.commands.register('clan.open', async () => {
    await orcaCli(['plugin', 'open', 'local.clan', '--panel', 'hall']).catch(() => {})
    return 'Clan'
  })
}

export function deactivate() {
  clearInterval(timer)
}
