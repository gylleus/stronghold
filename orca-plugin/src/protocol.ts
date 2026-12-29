// The panel <-> worker contract: src/hold.ts and src/worker.ts both read it.
export {}

/** A dwarf as the panel shows it. */
export type Dwarf = {
  id: string
  label: string
  /** The Orca terminal handle, when the dwarf has a live terminal. */
  handle: string | null
  live?: boolean
}

/** Pointer input in panel CSS pixels, forwarded to Stronghold's hold. */
export type HoldEvent =
  | { type: 'move'; x: number; y: number }
  | { type: 'down' | 'up'; x: number; y: number; keys?: Keys }
  | { type: 'wheel'; dx: number; dy: number; keys?: Keys }
  | { type: 'leave' }

export type Keys = { shift?: boolean; ctrl?: boolean; alt?: boolean; cmd?: boolean }

/** One item in Stronghold's attention queue: a dwarf waiting on Karl. */
export type Need = { id: string; label: string; reason: string; handle: string | null }

export type Summary = {
  /** False while Stronghold is not reachable. */
  connected: boolean
  error?: string
  agents?: number
  live?: number
  needs: Need[]
}

declare module 'orca' {
  interface PluginRequests {
    /** One frame of the hold, after `events`. Focuses the clicked dwarf's terminal in Orca. */
    'hold.frame': {
      input: { width: number; height: number; scale: number; events: HoldEvent[] }
      output: {
        png: string
        width: number
        height: number
        selected: Dwarf | null
        hovered: Dwarf | null
        clicked: Dwarf | null
      }
    }
    /** Who needs Karl and the clan counts. */
    'clan.summary': { output: Summary }
    /** Shows a dwarf's terminal in Orca. */
    'dwarf.focus': { input: { id: string }; output: { focused: boolean } }
    /** Types text into a dwarf's terminal and presses Enter. */
    'dwarf.send': { input: { id: string; text: string }; output: { sent: boolean } }
    /** Starts Stronghold hidden when it is not running. */
    'stronghold.start': { output: { started: boolean } }
  }
  interface PluginPanelEvents {
    /** Posted whenever the summary changes. */
    'clan.summary': Summary
  }
}
