# B08 BD4N monitor for Raspberry Pi Pico 2

The standalone monitor converts four supervised BD4N analogue levels and an independent DCC feed into ten GPIO assertions for the EX-CSB1's MCP23017. It never sends locomotive, turnout or power commands. The Rust bench writer interprets the corresponding DCC-EX sensor reports and owns route authority.

This is a qualification build. Thresholds and timings below are provisional for the proposed B08 circuit. Measure the actual rail and occupied and clear voltages, including the lightest intended detection load. Confirm that those ranges remain disjoint after supply, divider, leakage and output drop tolerances. Confirm MCP23017 polarity and observation times before using the resulting inputs for route authority. Hardware configuration, flashing and any powered checks require separate approval.

## Pin assignment

GPIO numbers are Pico 2 GP labels. Verify pinout, divider and logic isolation before connecting equipment.

| Pico 2 GPIO | Direction and signal |
| --- | --- |
| GP2, GP3 | Digital input. Falling edges of positive and negative rail-polarity optocoupler outputs, respectively. The probes watch the same protected district at BD4N `INA` and `INB`. Use external 3.3 V pull-ups on the isolated output side. |
| GP4, GP5 | I²C0 SDA and SCL at 100 kHz. Use the local bidirectional level shifter between the Pico's 3.3 V bus and the ADS1115's nominal 5 V bus. ADS1115 address `0x48`. |
| GP6 and GP7, GP8 and GP9, GP10 and GP11, GP12 and GP13 | Output pairs for DS1 through DS4. First pin in each pair drives the clear transistor. Second drives occupied. ADS1115 AIN0–AIN3 correspond to DS1–DS4. |
| GP14, GP15 | Validity and heartbeat transistor drives. |
| GP26 / ADC0 | Monitor supply measurement through the external 10 kΩ / 10 kΩ VBUS divider. The ADC conversion uses a nominal 3.3 V reference. Check the reference and divider against the installed equipment. |

A high drive turns on the external transistor and pulls the station-side input low. Low or unpowered drive must release the transistor. The firmware writes inactive levels before enabling output, disables digital input buffers on those drives, writes the GPIO group together and uses a 100 ms watchdog. Verify the external bias and off/reset states of the installed silicon, including RP2350 erratum E9 if applicable. The independent physical traction cut-out and isolated rail probes remain part of the rig. [Pico 2 pinout and hardware](https://www.raspberrypi.com/documentation/microcontrollers/pico-series.html), [RP2350 stepping and E9](https://www.raspberrypi.com/news/rp2350-a4-rp2354-and-a-new-hacking-challenge/).

## Evidence and candidate limits

- Both optocoupler inputs must produce alternating edges. The decoder requires a DCC preamble, matching paired half-bits, a three- to six-byte packet and a valid XOR checksum. It acquires proof after two valid packets. It rejects malformed traffic, a stuck input, coalesced edges and queue overruns. It expires proof when edges are absent for 12 ms or a valid packet is absent for 60 ms. Candidate observed half-bit windows are 48–68 μs for one and 85–10,000 μs for zero. A zero pair may total at most 12 ms. Check the installed station's waveform and enabled modes, including any interruptions created by RailCom. [NMRA DCC electrical standards](https://www.nmra.org/index-nmra-standards-and-recommended-practices), [packet framing](https://www.nmra.org/sites/default/files/standards/sandrp/DCC/S/s-92-2004-07.pdf).
- The firmware starts a single-shot ADS1115 conversion per channel. It observes busy then ready, checks the channel and configuration and rejects incomplete or late reads. Supply and all four channel readings must be newer than 25 ms. The candidate supply window is 4.75–5.25 V. At a valid measured supply, 29–37% of supply reads clear and 43–53% reads occupied. Other levels give unknown for that channel. Clearing an occupancy assertion requires 80 ms of consecutive fresh clear readings. A positive occupancy reading withdraws a clear assertion immediately. [ADS1115 datasheet](https://www.ti.com/lit/ds/symlink/ads1115.pdf).
- A channel fault forces both drives for that channel inactive for at least 100 ms. Loss of waveform, ADC or supply proof forces all outputs inactive for at least 100 ms and requires fresh readings and packet proof. Heartbeat changes level every 125 ms while the monitor remains valid. Qualify station debounce and report timing so the host sees the invalid hold and heartbeat edges. The Rust feedback age must accommodate these edges and measured polling jitter.
- End-of-line sensing covers the supervised conductors from the termination to the receiver. A detector fault on the far side of that termination can still resemble clear. The DCC monitor proves the detector feed. A disconnected individual block rail feed requires independent rail-voltage and known-load checks.

## Offline tests and build

GitHub Actions runs the deterministic monitor tests with its host C compiler. These tests exercise the portable logic. The job does not build an image, flash a board or qualify physical inputs.

```sh
sh firmware/bd4n-pico2/test.sh
```

The tested cross-build uses [Pico SDK 2.2.0](https://github.com/raspberrypi/pico-sdk/releases/tag/2.2.0) at commit `a1438dff1d38bd9c65dbd693f0e5db4b9ae91779`, Arm GNU Toolchain 13.2.Rel1 and [picotool 2.2.0-a4](https://github.com/raspberrypi/pico-sdk-tools/releases/tag/v2.2.0-4). For a separate firmware build, provision those tools on an approved Actions runner. The following commands document the existing cross-build recipe. No USB or UART runtime interface is enabled.

```sh
cmake -S firmware/bd4n-pico2 -B target/bd4n-pico2 \
  -DPICO_BOARD=pico2 -DPICO_SDK_PATH=/path/to/pico-sdk \
  -DPICO_TOOLCHAIN_PATH=/path/to/arm-gnu-toolchain \
  -Dpicotool_DIR=/path/to/picotool-package \
  -DFETCHCONTENT_FULLY_DISCONNECTED=ON -DCMAKE_BUILD_TYPE=Release
cmake --build target/bd4n-pico2
```

This produces `target/bd4n-pico2/bd4n_pico2.uf2` and its ELF. Building and inspecting these files use no attached board.
