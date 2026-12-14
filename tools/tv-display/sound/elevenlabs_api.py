"""Shared API and local MP3 export helpers for the Maryport radio tools."""

import argparse
from contextlib import contextmanager
from getpass import GetPassWarning, getpass
from json import JSONDecodeError
import os
from pathlib import Path
import re
import sys
from tempfile import NamedTemporaryFile
import warnings

from radio_audio import MAX_RADIO_CLIP_BYTES, starts_with_mp3_frame

MP3_FORMAT = "mp3_44100_128"
REQUEST_OPTIONS = {"max_retries": 0}
ENV_FILE = Path(__file__).resolve().parents[3] / ".env"
INSTALL_HELP = "Install tools/tv-display/sound/requirements.txt in the Python environment for the radio tools."


def voice_id(value):
    if not re.fullmatch(r"[A-Za-z0-9_-]{1,128}", value):
        raise argparse.ArgumentTypeError("expected a voice ID from ElevenLabs My Voices")
    return value


def read_api_key(parser):
    key = os.environ.get("ELEVENLABS_API_KEY", "").strip()
    if not key and ENV_FILE.is_file():
        from dotenv import dotenv_values

        key = (dotenv_values(ENV_FILE, interpolate=False).get("ELEVENLABS_API_KEY") or "").strip()
    if not key and sys.stdin.isatty():
        try:
            with warnings.catch_warnings():
                warnings.simplefilter("error", GetPassWarning)
                key = getpass("ElevenLabs API key: ").strip()
        except (EOFError, GetPassWarning):
            parser.error("the terminal could not accept the key privately")
    if not key:
        parser.error("run ElevenLabs onboarding, set ELEVENLABS_API_KEY or enter the key at a terminal")
    if not re.fullmatch(r"[\x21-\x7e]+", key):
        parser.error("the API key must be a single line of printable characters")
    return key


@contextmanager
def open_client(parser, *, permission):
    try:
        from elevenlabs import ElevenLabs
        from elevenlabs.core.api_error import ApiError
        from httpx import Client, HTTPError
        from pydantic import ValidationError

        key = read_api_key(parser)
    except ModuleNotFoundError:
        parser.error(INSTALL_HELP)

    with Client(timeout=30, follow_redirects=False) as transport:
        try:
            yield ElevenLabs(api_key=key, timeout=30, httpx_client=transport)
        except ApiError as error:
            hint = {
                401: f" Check the API key and its {permission}.",
                402: " Check your plan and whether it supports the selected voices.",
                403: f" Check the key's {permission}.",
                404: " Check that the voice is available in your ElevenLabs workspace.",
                429: " Check the account limits before retrying.",
            }.get(error.status_code, "")
            raise ValueError(f"ElevenLabs returned HTTP {error.status_code}.{hint}") from None
        except HTTPError as error:
            raise ValueError(f"ElevenLabs request failed ({type(error).__name__}).") from None
        except (JSONDecodeError, ValidationError):
            raise ValueError("ElevenLabs returned malformed data.") from None


def read_mp3(chunks):
    audio = bytearray()
    for chunk in chunks:
        if len(audio) + len(chunk) > MAX_RADIO_CLIP_BYTES:
            raise ValueError("ElevenLabs response exceeds the TV bundle's 4 MiB limit.")
        audio.extend(chunk)
    if not starts_with_mp3_frame(audio):
        raise ValueError("ElevenLabs did not return MP3 audio.")
    return audio


def write_clip(output, audio):
    # Keep half-written downloads out of the TV bundle and preserve existing clips.
    with NamedTemporaryFile(dir=output.parent) as staged:
        staged.write(audio)
        staged.flush()
        os.link(staged.name, output)
