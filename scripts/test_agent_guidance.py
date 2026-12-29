"""Check repository guidance and the configured hook without running worktree commands."""

import json
import os
from pathlib import Path
import re
import shutil
import subprocess
from tempfile import TemporaryDirectory
import unittest


ROOT = Path(__file__).resolve().parents[1]


class AgentGuidance(unittest.TestCase):
    def test_short_instructions(self):
        text = (ROOT / "AGENTS.md").read_text(encoding="utf-8")
        self.assertTrue(text.strip())
        self.assertLessEqual(len(text.splitlines()), 10)

    def test_skill_triggers(self):
        descriptions = set()
        for name, topic in (
            ("writing-for-agents", "instruction|skill"),
            ("tdd", "test"),
            ("diagnosing-bugs", "failure|bug|regression"),
            ("code-review", "review"),
            ("worktree-placement", "worktree"),
        ):
            with self.subTest(skill=name):
                path = ROOT / ".agents/skills" / name / "SKILL.md"
                start, metadata, body = path.read_text(encoding="utf-8").split("---\n", 2)
                self.assertEqual(start, "")
                self.assertIn(f"name: {name}", metadata.splitlines())
                description = re.search(r"^description: (.+)$", metadata, re.M)[1].strip().lower()
                self.assertRegex(description, topic)
                self.assertNotIn(description, descriptions)
                descriptions.add(description)
                self.assertTrue(body.strip())

    def hook_command(self):
        config = json.loads((ROOT / ".codex/hooks.json").read_text(encoding="utf-8"))
        rule, = config["hooks"]["PreToolUse"]
        self.assertEqual(rule["matcher"], "Bash")
        hook, = rule["hooks"]
        self.assertEqual(hook["type"], "command")
        self.assertEqual(hook["command"], (
            'root=$(git rev-parse --show-toplevel) && python3 "$root/.codex/worktree_placement.py" '
            "|| { echo 'Worktree guard unavailable. Check the checkout, Python and /hooks.' >&2; exit 2; }"
        ))
        return hook["command"]

    def test_unavailable_guard_blocks_execution(self):
        command = self.hook_command()
        with TemporaryDirectory() as directory:
            empty = Path(directory)
            (empty / "git").symlink_to(shutil.which("git"))
            isolated = {"PATH": os.environ["PATH"], "HOME": directory,
                        "GIT_CEILING_DIRECTORIES": str(empty.parent)}
            for failure in ("missing root", "missing script", "missing interpreter"):
                with self.subTest(failure=failure):
                    if failure == "missing script":
                        subprocess.run(["git", "init", "-q"], cwd=empty, env=isolated, check=True)
                    no_python = failure == "missing interpreter"
                    result = subprocess.run(
                        ["/bin/bash", "-c", command],
                        cwd=ROOT if no_python else empty, input="{}", capture_output=True, text=True,
                        env={"PATH": directory, "HOME": directory} if no_python else isolated,
                    )
                    self.assertEqual(result.returncode, 2)
                    self.assertIn("Worktree guard unavailable", result.stderr)

    def test_worktree_placement(self):
        guard = self.hook_command()

        with TemporaryDirectory() as directory:
            home = Path(directory) / "home"
            actual = Path(directory) / "actual"
            actual.mkdir()
            home.symlink_to(actual, target_is_directory=True)
            base = home / ".codex/worktrees"
            base.mkdir(parents=True)
            (base / "escape").symlink_to(home, target_is_directory=True)
            project = "Model-Railway-Control"
            target = base / "signals" / project
            source = base / "old" / project
            existing = base / "occupied" / project
            existing.mkdir(parents=True)
            (base / "linked").mkdir()
            (base / "linked" / project).symlink_to(Path(home) / "missing")
            for command, deny in (
                ("git status", False),
                (f"$'git' worktree add --detach {home}/elsewhere HEAD", True),
                (f"$GIT worktree add {home}/elsewhere", True),
                (f"g[i]t worktree add {home}/elsewhere", True),
                (f"git wo[r]ktree move {source} {home}/elsewhere", True),
                (f"g[i]t wo[r]ktree add {home}/elsewhere", True),
                (f"git --no-pager `printf worktree` add {home}/elsewhere", True),
                (f"git --no-pager worktree add {home}/elsewhere", True),
                ("git status # worktree add", False),
                ("printf '%s %s\\n' worktree add", False),
                (f"git $(echo worktree) add --detach {home}/elsewhere", True),
                ('git "$operation" add /tmp/elsewhere', True),
                (f"git worktree add --detach --no-checkout {target} HEAD", False),
                (f"git worktree add -b 'topic' --no-checkout ~/.codex/worktrees/signals/{project} HEAD", False),
                (f"git worktree add --no-checkout -b topic {target} main", False),
                ("rg worktree .codex", False),
                ("git grep worktree AGENTS.md", False),
                (f"git $'worktree' add {home}/elsewhere", True),
                (f"git -C {home} worktree add --no-checkout {target}", False),
                (f"git worktree add '~/.codex/worktrees/signals/{project}'", True),
                ("git log --grep='git worktree add'", False),
                (f"git worktree add -b feature/signals ~/.codex/worktrees/signals/{project} main", False),
                (f"git worktree add ~/{target}", True),
                (f"git worktree add {actual}/.codex/worktrees/signals/{project}", True),
                (f"git worktree add {base}/linked/{project}", True),
                (f"git worktree move {source} {existing}", True),
                (f"git worktree 2>/dev/null add {home}/elsewhere", True),
                (f"git worktree list && git worktree add {home}/elsewhere", True),
                ("git worktree list --porcelain", False),
                ("git worktree list --porcelain | awk '{print $2}'", False),
                ("git worktree list && git add AGENTS.md", False),
                (f"git worktree add {target}\u00a0", True),
                (f"git worktree add '{base}/sig\\\nnals/{project}'", True),
                (f"git worktree a\\\ndd {home}/elsewhere", True),
                (f"git worktree add -b feature/signals {target} main", False),
                (f"git worktree add --detach '{target}' HEAD", False),
                (f"git worktree move {source} {target}", False),
                (f"git worktree move {source} {home}/elsewhere", True),
                (f"git worktree add {home}/signals/{project}", True),
                (f"git worktree add {base}/{project}/signals", True),
                (f"git worktree add {base}/signals/../signals/{project}", True),
                (f"git worktree add {base}/signals/Other", True),
                (f"git worktree add {base}/signals/nested/{project}", True),
                (f"git worktree add {base}/escape/{project}", True),
                ('git worktree add "$DEST"', True),
                (f"git status && git worktree add {target}", True),
            ):
                with self.subTest(command=command):
                    event = {
                        "hook_event_name": "PreToolUse", "cwd": str(ROOT),
                        "tool_name": "Bash", "tool_input": {"command": command},
                    }
                    result = subprocess.run(
                        ["bash", "-c", guard], cwd=ROOT,
                        env={"PATH": os.environ["PATH"], "HOME": str(home)},
                        input=json.dumps(event), capture_output=True, text=True, timeout=10,
                    )
                    self.assertEqual(result.returncode, 0, result.stderr)
                    reply = json.loads(result.stdout.strip() or "{}")
                    output = reply.get("hookSpecificOutput", {})
                    if deny:
                        self.assertEqual(output["hookEventName"], "PreToolUse")
                        self.assertEqual(output["permissionDecision"], "deny")
                        self.assertTrue(output["permissionDecisionReason"].strip())
                    else:
                        self.assertTrue(reply.get("continue", True))
                        self.assertNotIn("permissionDecision", output)


if __name__ == "__main__":
    unittest.main()
