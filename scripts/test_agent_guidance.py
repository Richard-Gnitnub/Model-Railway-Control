"""Check the repository guidance and skill descriptions."""

from pathlib import Path
import re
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


if __name__ == "__main__":
    unittest.main()
