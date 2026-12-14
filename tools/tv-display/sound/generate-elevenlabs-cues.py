"""Generate local Maryport radio clips with the ElevenLabs Text to Speech API."""

import argparse
from pathlib import Path

from elevenlabs_api import read_api_key, render_mp3, voice_id, write_clip
from radio_lines import RADIO_LINES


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

    key = read_api_key(parser)
    try:
        args.directory.mkdir(mode=0o700, parents=True, exist_ok=True)
        for cue, voice, output in jobs:
            audio = render_mp3(
                key,
                f"/v1/text-to-speech/{voice}",
                {"text": RADIO_LINES[cue], "model_id": "eleven_multilingual_v2"},
            )
            write_clip(output, audio)
            print(f"Wrote {output}")
    except (OSError, ValueError) as error:
        parser.exit(1, f"{error}\n")


if __name__ == "__main__":
    main()
