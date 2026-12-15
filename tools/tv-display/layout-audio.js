(function () {
  "use strict";

  const radioClips = /*__RADIO_CLIPS__*/ {};
  const replyTimes = /*__RADIO_REPLIES__*/ {};
  const crews = {
    brake_test: { first: "derek", reply: "nick", fraction: 0.55 },
    train_separation: { first: "nick", reply: "john", fraction: 0.8 },
    wagon_pickup: { first: "nick", reply: "derek", fraction: 0.7 },
  };
  const durations = { departure: 0.72, passing: 0.52, arrival: 0.76 };

  function noiseGenerator() {
    let seed = 46327;
    return () => {
      seed = (Math.imul(1664525, seed) + 1013904223) >>> 0;
      return seed / 2147483648 - 1;
    };
  }

  function soundBuffer(context, duration, sample) {
    const length = Math.ceil(duration * context.sampleRate);
    const buffer = context.createBuffer(1, length, context.sampleRate);
    const samples = buffer.getChannelData(0);
    for (let index = 0; index < length; index++) {
      samples[index] = sample(index / context.sampleRate);
    }
    return buffer;
  }

  function motionSound(context, kind, shunter) {
    const duration = durations[kind];
    const circuit = Math.PI * 2;
    const random = noiseGenerator();
    let phase = 0;
    let rumble = 0;
    let lastRumble = 0;
    const engineRatio = shunter ? 0.76 : 1;
    return soundBuffer(context, duration, (time) => {
      const progress = time / duration;
      let frequency = 83 - 27 * progress;
      if (kind === "departure") frequency = 39 + 42 * progress;
      if (kind === "arrival") frequency = 70 - 39 * progress;
      phase += frequency * engineRatio * circuit / context.sampleRate;
      const noise = random();
      rumble += 0.07 * (noise - rumble);
      const hiss = rumble - lastRumble;
      lastRumble = rumble;
      const diesel = (Math.sin(phase) + 0.4 * Math.sin(phase * 2) + 0.21 * Math.sin(phase * 3))
        * (0.18 + 0.10 * Math.cos(phase / 4));
      const jointPhase = time % (shunter ? 0.22 : 0.16);
      const joints = jointPhase < 0.022 ? hiss * Math.exp(-jointPhase * 180) * 2.1 : 0;
      const wheelNoise = kind === "arrival" ? hiss * progress * 2.4 : 0.43 * rumble;
      const envelope = Math.sin(Math.PI * progress) ** 0.76;
      return (diesel + joints + wheelNoise) * envelope;
    });
  }

  function createMaryportLayoutAudio(onSpeaker) {
    let context = null;
    let master = null;
    let enabled = false;
    let enableRevision = 0;
    let readyClips;
    let run = null;
    let online = false;
    let cueId = 0;
    let yardId = 0;
    let weather = "clear";
    let audibleWeather = "clear";
    let ambience = null;
    let radio = null;
    let pendingCrew = null;
    let weatherBuffer = null;
    const motionBuffers = new Map();
    const decodedClips = new Map();
    const active = new Set();

    function disconnect(note) {
      if (!active.delete(note)) return;
      if (note.replyTimer !== undefined) {
        clearTimeout(note.replyTimer);
        onSpeaker(note.kind, null);
      }
      for (const node of note.nodes) node.disconnect();
      if (radio === note) radio = null;
      if (ambience === note) ambience = null;
    }

    function stop(note) {
      if (!note || !active.has(note)) return;
      note.source.stop();
      disconnect(note);
    }

    function silence() {
      if (master) master.gain.value = 0;
      pendingCrew = null;
      for (const note of active) stop(note);
      audibleWeather = "clear";
    }

    function play(buffer, level, pan, bandpass = null, loop = false) {
      const source = context.createBufferSource();
      source.buffer = buffer;
      source.loop = loop;
      const nodes = [source];
      let input = source;
      if (bandpass) {
        for (const [type, frequency] of bandpass) {
          const filter = context.createBiquadFilter();
          filter.type = type;
          filter.frequency.value = frequency;
          input.connect(filter);
          input = filter;
          nodes.push(filter);
        }
      }
      if (Number.isFinite(pan) && typeof context.createStereoPanner === "function") {
        const panner = context.createStereoPanner();
        panner.pan.value = Math.max(-0.9, Math.min(0.9, pan));
        input.connect(panner);
        input = panner;
        nodes.push(panner);
      }
      const volume = context.createGain();
      volume.gain.value = level;
      input.connect(volume).connect(master);
      nodes.push(volume);
      const note = { source, nodes };
      active.add(note);
      source.onended = () => disconnect(note);
      source.start();
      return note;
    }

    function refreshWeather() {
      if (!online || !enabled || context.state !== "running") return;
      master.gain.value = 0.72;
      if (weather === audibleWeather) return;
      stop(ambience);
      audibleWeather = weather;
      if (weather === "clear") return;
      if (!weatherBuffer) {
        const random = noiseGenerator();
        let noise = 0;
        weatherBuffer = soundBuffer(context, 2.8, () => {
          noise = 0.55 * noise + 0.45 * random();
          return noise;
        });
      }
      const filters = weather === "rain"
        ? [["highpass", 680], ["lowpass", 7200]]
        : [["lowpass", 330]];
      ambience = play(weatherBuffer, weather === "rain" ? 0.10 : 0.045, null, filters, true);
    }

    function playMotion(cue, panForBlock) {
      const weatherVoices = (ambience ? 1 : 0) + (radio ? 1 : 0);
      if (active.size - weatherVoices >= 4) return;
      const shunter = cue.locomotive === "shunter";
      const key = `${cue.kind}:${shunter}`;
      if (!motionBuffers.has(key)) motionBuffers.set(key, motionSound(context, cue.kind, shunter));
      const pan = typeof panForBlock === "function" ? panForBlock(cue.block) : 0;
      play(motionBuffers.get(key), 0.46, pan);
    }

    function playRadio(cue, timed = true) {
      const buffer = decodedClips.get(cue.kind);
      if (!buffer || (radio && cue.kind !== "signal_at_danger")) return;
      stop(radio);
      const note = play(buffer, 0.43, 0, [["highpass", 320], ["lowpass", 3700]]);
      radio = note;
      note.kind = cue.kind;
      const crew = timed && crews[cue.kind];
      if (crew || cue.kind === "signal_at_danger") note.incidentId = cue.id;
      if (crew) {
        onSpeaker(cue.kind, crew.first);
        const durationMs = buffer.duration * 1000;
        const offset = replyTimes[cue.kind];
        const replyMs = offset && offset < durationMs
          ? offset : durationMs * crew.fraction;
        note.replyTimer = setTimeout(() => onSpeaker(cue.kind, crew.reply), replyMs);
      }
      note.source.onended = () => {
        disconnect(note);
        playPendingCrew();
      };
    }

    function playPendingCrew() {
      if (!pendingCrew || radio || !online || !enabled || context.state !== "running") return;
      const cue = pendingCrew;
      pendingCrew = null;
      playRadio(cue);
    }

    async function enable() {
      const request = ++enableRevision;
      try {
        if (!context || context.state === "closed") {
          const AudioContext = globalThis.AudioContext ?? globalThis.webkitAudioContext;
          if (!AudioContext) return false;
          context = new AudioContext();
          master = context.createGain();
          master.gain.value = 0;
          const limiter = context.createDynamicsCompressor();
          limiter.threshold.value = -18;
          limiter.ratio.value = 6;
          master.connect(limiter).connect(context.destination);
          context.addEventListener("statechange", () => {
            if (context.state !== "running") silence();
            else refreshWeather();
          });
          motionBuffers.clear();
          weatherBuffer = null;
          decodedClips.clear();
          readyClips = Promise.allSettled(Object.entries(radioClips).map(async ([kind, sources]) => {
            for (const base64 of sources) {
              try {
                const bytes = Uint8Array.from(atob(base64), (character) => character.charCodeAt(0));
                decodedClips.set(kind, await context.decodeAudioData(bytes.buffer));
                return;
              } catch {
                // If the browser cannot decode an export, try any remaining source for this cue.
              }
            }
          }));
        }
        await Promise.all([context.resume(), readyClips]);
        if (request !== enableRevision || context.state !== "running") return false;
        enabled = true;
        refreshWeather();
        return true;
      } catch {
        if (request === enableRevision) mute();
        return false;
      }
    }

    function mute() {
      enableRevision++;
      enabled = false;
      silence();
    }

    function update(scene) {
      if (!scene.online || !Number.isSafeInteger(scene.runId)) {
        if (online) silence();
        online = false;
        return;
      }
      const cues = Array.isArray(scene.cues) ? scene.cues : [];
      const latest = cues.reduce((max, cue) => Number.isSafeInteger(cue.id) ? Math.max(max, cue.id) : max, 0);
      // Consume even a cue whose current proof no longer permits playback.
      const available = scene.cueIsCurrent ? cues.filter(scene.cueIsCurrent) : cues.slice();
      // The journal and layout effects each have their own sequence numbers.
      const yard = scene.yardCall;
      if (yard && scene.cueIsCurrent?.(yard)) available.push(yard);
      const fresh = online && run === scene.runId
        ? available.filter((cue) => Number.isSafeInteger(cue.id) && cue.id > (cue === yard ? yardId : cueId)
          && cue.tick <= scene.tick && scene.tick - cue.tick <= 2)
        : [];
      if (run !== scene.runId) silence();
      cueId = run === scene.runId ? Math.max(latest, cueId) : latest;
      yardId = Math.max(run === scene.runId ? yardId : 0, Number.isSafeInteger(yard?.id) ? yard.id : 0);
      run = scene.runId;
      online = true;
      weather = ["rain", "fog"].includes(scene.weather) ? scene.weather : "clear";
      if (!enabled || context.state !== "running") return;
      const current = (kind, id) => available.some((cue) => cue.kind === kind && cue.id === id);
      if (pendingCrew && !current(pendingCrew.kind, pendingCrew.id)) pendingCrew = null;
      const crew = fresh.find((cue) => cue.kind === "wagon_pickup" || cue.kind === "wagon_set_out");
      if (crew && decodedClips.has(crew.kind)) pendingCrew = crew;
      if (radio?.incidentId !== undefined && !current(radio.kind, radio.incidentId)) stop(radio);
      refreshWeather();
      for (const cue of fresh) {
        if (Object.hasOwn(durations, cue.kind)) playMotion(cue, scene.panForBlock);
      }
      const call = fresh.find((cue) => cue.kind === "signal_at_danger")
        ?? fresh.find((cue) => cue.kind === "train_separation")
        ?? fresh.find((cue) => cue.kind === "brake_test");
      // At faster simulation speeds the earlier set-out exchange can
      // still be playing. Keep the brake call only while its proof holds.
      if (call?.kind === "brake_test" && scene.brakeDrill && radio && decodedClips.has(call.kind)) pendingCrew = call;
      else if (call) playRadio(call, call.kind !== "brake_test" || Boolean(scene.brakeDrill));
      playPendingCrew();
    }

    return { enable, mute, update, hasClip: (kind) => Object.hasOwn(radioClips, kind) };
  }

  globalThis.createMaryportLayoutAudio = createMaryportLayoutAudio;
}());
