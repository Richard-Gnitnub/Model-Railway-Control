"""Generate local Maryport radio clips with the ElevenLabs Text to Speech API."""

import argparse
from getpass import getpass
from http.client import HTTPSConnection, HTTPException
import json
import os
from pathlib import Path
import re
import sys
from tempfile import NamedTemporaryFile

from radio_lines import RADIO_LINES


MAX_CLIP_BYTES = 4 * 1024 * 1024  # The TV bundle's per-clip limit.


def voice_id(value):
    if not re.fullmatch(r"[A-Za-z0-9_-]{1,128}", value):
        raise argparse.ArgumentTypeError("expected a voice ID from ElevenLabs My Voices")
    return value


def render(key, voice, line):
    connection = HTTPSConnection("api.elevenlabs.io", timeout=30)
    try:
        connection.request(
            "POST",
            f"/v1/text-to-speech/{voice}?output_format=mp3_44100_128",
            body=json.dumps({"text": line, "model_id": "eleven_multilingual_v2"}).encode(),
            headers={"xi-api-key": key, "Content-Type": "application/json", "Accept": "audio/mpeg"},
        )
        response = connection.getresponse()
        if response.status != 200:
            hint = {
                401: " Check the API key.",
                403: " Check the key's Text to Speech access and available credits.",
                404: " Check that the voice is available in your ElevenLabs workspace.",
                429: " Check your generation limits before retrying.",
            }.get(response.status, "")
            raise ValueError(f"ElevenLabs returned HTTP {response.status}.{hint}")
        audio = response.read(MAX_CLIP_BYTES + 1)
        if len(audio) > MAX_CLIP_BYTES:
            raise ValueError("ElevenLabs clip exceeds the TV bundle's 4 MiB limit.")
        if len(audio) < 24 or not (
            audio.startswith(b"ID3") or (audio[0] == 0xFF and audio[1] & 0xE0 == 0xE0)
        ):
            raise ValueError("ElevenLabs did not return MP3 audio.")
        return audio
    except (OSError, HTTPException) as error:
        raise ValueError(f"ElevenLabs request failed ({type(error).__name__}).") from None
    finally:
        connection.close()


def write_clip(output, audio):
    # Keep half-written downloads out of the TV bundle and preserve existing clips.
    with NamedTemporaryFile(dir=output.parent) as staged:
        staged.write(audio)
        staged.flush()
        os.link(staged.name, output)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("directory", type=Path, help="Voice directory for the TV's --radio-voices option")
    parser.add_argument("--driver-voice", type=voice_id, help="Voice ID for the stop-at-danger call")
    parser.add_argument("--ground-crew-voice", type=voice_id, help="Voice ID for the brake-test call")
    args = parser.parse_args()
    if not (args.driver_voice or args.ground_crew_voice):
        parser.error("choose --driver-voice, --ground-crew-voice or both")

    jobs = []
    for cue, voice in (("signal_at_danger", args.driver_voice), ("brake_test", args.ground_crew_voice)):
        if voice is None:
            continue
        output = args.directory / f"{cue}.mp3"
        existing = [path for path in (output, output.with_suffix(".wav")) if path.is_file()]
        if len(existing) > 1:
            parser.error(f"supply only one existing WAV or MP3 for {cue}")
        if existing:
            print(f"Kept {existing[0]}")
        else:
            jobs.append((cue, voice, output))
    if not jobs:
        return

    key = os.environ.get("ELEVENLABS_API_KEY", "").strip()
    if not key and sys.stdin.isatty():
        key = getpass("ElevenLabs API key: ").strip()
    if not key:
        parser.error("set ELEVENLABS_API_KEY or run from a terminal to enter the key privately")

    try:
        args.directory.mkdir(mode=0o700, parents=True, exist_ok=True)
        for cue, voice, output in jobs:
            write_clip(output, render(key, voice, RADIO_LINES[cue]))
            print(f"Wrote {output}")
    except (OSError, ValueError) as error:
        parser.exit(1, f"{error}\n")


if __name__ == "__main__":
    main()
