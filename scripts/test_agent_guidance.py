"""Check the project instructions and the one repository-owned skill."""

from pathlib import Path
import re
from tempfile import TemporaryDirectory
import unittest


ROOT = Path(__file__).resolve().parents[1]
GUIDE = Path(".agents/skills/perfect-docs/SKILL.md")


class AgentGuidance(unittest.TestCase):
    def test_short_instructions(self):
        text = (ROOT / "AGENTS.md").read_text(encoding="utf-8")
        self.assertTrue(text.strip())
        self.assertLessEqual(len(text.splitlines()), 10)

    def check_skills(self, root):
        # An extra policy could disable automatic selection. Keep the skill portable.
        files = {path.relative_to(root) for path in root.glob("**/.agents/skills/**/*")
                 if path.is_file() or path.is_symlink()}
        self.assertEqual(files, {GUIDE})
        path = root / GUIDE
        self.assertFalse(path.is_symlink())
        text = path.read_text(encoding="utf-8")
        self.assertTrue(text.startswith("---\n"))
        metadata, separator, body = text[4:].partition("\n---\n")
        self.assertTrue(separator)
        self.assertEqual(len(metadata.splitlines()), 2)
        self.assertIn("name: perfect-docs", metadata.splitlines())
        self.assertRegex(metadata, r"(?m)^description: [^#\n]*(?i:\bdocumentation\b)")
        self.assertTrue(body.strip())

    def test_only_perfect_docs_is_installed(self):
        self.check_skills(ROOT)

    def test_missing_skill_is_rejected(self):
        with TemporaryDirectory() as directory:
            with self.assertRaisesRegex(AssertionError, "perfect-docs"):
                self.check_skills(Path(directory))

    def test_additional_skill_or_policy_is_rejected(self):
        for extra in (".agents/skills/tdd/SKILL.md", "src/.agents/skills/tdd/SKILL.md",
                      ".agents/skills/perfect-docs/agents/openai.yaml"):
            with self.subTest(extra=extra), TemporaryDirectory() as directory:
                root = Path(directory)
                (root / GUIDE).parent.mkdir(parents=True)
                (root / GUIDE).write_bytes((ROOT / GUIDE).read_bytes())
                path = root / extra
                path.parent.mkdir(parents=True)
                path.write_text("policy:\n  allow_implicit_invocation: false\n"
                                if path.suffix == ".yaml" else "---\nname: tdd\n---\n",
                                encoding="utf-8")
                with self.assertRaisesRegex(AssertionError, re.escape(extra)):
                    self.check_skills(root)

    def test_wrong_or_commented_trigger_is_rejected(self):
        text = (ROOT / GUIDE).read_text(encoding="utf-8")
        for value in ("Review code.", "# documentation"):
            with self.subTest(value=value), TemporaryDirectory() as directory:
                path = Path(directory) / GUIDE
                path.parent.mkdir(parents=True)
                changed = re.sub(r"^description: .+$", f"description: {value}", text, flags=re.M)
                path.write_text(changed, encoding="utf-8")
                with self.assertRaisesRegex(AssertionError, "documentation"):
                    self.check_skills(Path(directory))


if __name__ == "__main__":
    unittest.main()
