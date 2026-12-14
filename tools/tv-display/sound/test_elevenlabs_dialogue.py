"""Offline checks for the contract between the radio exporter and ElevenLabs."""

from contextlib import redirect_stderr, redirect_stdout
from io import StringIO
import json
import os
from pathlib import Path
import runpy
import sys
from tempfile import TemporaryDirectory
import unittest
from unittest.mock import Mock, patch


HERE = Path(__file__).resolve().parent
TEST_MP3 = b"\xff\xfb\x90\x64" + bytes(413)


class ElevenLabsDialogueTest(unittest.TestCase):
    def setUp(self):
        temp = self.enterContext(TemporaryDirectory())
        self.directory = Path(temp)
        self.manifest = self.directory / "dialogue.json"
        self.output = self.directory / "audio" / "signal_at_danger.mp3"
        self.manifest.write_text(
            json.dumps({"turns": [
                {"speaker": "driver", "text": "Standing at the signal."},
                {"speaker": "signalman", "text": "Understood. Wait there."},
                {"speaker": "driver", "text": "Waiting."},
            ]}),
            encoding="utf-8",
        )
        self.assignments = ["--voice", "driver=voice-driver", "--voice", "signalman=voice-signalman"]
        self.key_env = self.enterContext(patch.dict(os.environ, {"ELEVENLABS_API_KEY": "test-key"}, clear=True))
        self.connection = self.enterContext(patch("elevenlabs_api.HTTPSConnection")).return_value

    def run_cli(self, script, arguments):
        with patch.object(sys, "argv", [script, *map(str, arguments)]):
            with redirect_stdout(StringIO()), redirect_stderr(StringIO()):
                runpy.run_path(str(HERE / script), run_name="__main__")

    def dialogue(self, *flags, assignments=None):
        if assignments is None:
            assignments = self.assignments
        self.run_cli("generate-elevenlabs-dialogue.py", [self.manifest, self.output, *assignments, *flags])

    def test_authenticated_voice_check_sends_no_dialogue_or_output(self):
        self.connection.getresponse.side_effect = [
            Mock(status=200, **{"read.return_value": json.dumps({"voice_id": voice}).encode()})
            for voice in ("voice-driver", "voice-signalman")
        ]
        self.dialogue("--check-voices")
        calls = self.connection.request.call_args_list
        self.assertEqual([call.args for call in calls], [
            ("GET", "/v1/voices/voice-driver"),
            ("GET", "/v1/voices/voice-signalman"),
        ])
        self.assertTrue(all(call.kwargs["body"] is None for call in calls))
        self.assertTrue(all(call.kwargs["headers"]["xi-api-key"] == "test-key" for call in calls))
        self.assertFalse(self.output.parent.exists())

    def test_orders_speakers_in_one_request_and_preserves_existing_mp3(self):
        self.connection.getresponse.return_value = Mock(status=200, **{"read.return_value": TEST_MP3})
        self.dialogue()
        self.connection.request.assert_called_once()
        args, kwargs = self.connection.request.call_args
        self.assertEqual(args, ("POST", "/v1/text-to-dialogue?output_format=mp3_44100_128"))
        self.assertEqual(json.loads(kwargs["body"]), {
            "model_id": "eleven_v3",
            "language_code": "en",
            "inputs": [
                {"voice_id": "voice-driver", "text": "Standing at the signal."},
                {"voice_id": "voice-signalman", "text": "Understood. Wait there."},
                {"voice_id": "voice-driver", "text": "Waiting."},
            ],
        })
        self.assertEqual(self.output.read_bytes(), TEST_MP3)
        with self.assertRaises(SystemExit) as repeat:
            self.dialogue()
        self.assertEqual(repeat.exception.code, 2)
        self.connection.request.assert_called_once()

    def test_dry_run_needs_no_key_and_rejects_shared_voice(self):
        self.key_env.pop("ELEVENLABS_API_KEY")
        self.dialogue("--dry-run")
        with self.assertRaises(SystemExit):
            self.dialogue("--dry-run", assignments=["--voice", "driver=same", "--voice", "signalman=same"])
        self.connection.request.assert_not_called()
        self.assertFalse(self.output.parent.exists())

    def test_rejected_or_non_audio_response_leaves_no_clip(self):
        for response in (
            Mock(status=401),
            Mock(status=200, **{"read.return_value": b'{"error":"expected audio"}'}),
            Mock(status=200, **{"read.return_value": b"ID3" + bytes(21)}),
        ):
            with self.subTest(status=response.status):
                self.connection.getresponse.return_value = response
                with self.assertRaises(SystemExit) as failure:
                    self.dialogue()
                self.assertEqual(failure.exception.code, 1)
                self.assertFalse(self.output.exists())

    def test_multiline_api_key_is_rejected_before_the_request(self):
        self.key_env["ELEVENLABS_API_KEY"] = "test-key\nunexpected"
        with self.assertRaises(SystemExit) as failure:
            self.dialogue("--check-voices")
        self.assertEqual(failure.exception.code, 2)
        self.connection.request.assert_not_called()

    def test_existing_single_cue_generator_keeps_its_endpoint_and_output(self):
        self.connection.getresponse.return_value = Mock(status=200, **{"read.return_value": TEST_MP3})
        self.run_cli("generate-elevenlabs-cues.py", [self.output.parent, "--driver-voice", "voice-driver"])
        args, kwargs = self.connection.request.call_args
        self.assertEqual(args, ("POST", "/v1/text-to-speech/voice-driver?output_format=mp3_44100_128"))
        self.assertEqual(json.loads(kwargs["body"])["model_id"], "eleven_multilingual_v2")
        self.assertEqual(self.output.read_bytes(), TEST_MP3)


if __name__ == "__main__":
    unittest.main()
