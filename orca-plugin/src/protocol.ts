// The panel <-> worker contract: src/hall.ts and src/worker.ts both read it.
export {}

/** needs: waiting on Karl. working: mid-turn. done: finished its turn, at its prompt.
 *  resting: a workspace with no live agent. */
export type DwarfState = 'needs' | 'working' | 'done' | 'resting'

export type Pr = { number: number; url: string; title: string; state: string; checks: string | null }

/** One agent in one workspace, or a workspace with no live agent. */
export type Dwarf = {
  id: string
  /** The workspace's display name: the dwarf's name. */
  name: string
  repo: string
  branch: string | null
  workspaceId: string
  /** The agent's terminal, when Orca has given it one. */
  terminal: string | null
  /** claude, codex, ... */
  agent: string | null
  state: DwarfState
  /** When it entered its state (ms since epoch). */
  since: number | null
  asked: string | null
  said: string | null
  /** What it is doing right now, while working. */
  doing: string | null
  pr: Pr | null
}

export type Clan = { dwarves: Dwarf[]; error?: string }

export type Project = { id: string; name: string; hostId: string | null }

declare module 'orca' {
  interface PluginRequests {
    /** Every dwarf, needs-you first. */
    clan: { output: Clan }
    /** Shows a dwarf: its terminal when it has one, otherwise its workspace. */
    'dwarf.focus': { input: { id: string }; output: { focused: boolean } }
    /** Types text into a dwarf's terminal and presses Enter. */
    'dwarf.send': { input: { id: string; text: string }; output: { sent: boolean } }
    /** The Git projects a new dwarf can start in. */
    projects: { output: { projects: Project[] } }
    /** Starts a new dwarf: a new worktree named after it, with the agent and its kickoff prompt. */
    'dwarf.spawn': {
      input: { projectId: string; hostId: string | null; name: string; agent: string; prompt: string }
      output: { workspaceId: string }
    }
  }
  interface PluginPanelEvents {
    /** Posted whenever the clan changes. */
    clan: Clan
  }
}
