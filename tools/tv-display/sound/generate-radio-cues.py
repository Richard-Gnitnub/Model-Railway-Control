"""Regenerate the original Maryport radio lines using the eSpeak NG 1.51 library.

The tracked clips use its British English voice. The TV build reads the sampled
WAVs and can run without the synthesizer.
"""

import array
import ctypes as c
from ctypes.util import find_library
from pathlib import Path
import wave


LINES = {
    "signal_at_danger": (
        "Maryport box, passenger driver here. Standing at the Up lift-out signal at danger.",
        157,
        44,
    ),
    "brake_test": (
        "Ground crew to driver. Coupling confirmed. Start the brake test.",
        151,
        53,
    ),
}


def main():
    library = find_library("espeak-ng")
    if library is None:
        raise SystemExit("Install the eSpeak NG library and its English voice data to regenerate.")
    engine = c.CDLL(library)
    callback_type = c.CFUNCTYPE(c.c_int, c.POINTER(c.c_short), c.c_int, c.c_void_p)
    engine.espeak_Initialize.argtypes = [c.c_int, c.c_int, c.c_char_p, c.c_int]
    engine.espeak_SetSynthCallback.argtypes = [callback_type]
    engine.espeak_SetVoiceByName.argtypes = [c.c_char_p]
    engine.espeak_SetParameter.argtypes = [c.c_int, c.c_int, c.c_int]
    engine.espeak_Synth.argtypes = [
        c.c_char_p, c.c_size_t, c.c_uint, c.c_int,
        c.c_uint, c.c_uint, c.c_void_p, c.c_void_p,
    ]
    # Synchronous waveform retrieval. The normal TV build reads the two WAVs.
    sample_rate = engine.espeak_Initialize(2, 0, None, 0x8000)
    if sample_rate <= 0 or engine.espeak_SetVoiceByName(b"en") != 0:
        raise SystemExit("Cannot initialise the eSpeak NG British English voice.")

    samples = array.array("h")

    @callback_type
    def collect(chunk, length, _events):
        if chunk and length > 0:
            samples.frombytes(c.string_at(chunk, length * samples.itemsize))
        return 0

    engine.espeak_SetSynthCallback(collect)
    for cue, (phrase, rate, pitch) in LINES.items():
        del samples[:]
        engine.espeak_SetParameter(1, rate, 0)
        engine.espeak_SetParameter(3, pitch, 0)
        message = phrase.encode("utf-8")
        if engine.espeak_Synth(message, len(message) + 1, 0, 1, 0, 1, None, None) != 0:
            raise SystemExit(f"Could not render {cue}.")
        if not samples:
            raise SystemExit(f"No audio rendered for {cue}.")

        # Half-rate mono PCM keeps the offline bundle small. A two-sample
        # average removes the sharpest high frequencies before downsampling.
        pcm = array.array("h", (int((a + b) / 2) for a, b in zip(samples[::2], samples[1::2])))
        while len(pcm) > sample_rate // 20 and not any(pcm[-80:]):
            del pcm[-80:]
        pcm.extend([0] * (sample_rate // 40))
        speech = bytes(max(0, min(255, round(sample / 256 + 128))) for sample in pcm)
        with wave.open(str(Path(__file__).with_name(f"{cue}.wav")), "wb") as clip:
            clip.setnchannels(1)
            clip.setsampwidth(1)
            clip.setframerate(sample_rate // 2)
            clip.writeframes(speech)
    engine.espeak_Terminate()


if __name__ == "__main__":
    main()
