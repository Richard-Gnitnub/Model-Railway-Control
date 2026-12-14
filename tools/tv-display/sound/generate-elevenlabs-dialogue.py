"""Export one scripted, multi-speaker radio conversation as a local MP3."""

import argparse
import json
from pathlib import Path
import re

from elevenlabs_api import check_voice, read_api_key, render_mp3, voice_id, write_clip


MAX_DIALOGUE_CHARACTERS = 2_000
MAX_DIALOGUE_VOICES = 10


def voice_assignment(value):
    speaker, separator, voice = value.partition("=")
    if not separator or not re.fullmatch(r"[a-z][a-z0-9_]{0,63}", speaker):
        raise argparse.ArgumentTypeError("expected speaker=VOICE_ID with a lower-case speaker name")
    return speaker, voice_id(voice)


def load_dialogue(manifest, voices):
    with manifest.open(encoding="utf-8") as script:
        data = json.load(script)
    turns = data.get("turns") if isinstance(data, dict) else None
    if not isinstance(turns, list) or not turns:
        raise ValueError("the script needs a nonempty turns array")

    used_speakers = set()
    inputs = []
    for index, turn in enumerate(turns, start=1):
        if not isinstance(turn, dict):
            raise ValueError(f"turn {index} needs a speaker and text")
        speaker, line = turn.get("speaker"), turn.get("text")
        if not isinstance(speaker, str) or speaker not in voices:
            raise ValueError(f"turn {index} needs a speaker with a matching --voice")
        if not isinstance(line, str) or not line.strip():
            raise ValueError(f"turn {index} needs nonempty text")
        used_speakers.add(speaker)
        inputs.append({"text": line.strip(), "voice_id": voices[speaker]})

    if voices.keys() != used_speakers:
        raise ValueError("each --voice must match a speaker in the script")
    voice_ids = set(voices.values())
    if not 2 <= len(voice_ids) <= MAX_DIALOGUE_VOICES or len(voice_ids) != len(used_speakers):
        raise ValueError("the script needs 2 to 10 speakers with distinct voice IDs")
    if sum(len(turn["text"]) for turn in inputs) > MAX_DIALOGUE_CHARACTERS:
        raise ValueError(f"keep each conversation within {MAX_DIALOGUE_CHARACTERS:,} characters")
    return inputs


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("manifest", type=Path, help="JSON script with speaker and text in each turn")
    parser.add_argument("output", type=Path, help="new MP3 path")
    parser.add_argument("--voice", action="append", type=voice_assignment, required=True, metavar="SPEAKER=ID")
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--dry-run", action="store_true", help="validate the script locally")
    mode.add_argument("--check-voices", action="store_true", help="check the key and voice IDs without generating audio")
    args = parser.parse_args()
    voices = dict(args.voice)
    if len(voices) != len(args.voice):
        parser.error("give each speaker one --voice")
    if args.output.suffix.lower() != ".mp3":
        parser.error("output must have an .mp3 suffix")
    try:
        inputs = load_dialogue(args.manifest, voices)
        if args.dry_run:
            print(f"Ready to render {len(inputs)} turns with {len(voices)} voices.")
            return
        if not args.check_voices and (args.output.exists() or args.output.is_symlink()):
            parser.error("the MP3 output already exists")
        key = read_api_key(parser)
        if args.check_voices:
            for voice in voices.values():
                check_voice(key, voice)
            print(f"ElevenLabs authenticated and returned {len(voices)} matching voice IDs.")
            return
        args.output.parent.mkdir(mode=0o700, parents=True, exist_ok=True)
        audio = render_mp3(
            key,
            "/v1/text-to-dialogue",
            {"inputs": inputs, "model_id": "eleven_v3", "language_code": "en"},
        )
        write_clip(args.output, audio)
        print(f"Wrote {args.output}")
    except (OSError, ValueError) as error:
        parser.exit(1, f"{error}\n")


if __name__ == "__main__":
    main()
