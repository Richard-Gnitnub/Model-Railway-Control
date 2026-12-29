"""Check the repository instructions, skill triggers and Codex invocation policy."""

from pathlib import Path
import re
import shutil
from tempfile import TemporaryDirectory
import unittest


ROOT = Path(__file__).resolve().parents[1]
SKILLS = ROOT / ".agents/skills"

# These are independent expectations, not a list inferred from the checkout.
TOPICS = {
    "writing-for-agents": "instruction|skill",
    "tdd": "test",
    "diagnosing-bugs": "failure|bug|regression",
    "code-review": "review",
    "research": "research|primary source",
    "handoff": "handoff|resume",
    "domain-modeling": "domain|terminology",
    "grilling": "interview",
    "codebase-design": "interface|module",
    "prototype": "prototype",
    "improve-codebase-architecture": "architecture",
    "wayfinder": "decision",
    "to-spec": "specification",
    "to-tickets": "ticket",
    "implement": "implement",
    "pr": "pull request",
    "retro": "retrospective",
    "perfect-docs": "documentation",
}
EXPLICIT = {
    "handoff",
    "improve-codebase-architecture",
    "wayfinder",
    "to-spec",
    "to-tickets",
    "implement",
    "retro",
}


class AgentGuidance(unittest.TestCase):
    def test_short_instructions(self):
        text = (ROOT / "AGENTS.md").read_text(encoding="utf-8")
        self.assertTrue(text.strip())
        self.assertLessEqual(len(text.splitlines()), 10)

    def check_skills(self, root):
        manifests = {path.relative_to(root) for path in root.rglob("SKILL.md")}
        self.assertEqual(manifests, {Path(name) / "SKILL.md" for name in TOPICS})
        descriptions = set()
        for name, topic in TOPICS.items():
            folder = root / name
            text = (folder / "SKILL.md").read_text(encoding="utf-8")
            start, metadata, body = text.split("---\n", 2)
            self.assertEqual(start, "", name)
            self.assertEqual(re.findall(r"^name: (.+)$", metadata, re.M), [name], name)
            matches = re.findall(r"^description: (.+)$", metadata, re.M)
            self.assertEqual(len(matches), 1, name)
            description = " ".join(matches[0].casefold().split())
            self.assertNotIn(description, descriptions, f"duplicate trigger for {name}")
            descriptions.add(description)
            self.assertRegex(description, topic, name)
            self.assertTrue(body.strip(), name)

            # Only manual skills need a policy file. Keep its two lines unambiguous.
            policy = folder / "agents/openai.yaml"
            if name in EXPLICIT:
                self.assertTrue(policy.is_file(), name)
                self.assertEqual(policy.read_text(encoding="utf-8").splitlines(),
                                 ["policy:", "  allow_implicit_invocation: false"], name)
            else:
                self.assertFalse(policy.exists(), name)

    def test_skill_triggers(self):
        self.check_skills(SKILLS)

    def skill_copy(self):
        temp = TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        return shutil.copytree(SKILLS, Path(temp.name) / "skills")

    def test_missing_skill_is_rejected(self):
        root = self.skill_copy()
        (root / "research/SKILL.md").unlink()
        with self.assertRaisesRegex(AssertionError, "research"):
            self.check_skills(root)

    def test_duplicate_trigger_is_rejected(self):
        root = self.skill_copy()
        for name in ("research", "handoff"):
            path = root / name / "SKILL.md"
            text = path.read_text(encoding="utf-8")
            path.write_text(re.sub(r"^description: .+$", "description: Research a handoff.",
                                   text, flags=re.M), encoding="utf-8")
        with self.assertRaisesRegex(AssertionError, "duplicate trigger"):
            self.check_skills(root)

    def test_accidental_automatic_activation_is_rejected(self):
        root = self.skill_copy()
        policy = root / "handoff/agents/openai.yaml"
        policy.write_text("policy:\n  allow_implicit_invocation: true\n", encoding="utf-8")
        with self.assertRaisesRegex(AssertionError, "handoff"):
            self.check_skills(root)


if __name__ == "__main__":
    unittest.main()
