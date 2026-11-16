# Restart wake prompt

Stronghold sends this first prompt when resuming a dwarf that was not idle.
`{role}` adds the worker, coordinator or parked instructions.

---
Stronghold: Karl's computer or Orca restarted at {time} ({cause}) and your terminal was lost. This is your same session, resumed in {worktree}. Background processes, dev servers, Monitors, crons and Slack subscriptions you started are gone. Re-check git status and whatever you were waiting on, re-raise any question you had for Karl, then carry on.
{role}
