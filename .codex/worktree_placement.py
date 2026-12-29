"""Codex PreToolUse guard for direct Git worktree creation and moves."""

import json
from pathlib import Path
import re
import shlex
import sys


def destination(args):
    if args[:1] == ["-C"]:
        args = args[2:]
    if args[:2] == ["worktree", "move"] and len(args) == 4:
        return args[3]
    if args[:2] != ["worktree", "add"]:
        return None
    args = args[2:]
    if args[:1] in (["-b"], ["-B"]):
        args = args[2:]
    elif args[:1] in (["--detach"], ["-d"], ["--no-checkout"]):
        args = args[1:]
    if len(args) in (1, 2) and not any(arg.startswith("-") for arg in args):
        return args[0]
    return None


def permitted(command):
    command = command.strip(" \t\n")
    # A continuation can split the verb. Validate the original spelling below.
    scan = command.replace("\\\n", "")
    if "worktree" not in re.sub(r"""['"\\]""", "", scan):
        return True
    shell = shlex.shlex(scan, posix=True, punctuation_chars=True)
    shell.whitespace_split = True
    shell.commenters = ""
    words = list(shell)
    for word, verb in zip(words, words[1:]):
        if word not in {"worktree", "$worktree"}:
            continue
        # Redirections and expansions can hide the operation from a shell lexer.
        if verb in {"add", "move"} or re.search(r"[$<>`]|^\d+$", verb):
            break
    else:
        return True

    # Only a standalone Git command with literal operands proves placement.
    if Path(words[0]).name != "git" or not re.fullmatch(r"""[\w ./~:@+='"\t-]+""", command):
        return False
    target = destination(words[1:])
    if not target:
        return False
    path = Path(target)
    if target.startswith("~/") and "'" not in command and '"' not in command:
        path = path.expanduser()

    root = Path.home() / ".codex" / "worktrees"
    # Git move appends the source basename if the destination already exists.
    return (
        path.name == "Model-Railway-Control"
        and path.parent.parent == root
        and ".." not in path.parts
        and not path.exists()
        and not path.is_symlink()
        and path.resolve() == path
    )


if __name__ == "__main__":
    try:
        allowed = permitted(json.load(sys.stdin)["tool_input"]["command"])
    except (KeyError, TypeError, ValueError, OSError, RuntimeError):
        allowed = False
    if not allowed:
        print(json.dumps({"hookSpecificOutput": {
            "hookEventName": "PreToolUse",
            "permissionDecision": "deny",
            "permissionDecisionReason": (
                "Use one literal git worktree add or move command with a fresh "
                "~/.codex/worktrees/<task>/Model-Railway-Control destination. See worktree-placement."
            ),
        }}))
