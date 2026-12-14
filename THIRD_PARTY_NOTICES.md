# Third-party notices

The Rust application uses [Serde](https://github.com/serde-rs/serde) and [Serde JSON](https://github.com/serde-rs/json) for the scenario and report format. Both provide MIT or Apache-2.0 licence options. Their exact versions, transitive dependencies and source checksums are recorded in [Cargo.lock](Cargo.lock). GNU GPL version 3 text is reproduced verbatim under the Free Software Foundation's permission to distribute the unmodified licence text.

The browser operator station uses [qrcode](https://docs.rs/crate/qrcode/0.14.1) to encode the pairing invitation and [getrandom](https://docs.rs/crate/getrandom/0.3.4) for system-generated pairing credentials. Both provide MIT or Apache-2.0 licence options. The QR encoder builds without optional image features.

The two original Maryport radio calls were rendered with [eSpeak NG](https://github.com/espeak-ng/espeak-ng). The repository includes the [regeneration script](tools/tv-display/sound/generate-radio-cues.py) and the rendered WAV files. The TV build reads the WAV files directly and can run offline.

GitHub Actions checks out the source using [actions/checkout](https://github.com/actions/checkout), an MIT-licensed workflow dependency pinned to its release commit.

The optional BD4N monitor build links against the [Raspberry Pi Pico SDK 2.2.0](https://github.com/raspberrypi/pico-sdk/tree/a1438dff1d38bd9c65dbd693f0e5db4b9ae91779). The SDK is supplied separately with its [BSD 3-Clause licence](https://github.com/raspberrypi/pico-sdk/blob/a1438dff1d38bd9c65dbd693f0e5db4b9ae91779/LICENSE.TXT) and notices. Arm GNU Toolchain and picotool are separate build tools.
