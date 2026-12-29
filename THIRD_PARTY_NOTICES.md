# Third-party notices

Browser checks use [Playwright](https://github.com/microsoft/playwright) 1.62.1
under Apache-2.0 and [Monocart Coverage Reports](https://github.com/cenfun/monocart-coverage-reports)
3.3.2 under MIT. The [npm lockfile](tools/gui-checks/package-lock.json) records
the test dependencies. These tools run in CI and stay outside the simulator package.

The Rust application uses [Serde](https://github.com/serde-rs/serde) and [Serde JSON](https://github.com/serde-rs/json) for the scenario and report format. Both provide MIT or Apache-2.0 licence options. Their exact versions, transitive dependencies and source checksums are recorded in [Cargo.lock](Cargo.lock). GNU GPL version 3 text is reproduced verbatim under the Free Software Foundation's permission to distribute the unmodified licence text.

The browser operator station uses [qrcode](https://docs.rs/crate/qrcode/0.14.1) to encode the pairing invitation and [getrandom](https://docs.rs/crate/getrandom/0.3.4) for system-generated pairing credentials. Both provide MIT or Apache-2.0 licence options. The QR encoder builds without optional image features.

The two original Maryport radio calls were rendered with [eSpeak NG](https://github.com/espeak-ng/espeak-ng). The repository includes the [regeneration script](tools/tv-display/sound/generate-radio-cues.py) and the rendered WAV files. The TV build reads the WAV files directly and can run offline.

GitHub Actions checks out the source using [actions/checkout](https://github.com/actions/checkout), an MIT-licensed workflow dependency pinned to its release commit. The [workflow](.github/workflows/bootstrap.yml) also pins the MIT-licensed [cache](https://github.com/actions/cache), [upload](https://github.com/actions/upload-artifact) and [download](https://github.com/actions/download-artifact) actions. [Install Action](https://github.com/taiki-e/install-action) installs [cargo-audit](https://github.com/RustSec/rustsec/tree/main/cargo-audit) and [cargo-llvm-cov](https://github.com/taiki-e/cargo-llvm-cov) for CI. Apache-2.0 terms are available for each. The simulator package contains none of these CI tools.

The optional BD4N monitor build links against the [Raspberry Pi Pico SDK 2.2.0](https://github.com/raspberrypi/pico-sdk/tree/a1438dff1d38bd9c65dbd693f0e5db4b9ae91779). The SDK is supplied separately with its [BSD 3-Clause licence](https://github.com/raspberrypi/pico-sdk/blob/a1438dff1d38bd9c65dbd693f0e5db4b9ae91779/LICENSE.TXT) and notices. Arm GNU Toolchain and picotool are separate build tools.

## Agent skills

These repository skills adapt [Matt Pocock’s skills](https://github.com/mattpocock/skills/tree/558baad362af1352fb24c7998d758ba15ed8d581/skills)
to this project. They stay outside the simulator package.

- **Core guidance** · `writing-for-agents`, `tdd`, `diagnosing-bugs`, `code-review`.
- **Research and handoff** · `research`, `handoff`.
- **Requirements** · `domain-modeling`, `grilling`.
- **Design** · `codebase-design`, `prototype`, `improve-codebase-architecture`.
- **Planning** · `wayfinder`, `to-spec`, `to-tickets`.
- **Delivery** · `implement`, `pr`.
- **Documentation and review** · `retro`, `perfect-docs`.

The `grilling` adaptation includes `grill-me` and `grill-with-docs`.
The upstream `pr` skill credits [show-me](https://github.com/humanlayer/skills/blob/main/plugins/show-me/skills/show-me/SKILL.md)
by Dex Horthy of HumanLayer.

```text
MIT License

Copyright (c) 2026 Matt Pocock

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.
```
