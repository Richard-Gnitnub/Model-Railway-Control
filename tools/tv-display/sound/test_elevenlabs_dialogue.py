"""Offline checks for the contract between the radio exporter and ElevenLabs."""

from contextlib import redirect_stderr, redirect_stdout
from importlib.util import find_spec
from io import StringIO
import json
import os
from pathlib import Path
import runpy
import sys
from tempfile import TemporaryDirectory
import unittest
from unittest.mock import patch

if not all(find_spec(package) for package in ("elevenlabs", "dotenv", "httpx")):
    raise unittest.SkipTest("Install the optional radio exporter requirements to run the SDK checks.")

import httpx

from radio_audio import MAX_RADIO_CLIP_BYTES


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
        self.env_file = self.directory / ".env"
        self.enterContext(patch("elevenlabs_api.ENV_FILE", self.env_file))
        self.requests = []
        self.responses = iter(())

        def respond(request):
            self.requests.append(request)
            return next(self.responses)

        self.transport = httpx.MockTransport(respond)
        self.http_client = httpx.Client
        self.enterContext(patch("httpx.Client", side_effect=lambda **options: self.http_client(
            transport=self.transport,
            **options,
        )))

    def run_cli(self, script, arguments):
        with patch.object(sys, "argv", [script, *map(str, arguments)]):
            with redirect_stdout(StringIO()), redirect_stderr(StringIO()):
                runpy.run_path(str(HERE / script), run_name="__main__")

    def dialogue(self, *flags, assignments=None):
        if assignments is None:
            assignments = self.assignments
        self.run_cli("generate-elevenlabs-dialogue.py", [self.manifest, self.output, *assignments, *flags])

    def test_authenticated_voice_check_sends_no_dialogue_or_output(self):
        self.key_env.pop("ELEVENLABS_API_KEY")
        self.env_file.write_text('ELEVENLABS_API_KEY="local-test-key"\n', encoding="utf-8")
        self.responses = iter(
            httpx.Response(200, json={"voice_id": voice})
            for voice in ("voice-driver", "voice-signalman")
        )
        self.dialogue("--check-voices")
        self.assertEqual([(request.method, request.url.path) for request in self.requests], [
            ("GET", "/v1/voices/voice-driver"),
            ("GET", "/v1/voices/voice-signalman"),
        ])
        self.assertTrue(all(not request.content for request in self.requests))
        self.assertTrue(all(request.headers["xi-api-key"] == "local-test-key" for request in self.requests))
        self.assertFalse(self.output.parent.exists())

    def test_orders_speakers_in_one_request_and_preserves_existing_mp3(self):
        self.env_file.write_text("ELEVENLABS_API_KEY=other-key\n", encoding="utf-8")
        self.responses = iter([httpx.Response(200, content=TEST_MP3)])
        self.dialogue()
        request, = self.requests
        self.assertEqual((request.method, request.url.path), ("POST", "/v1/text-to-dialogue"))
        self.assertEqual(request.url.params["output_format"], "mp3_44100_128")
        self.assertEqual(request.headers["xi-api-key"], "test-key")
        self.assertEqual(request.extensions["timeout"]["read"], 30)
        self.assertEqual(json.loads(request.content), {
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
        self.assertEqual(len(self.requests), 1)

    def test_dry_run_needs_no_key_and_rejects_shared_voice(self):
        self.key_env.pop("ELEVENLABS_API_KEY")
        self.dialogue("--dry-run")
        with self.assertRaises(SystemExit):
            self.dialogue("--dry-run", assignments=["--voice", "driver=same", "--voice", "signalman=same"])
        self.assertEqual(self.requests, [])
        self.assertFalse(self.output.parent.exists())

    def test_rejected_or_non_audio_response_leaves_no_clip(self):
        for response in (
            httpx.Response(401, json={"error": "bad key"}),
            httpx.Response(500, json={"error": "request failed"}),
            httpx.Response(200, content=b'{"error":"expected audio"}'),
            httpx.Response(200, content=b"ID3" + bytes(21)),
            httpx.Response(200, content=TEST_MP3 + bytes(MAX_RADIO_CLIP_BYTES)),
        ):
            with self.subTest(status=response.status_code):
                self.requests.clear()
                self.responses = iter([response])
                with self.assertRaises(SystemExit) as failure:
                    self.dialogue()
                self.assertEqual(failure.exception.code, 1)
                self.assertFalse(self.output.exists())
                self.assertEqual(len(self.requests), 1)

    def test_multiline_api_key_is_rejected_before_the_request(self):
        self.key_env["ELEVENLABS_API_KEY"] = "test-key\nunexpected"
        with self.assertRaises(SystemExit) as failure:
            self.dialogue("--check-voices")
        self.assertEqual(failure.exception.code, 2)
        self.assertEqual(self.requests, [])

    def test_existing_single_cue_generator_keeps_its_endpoint_and_output(self):
        self.responses = iter([httpx.Response(200, content=TEST_MP3)])
        self.run_cli("generate-elevenlabs-cues.py", [self.output.parent, "--driver-voice", "voice-driver"])
        request, = self.requests
        self.assertEqual((request.method, request.url.path), ("POST", "/v1/text-to-speech/voice-driver"))
        self.assertEqual(request.url.params["output_format"], "mp3_44100_128")
        self.assertEqual(json.loads(request.content)["model_id"], "eleven_multilingual_v2")
        self.assertEqual(self.output.read_bytes(), TEST_MP3)


if __name__ == "__main__":
    unittest.main()
