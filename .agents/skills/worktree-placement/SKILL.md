---
name: worktree-placement
description: Choose and check the destination before creating or moving a Git worktree for Model Railway Control.
---

Start in a trusted repository session. Check `git worktree list --porcelain`,
the agreed base revision and whether the branch already has a checkout.
Reuse a suitable clean checkout. Leave unrelated worktrees intact.

For parallel tickets, give each its own branch and worktree. Replace
`signals` below with one unused task name and `main` with the agreed base.

```sh
git worktree add -b feature/signals ~/.codex/worktrees/signals/Model-Railway-Control main
```

Use one command with a literal destination that does not yet exist.
For an authorised move, ensure the task directory exists, then use
`git worktree move <source> <destination>` with the same folder layout.
Use absolute paths for quoted destinations. Check the resulting path, HEAD and branch
against the ticket before editing.

The [Codex hook](../../../.codex/hooks.json) checks direct shell commands in
trusted repository sessions. Check that the hook and its [script](../../../.codex/worktree_placement.py)
are present in this checkout. Review and trust the hook in the Codex CLI
with `/hooks`. If missing, untrusted or failing, report the gap and stop
before adding or moving. A launcher failure blocks shell calls until the
checkout or interpreter is restored. Manual Git, desktop actions and scripts
can bypass this hook.
