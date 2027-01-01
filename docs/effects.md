# Weather, sound and dispatch

[Home](../README.md) · [Progress](PROGRESS.md) · [Roadmap](ROADMAP.md)

Use the [Actions package](start.md#run-the-headless-simulation). Run commands
from the installation directory.

- [Run Maryport with layout effects](#run-maryport-with-layout-effects)
- [Dispatch Maryport by text or voice](#dispatch-maryport-by-text-or-voice)

## Run Maryport with layout effects

Use the [local TV bundle](start.md#watch-the-simulation-on-a-tv) and start the
signalled virtual timetable with layout effects.

```sh
target/release/model-railway-control serve-maryport target/tv-display/index.html \
  127.0.0.1:8850 700 --layout-effects
```

Open the [TV display](http://127.0.0.1:8850/tv) and turn on layout sound. Start
the timetable from the [cab](http://127.0.0.1:8850/cab). The clock starts at
16:30 and advances ten layout minutes per simulation tick.

### Maryport weather and daylight

The [R13 signalled timetable](r13-archive.md#earlier-timetable) includes the
ribbon on both screens, including during the XO3 drill. Use the cab to change
conditions for the whole layout. Add `--layout-effects` to enable sound
controls. The weather-only setting adds no radio calls or detector readings.

Choose **Operating date** in the live cab. Select any
day from 2000 through 2099. New sessions start on 21 March 2026. Changing the
date keeps the current local time. Midnight advances to the next day and
recalculates the four light times. **Season** jumps to the corresponding 2026
preset below. The displayed season follows the meteorological months.

**Weather** sets one simulated condition for the whole layout. The cab and TV
share the same clock and daylight phase. The map stays still through rain, fog
and changes of light. Turning off **Scene effects** hides the weather icon and
mutes layout sound. Date and weather changes have no effect on movement, locks,
signals or braking.

The [Rust calendar](../src/maryport_live/layout_effects/calendar.rs) applies the
[UK clock rules](https://www.gov.uk/when-do-the-clocks-change) independently of
the computer's clock and time zone. To see spring forward, select 28 March 2026
and start the timetable. After midnight on 29 March, 00:50 GMT advances to 02:00
BST. In October the repeated hour runs twice. Edits into a missing hour are
refused. An edit to a different date with an ambiguous time chooses its first
occurrence. The banner identifies the time zone of the light events if it
differs from the current clock.

First and last light use
[civil twilight](https://aa.usno.navy.mil/faq/RST_defs). Outside the four
reference dates below, the controller estimates events offline for
[Maryport](https://www.geonames.org/2642927) using
[USNO solar coordinates](https://aa.usno.navy.mil/faq/sun_approx) and the
[solar hour angle](https://gml.noaa.gov/grad/solcalc/solareqns.PDF). Times are
rounded to the nearest minute. The simulation changes phase on the first
ten-minute tick at or after each event.

| Season | Reference day in 2026 | First light | Sunrise | Sunset | Last light |
| --- | --- | ---: | ---: | ---: | ---: |
| Spring | [21 March](https://sunrisealmanac.com/uk/england/maryport/2026/march/) GMT | 05:38 | 06:14 | 18:29 | 19:05 |
| Summer | [21 June](https://sunrisealmanac.com/uk/england/maryport/2026/june/) BST | 03:39 | 04:37 | 21:55 | 22:52 |
| Autumn | [21 September](https://sunrisealmanac.com/uk/england/maryport/2026/september/) BST | 06:21 | 06:58 | 19:15 | 19:51 |
| Winter | [21 December](https://sunrisealmanac.com/uk/england/maryport/2026/december/) GMT | 07:50 | 08:35 | 15:49 | 16:34 |

### Try a scene in the cab

Open **Sliders** in the weather ribbon on the [R13 cab](http://127.0.0.1:8814/cab).
The TV follows the cab. Drag to preview a value and release to apply it.
The scene controls are also available when running with `--layout-effects`.

| Control | What changes |
| --- | --- |
| Weather | Choose clear, rain or fog across Maryport. |
| Season | Jump to the matching 2026 reference date above. Use **Operating date** for a specific day. |
| Layout time | Select any local minute from 00:00 to 23:59. The gold part of the track shows daylight. Use the arrow keys for one-minute steps. |
| Hold time | Keep the lighting and clock fixed while the timetable continues. **Resume time** advances ten minutes per tick from the selected time. |

To check winter sunset, select **Winter** and **Hold time**. Set the time to
15:48 and move one minute forward. The ribbon changes from **Day** to
**Dusk** at 15:49. Closing the panel keeps the selection. A held clock stays
marked **Time held** on both screens. Train movement, signal proof, cab
timeouts and route locks still follow their normal rules.

Time edits and clock holds replay and survive a saved-session restart.
The clock refuses the missing spring hour. Selecting a new time in the
repeated autumn hour uses its first occurrence. Selecting the current minute
keeps its existing offset.

Date and season changes replay and survive restart. Older recordings keep their
original fixed or repeating seasonal times and omit unsupported controls. Keep
the original checkpoint for rollback. Older executables can reject sessions recorded with newer clock controls.

### Layout sound and radio

Movement sounds follow observed departures, block entries and arrivals. In the
signal protection drill, the driver calls Maryport box after stopping under lock
at the Up lift-out with proof lost. Routine signal changes stay visible on the
TV. The crew requests a brake test after verified coupling at standstill. The TV
keeps the track map in place as calls and timetable details change. Weather,
cues and their evidence replay with the timetable.
[RSSB Rule Book S4 on trains detained at signals](https://www.rssb.co.uk/standards-catalogue/CatalogueItem/GERT8000-S4-Iss-5)

The verified TV includes its standard audio. Optional voice customisation
requires a separate source build. Keep that build outside the installation.
Use `--radio-voices /path/to/exports` when building the TV bundle to install
your own dialogue recordings. Export each conversation from ElevenLabs Studio as
one WAV or MP3. Use the base names `signal_at_danger`, `brake_test`,
`wagon_set_out`, `train_separation` and `wagon_pickup`. Supply only one format
per cue. The first two have bundled fallback voices. The set-out, separation and
pickup calls need local recordings for speech. Keep named voice exports in your
local voice directory.
[ElevenLabs WAV and MP3 export](https://elevenlabs.io/docs/help-center/product/core-capabilities/text-to-speech/how-do-i-download-generated-files-from-text-to-speech)

Add the optional
[phone operator station](operations.md#run-the-tv-and-phone-operator-station) to
drive from a paired phone during the same session.

### Generate ElevenLabs crew voices

This optional developer example needs Python 3 and a separate source tree
at the commit in `target/evidence/BUILD.json`. From that source tree, run
`mkdir -p target/release` and copy the matching executable into `target/release/`.
Write the custom display only to that tree's `target/tv-display/index.html`.
Leave the installed controller and verified display together and unchanged.

Studio is the preferred recording workflow. Keep private recordings and the
resulting custom HTML out of public CI. To use your Studio exports for playback,
put them in your local voice directory and run the TV builder with the
downloaded simulator.

```sh
voice_dir="$HOME/.local/share/maryport/radio-voices"
python3 tools/tv-display/build-data.py target/release/model-railway-control tests/fixtures \
  --html target/tv-display/index.html --radio-voices "$voice_dir"
```

The existing optional API script covers the original two calls. Choose the
driver and ground crew voices in ElevenLabs **My Voices** and copy their voice
IDs. Use an API key restricted to **Text to Speech**. Replace the two voice ID
placeholders below. The generator prompts privately for the key when run in a
terminal, or reads `ELEVENLABS_API_KEY` from the local environment. It requests
only the missing clips in the chosen directory.
[Find voice IDs](https://elevenlabs.io/docs/help-center/technical/how-do-i-find-the-voice-id-of-my-voices-via-the-website-and-api)
· [API authentication](https://elevenlabs.io/docs/api-reference/authentication)

```sh
voice_dir="$HOME/.local/share/maryport/radio-voices"
python3 tools/tv-display/sound/generate-elevenlabs-cues.py "$voice_dir" \
  --driver-voice DRIVER_VOICE_ID --ground-crew-voice CREW_VOICE_ID
```

After optional API generation, run the same TV builder command. Restart the
simulator with the rebuilt bundle. Playback uses the local clips even when
offline. Cab microphone recognition is a separate browser feature.

## Dispatch Maryport by text or voice

Use the [local TV bundle](start.md#watch-the-simulation-on-a-tv), then start a
signalled session with live language enabled.

```sh
target/release/model-railway-control serve-maryport target/tv-display/index.html \
  127.0.0.1:8870 800 --live-language --layout-effects
```

Open the [cab](http://127.0.0.1:8870/cab) and [TV](http://127.0.0.1:8870/tv).
Start the timetable. In the cab, send **Send passenger via Up main** once the
opening shunt clears the route. The request window lasts 20 simulation ticks. If
no request succeeds, the timetable requests that service automatically at the
end of the window.

On localhost or HTTPS, choose **Speak command** in a browser that supports
speech recognition. Where offered, **Install offline speech** downloads the
browser’s British English pack. Without a local pack the browser may use its
online speech service. Review or edit the transcript, then choose
**Send command**. The paired phone cab also accepts typed requests over private
HTTP.
[Browser speech recognition](https://developer.mozilla.org/en-US/docs/Web/API/SpeechRecognition)

The cab shows the recognised train and route alongside the result. Both inputs
use the B07 parser and the current timetable, lease and interlocking checks. The
interpreter accepts a single named movement, such as
**Send passenger via Up main** or **Move passenger via Down main**. Maryport
records submitted text, source, context and outcome in replay. Microphone audio
stays outside the controller.
