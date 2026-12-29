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
    while args and args[0].startswith("-"):
        if args[0] in {"-b", "-B"}:
            args = args[2:]
        elif args[0] in {"--detach", "-d", "--no-checkout"}:
            args = args[1:]
        else:
            return None
    if len(args) in (1, 2) and not any(arg.startswith("-") for arg in args):
        return args[0]
    return None


def needs_check(words):
    for i, word in enumerate(words[:-1]):
        if Path(word).name != "git":
            continue
        args = words[i + 1:]
        while args and args[0] in {"-C", "-c", "--git-dir", "--work-tree"}:
            args = args[2:]
        if not args:
            continue
        # A substituted subcommand could be a worktree operation.
        if "$" in args[0] or "`" in args[0]:
            return True
        if args[0] == "worktree" and len(args) > 1:
            if args[1] not in {"list", "lock", "unlock", "prune", "remove", "repair", "-h"}:
                return True
        # Unrecognised global options and redirections can precede worktree.
        if re.match(r"(-|\d*[<>]|\d+$)", args[0]) and "worktree" in args:
            return True
    return False


def permitted(command):
    command = command.strip(" \t\n")
    # A continuation can split the verb. Validate the original spelling below.
    scan = command.replace("\\\n", "")
    plain = re.sub(r"""['"\\]""", "", scan)
    if "git" not in plain or not any(text in plain for text in ("worktree", "$", "`")):
        return True
    shell = shlex.shlex(scan, posix=True, punctuation_chars=True)
    shell.whitespace_split = True
    shell.commenters = ""
    words = list(shell)
    if not needs_check(words):
        return True

    # Only a standalone Git command with literal operands proves placement.
    if Path(words[0]).name != "git" or not re.fullmatch(r"""[\w ./~:@+='"\t-]+""", command):
        return False
    target = destination(words[1:])
    if not target:
        return False
    path = Path(target)
    if target.startswith("~/"):
        # Quoted tildes are literal, even when other arguments use quotes.
        raw = shlex.split(command, posix=False)
        if len(raw) != len(words) or destination(raw[1:]) != target:
            return False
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
