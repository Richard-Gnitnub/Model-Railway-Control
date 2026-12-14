"""Shared API and local MP3 export helpers for the Maryport radio tools."""

import argparse
from getpass import GetPassWarning, getpass
from http.client import HTTPSConnection, HTTPException
import json
import os
import re
import sys
from tempfile import NamedTemporaryFile
import warnings

from radio_audio import MAX_RADIO_CLIP_BYTES, starts_with_mp3_frame

MP3_FORMAT = "mp3_44100_128"


def voice_id(value):
    if not re.fullmatch(r"[A-Za-z0-9_-]{1,128}", value):
        raise argparse.ArgumentTypeError("expected a voice ID from ElevenLabs My Voices")
    return value


def read_api_key(parser):
    key = os.environ.get("ELEVENLABS_API_KEY", "").strip()
    if not key and sys.stdin.isatty():
        try:
            with warnings.catch_warnings():
                warnings.simplefilter("error", GetPassWarning)
                key = getpass("ElevenLabs API key: ").strip()
        except (EOFError, GetPassWarning):
            parser.error("the terminal could not accept the key privately")
    if not key:
        parser.error("set ELEVENLABS_API_KEY or run from a terminal to enter the key privately")
    if not re.fullmatch(r"[\x21-\x7e]+", key):
        parser.error("the API key must be a single line of printable characters")
    return key


def request(key, path, *, payload=None):
    headers = {"xi-api-key": key, "Accept": "application/json"}
    if payload is not None:
        headers.update({"Content-Type": "application/json", "Accept": "audio/mpeg"})
        path = f"{path}?output_format={MP3_FORMAT}"
    connection = HTTPSConnection("api.elevenlabs.io", timeout=30)
    try:
        connection.request(
            "POST" if payload is not None else "GET",
            path,
            body=json.dumps(payload).encode() if payload is not None else None,
            headers=headers,
        )
        response = connection.getresponse()
        if response.status != 200:
            permission = "Voices read access" if payload is None else "Text to Speech access and credits"
            hint = {
                401: f" Check the API key and its {permission}.",
                403: f" Check the key's {permission}.",
                404: " Check that the voice is available in your ElevenLabs workspace.",
                429: " Check the account limits before retrying.",
            }.get(response.status, "")
            raise ValueError(f"ElevenLabs returned HTTP {response.status}.{hint}")
        data = response.read(MAX_RADIO_CLIP_BYTES + 1)
        if len(data) > MAX_RADIO_CLIP_BYTES:
            raise ValueError("ElevenLabs response exceeds the TV bundle's 4 MiB limit.")
        return data
    except (OSError, HTTPException) as error:
        raise ValueError(f"ElevenLabs request failed ({type(error).__name__}).") from None
    finally:
        connection.close()


def render_mp3(key, path, payload):
    audio = request(key, path, payload=payload)
    if not starts_with_mp3_frame(audio):
        raise ValueError("ElevenLabs did not return MP3 audio.")
    return audio


def check_voice(key, voice):
    try:
        data = json.loads(request(key, f"/v1/voices/{voice}"))
    except (json.JSONDecodeError, UnicodeError):
        raise ValueError("ElevenLabs did not return voice details.") from None
    if not isinstance(data, dict) or data.get("voice_id") != voice:
        raise ValueError("ElevenLabs did not return the requested voice ID.")


def write_clip(output, audio):
    # Keep half-written downloads out of the TV bundle and preserve existing clips.
    with NamedTemporaryFile(dir=output.parent) as staged:
        staged.write(audio)
        staged.flush()
        os.link(staged.name, output)
