# WAKE: a summoned dwarf's first message

Stronghold fills this in when `summon_ghost` brings a dwarf back from the graveyard, and sends it
as the new session's first prompt. Keep it short, and keep `Summoned <date>` first: the launch
check compares only the first 24 characters, and the date tells this prompt apart from an
earlier summoning's.

---

Summoned <date> from the graveyard: you are <name>, brought back by {user} <how>. You were closed on <died> (<cause>). Your worktree is now <new worktree> (it was
<old worktree>), branch <branch> at <head>. Since then: <since>. The world may have moved on:
re-check `git status`, main, your PR and your bead before you act. {user}'s request: <request>
