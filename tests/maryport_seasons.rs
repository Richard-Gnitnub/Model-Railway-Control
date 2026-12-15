use std::time::Instant;

use model_railway_control::{
    handover::Outcome,
    maryport_live::{
        CabRequest, LayoutLighting, LayoutSeason, LayoutWeather, LiveFeatures,
        OperatingSessionInput, OperatingSessionReport, replay_operating_session,
        with_maryport_live_features, with_maryport_plan,
    },
};

const FEATURES: LiveFeatures = LiveFeatures {
    layout_effects: true,
    live_language: false,
    session_recovery: true,
};

fn season(run_id: u64, season: LayoutSeason) -> CabRequest {
    CabRequest::SetSeason {
        run_id,
        client: "desk".into(),
        season,
    }
}

fn date(run_id: u64, date: &str) -> CabRequest {
    CabRequest::SetOperatingDate {
        run_id,
        client: "desk".into(),
        date: date.into(),
    }
}

fn layout_time(run_id: u64, minute_of_day: u16) -> CabRequest {
    CabRequest::SetLayoutTime {
        run_id,
        client: "desk".into(),
        minute_of_day,
    }
}

fn clock_hold(run_id: u64, held: bool) -> CabRequest {
    CabRequest::SetClockHeld {
        run_id,
        client: "desk".into(),
        held,
    }
}

fn start() -> CabRequest {
    CabRequest::Start {
        run_id: 1,
        client: "desk".into(),
    }
}

#[test]
fn season_changes_only_the_layout_and_survives_a_restart() -> Result<(), String> {
    let now = Instant::now();
    let saved = with_maryport_live_features(1, None, None, FEATURES, |live| {
        let weather = CabRequest::SetWeather {
            run_id: 1,
            client: "desk".into(),
            weather: LayoutWeather::Rain,
        };
        assert_eq!(live.command(weather, now)?, Outcome::Applied);
        assert_eq!(live.command(start(), now)?, Outcome::Applied);
        let spring = live.snapshot();
        let effects = spring.layout_effects.unwrap();
        assert_eq!(effects.daylight.unwrap().season, LayoutSeason::Spring);
        assert_eq!(effects.operating_date.as_deref(), Some("2026-03-21"));
        assert_eq!(effects.lighting, LayoutLighting::Day);
        assert!(!spring.state.railway.locks.is_empty());
        let winter = || season(1, LayoutSeason::Winter);
        assert_eq!(live.command(winter(), now)?, Outcome::Applied);
        let changed = live.snapshot();
        assert_eq!(changed.revision, spring.revision + 1);
        assert_eq!(changed.state, spring.state);
        let dusk = changed.layout_effects.unwrap();
        assert_eq!(dusk.operating_date.as_deref(), Some("2026-12-21"));
        assert_eq!(dusk.minute_of_day, 990);
        assert_eq!(dusk.lighting, LayoutLighting::Dusk);
        assert_eq!(dusk.weather, LayoutWeather::Rain);
        assert_eq!(dusk.cues, effects.cues);
        assert_eq!(live.command(winter(), now)?, Outcome::Applied);
        assert_eq!(live.snapshot().revision, changed.revision);
        live.tick(now);
        let scene = live.snapshot().layout_effects.unwrap();
        assert_eq!(scene.lighting, LayoutLighting::Night);
        Ok(live.operating_session_report().unwrap())
    })?;
    assert_eq!(replay_operating_session(&saved)?, saved);
    let mut invalid = saved.clone();
    let effects = invalid.layout_effects.as_mut().unwrap();
    effects.daylight.as_mut().unwrap().sunset += 1;
    assert!(replay_operating_session(&invalid).is_err());
    with_maryport_live_features(2, None, None, FEATURES, |live| {
        let fresh = live.operating_session_report();
        assert!(live.restore_operating_checkpoint(&invalid).is_err());
        assert_eq!(live.operating_session_report(), fresh);
        live.restore_operating_checkpoint(&saved)?;
        let held = live.snapshot();
        assert_eq!(held.layout_effects, saved.layout_effects);
        let before = &saved.handover.steps.last().unwrap().state;
        assert_eq!(held.state.railway.locks, before.railway.locks);
        assert!(!held.state.session_recovery.unwrap().ready());
        assert!(live.command(season(1, LayoutSeason::Summer), now).is_err());
        let report = live.operating_session_report().unwrap();
        assert_eq!(replay_operating_session(&report)?, report);
        Ok(())
    })
}

#[test]
fn earlier_journals_keep_fixed_lighting_across_replay_and_restart() -> Result<(), String> {
    let now = Instant::now();
    let report = with_maryport_live_features(1, None, None, FEATURES, |live| {
        live.command(start(), now)?;
        for _ in 0..9 {
            live.tick(now);
        }
        Ok(live.operating_session_report().unwrap())
    })?;
    // At 18:00 a pre-season session entered dusk, but spring is still daylight.
    let mut old = serde_json::to_value(report).unwrap();
    let effects = old["layout_effects"].as_object_mut().unwrap();
    assert_eq!(effects["minute_of_day"], 1080);
    assert_eq!(effects["lighting"], "day");
    effects.remove("daylight").unwrap();
    effects.remove("operating_date").unwrap();
    effects.remove("utc_offset_minutes").unwrap();
    effects.remove("daylight_offset_minutes").unwrap();
    effects.insert("lighting".into(), "dusk".into());
    let saved: OperatingSessionReport = serde_json::from_value(old.clone()).unwrap();
    let replay = replay_operating_session(&saved)?;
    assert_eq!(serde_json::to_value(replay).unwrap(), old);
    with_maryport_live_features(2, None, None, FEATURES, |live| {
        live.restore_operating_checkpoint(&saved)?;
        let change = season(2, LayoutSeason::Winter);
        assert_eq!(live.command(change, now)?, Outcome::NoAuthority);
        let restored = live.operating_session_report().unwrap();
        assert_eq!(restored.layout_effects, saved.layout_effects);
        assert_eq!(replay_operating_session(&restored)?, restored);
        Ok(())
    })
}

#[test]
fn undated_seasonal_sessions_repeat_the_preset_after_midnight() -> Result<(), String> {
    let now = Instant::now();
    let saved = with_maryport_live_features(1, None, None, FEATURES, |live| {
        live.command(season(1, LayoutSeason::Summer), now)?;
        let preset = live.snapshot().layout_effects.unwrap().daylight;
        live.command(start(), now)?;
        for _ in 0..45 {
            live.tick(now);
        }
        let mut old = live.operating_session_report().unwrap();
        let effects = old.layout_effects.as_mut().unwrap();
        assert_eq!(effects.minute_of_day, 0);
        assert_eq!(effects.operating_date.as_deref(), Some("2026-06-22"));
        effects.operating_date = None;
        effects.utc_offset_minutes = None;
        effects.daylight_offset_minutes = None;
        effects.daylight = preset;
        Ok(old)
    })?;
    assert_eq!(replay_operating_session(&saved)?, saved);
    with_maryport_live_features(2, None, None, FEATURES, |live| {
        live.restore_operating_checkpoint(&saved)?;
        let change = date(2, "2026-09-23");
        assert_eq!(live.command(change, now)?, Outcome::NoAuthority);
        assert_eq!(live.command(layout_time(2, 0), now)?, Outcome::NoAuthority);
        assert_eq!(
            live.command(clock_hold(2, true), now)?,
            Outcome::NoAuthority
        );
        let restored = live.operating_session_report().unwrap();
        assert_eq!(restored.layout_effects, saved.layout_effects);
        assert_eq!(replay_operating_session(&restored)?, restored);
        Ok(())
    })
}

#[test]
fn operating_date_is_validated_and_replayed_from_inputs_only() -> Result<(), String> {
    let now = Instant::now();
    let saved = with_maryport_live_features(1, None, None, FEATURES, |live| {
        live.command(start(), now)?;
        live.tick(now);
        let before = live.snapshot();
        let journal = live.operating_session_report();
        for invalid in ["2026-02-29", "2026-3-17", "2026-11-31", "2100-01-01"] {
            assert!(live.command(date(1, invalid), now).is_err());
        }
        assert!(live.command(date(2, "2028-02-29"), now).is_err());
        assert_eq!(live.operating_session_report(), journal);
        let leap_day = || date(1, "2028-02-29");
        assert_eq!(live.command(leap_day(), now)?, Outcome::Applied);
        assert_eq!(live.command(leap_day(), now)?, Outcome::Applied);
        let after = live.snapshot();
        assert_eq!(after.revision, before.revision + 1);
        assert_eq!(after.state, before.state);
        let effects = after.layout_effects.unwrap();
        assert_eq!(effects.minute_of_day, 1000);
        assert_eq!(effects.operating_date.as_deref(), Some("2028-02-29"));
        for _ in 1..45 {
            live.tick(now);
        }
        let next = live.snapshot().layout_effects.unwrap();
        assert_eq!(next.operating_date.as_deref(), Some("2028-03-01"));
        assert_eq!(next.minute_of_day, 0);
        assert_ne!(next.daylight, effects.daylight);
        Ok(live.operating_session_report().unwrap())
    })?;
    assert_eq!(replay_operating_session(&saved)?, saved);
    let mut forged = saved.clone();
    forged.layout_effects.as_mut().unwrap().operating_date = Some("2028-03-02".into());
    assert!(replay_operating_session(&forged).is_err());
    with_maryport_live_features(2, None, None, FEATURES, |live| {
        let before = live.operating_session_report();
        assert!(live.restore_operating_checkpoint(&forged).is_err());
        assert_eq!(live.operating_session_report(), before);
        live.restore_operating_checkpoint(&saved)?;
        let restored = live.operating_session_report().unwrap();
        assert_eq!(restored.layout_effects, saved.layout_effects);
        assert_eq!(replay_operating_session(&restored)?, restored);
        Ok(())
    })
}

#[test]
fn ten_minute_ticks_follow_both_uk_clock_changes() -> Result<(), String> {
    let now = Instant::now();
    for (start_date, ticks, previous, next, offset) in [
        ("2026-03-28", 50, 50, 120, 60),
        ("2026-10-24", 56, 110, 60, 0),
    ] {
        with_maryport_live_features(1, None, None, FEATURES, |live| {
            live.command(date(1, start_date), now)?;
            live.command(start(), now)?;
            for _ in 0..ticks {
                live.tick(now);
            }
            let before = live.snapshot().layout_effects.unwrap();
            assert_eq!(before.minute_of_day, previous);
            assert_eq!(before.utc_offset_minutes, Some(60 - offset));
            assert_eq!(before.daylight_offset_minutes, Some(offset));
            live.tick(now);
            let after = live.snapshot().layout_effects.unwrap();
            assert_eq!(after.minute_of_day, next);
            assert_eq!(after.utc_offset_minutes, Some(offset));
            assert_eq!(after.daylight, before.daylight);
            let report = live.operating_session_report().unwrap();
            assert_eq!(replay_operating_session(&report)?, report);
            Ok(())
        })?;
    }
    Ok(())
}

#[test]
fn held_clock_allows_scene_edits_while_the_r13_shunt_continues() -> Result<(), String> {
    let now = Instant::now();
    let features = LiveFeatures {
        session_recovery: true,
        ..LiveFeatures::default()
    };
    let run = |edit: bool| {
        with_maryport_plan(1, None, None, features, true, |live| {
            live.command(start(), now)?;
            live.tick(now);
            if edit {
                let before = live.snapshot();
                let fog = CabRequest::SetWeather {
                    run_id: 1,
                    client: "desk".into(),
                    weather: LayoutWeather::Fog,
                };
                let winter = season(1, LayoutSeason::Winter);
                for request in [clock_hold(1, true), layout_time(1, 470), winter, fog] {
                    assert_eq!(live.command(request, now)?, Outcome::Applied);
                }
                let after = live.snapshot();
                assert_eq!(after.state, before.state);
                assert_eq!(after.revision, before.revision + 4);
                let held = after.layout_effects.unwrap();
                assert!(held.clock_held);
                assert_eq!(held.weather, LayoutWeather::Fog);
                assert_eq!(held.operating_date.as_deref(), Some("2026-12-21"));
                assert_eq!(held.minute_of_day, 7 * 60 + 50);
                assert_eq!(held.lighting, LayoutLighting::Dawn);
                let checkpoint = live.operating_checkpoint_revision();
                live.command(clock_hold(1, true), now)?;
                live.command(layout_time(1, 470), now)?;
                assert_eq!(live.operating_checkpoint_revision(), checkpoint);
                assert_eq!(live.snapshot().revision, after.revision);
            }
            for _ in 0..4 {
                live.tick(now);
            }
            if edit {
                let moving = live.snapshot();
                assert_eq!(moving.state.railway.tick, 5);
                assert_eq!(moving.state.railway.locks.len(), 5);
                let trains = moving.state.railway.locomotives;
                let shunter = trains.iter().find(|train| train.id == "shunter").unwrap();
                assert!(shunter.speed_mm_per_tick > 0);
                assert_eq!(moving.layout_effects.unwrap().minute_of_day, 470);
                live.command(layout_time(1, 1439), now)?;
                live.tick(now);
                live.command(clock_hold(1, false), now)?;
                let resumed = live.snapshot().layout_effects.unwrap();
                assert!(!resumed.clock_held);
                assert_eq!(resumed.minute_of_day, 1439);
                live.tick(now);
                let next = live.snapshot().layout_effects.unwrap();
                assert_eq!(next.operating_date.as_deref(), Some("2026-12-22"));
                assert_eq!(next.minute_of_day, 9);
            } else {
                live.tick(now);
                live.tick(now);
            }
            Ok(live.operating_session_report().unwrap())
        })
    };
    let edited = run(true)?;
    let normal = run(false)?;
    assert_eq!(edited.handover, normal.handover);
    assert_eq!(edited.operating_session, normal.operating_session);
    assert_eq!(replay_operating_session(&edited)?, edited);
    Ok(())
}

#[test]
fn clock_hold_survives_restart_but_cannot_release_recovery() -> Result<(), String> {
    let now = Instant::now();
    let saved = with_maryport_live_features(1, None, None, FEATURES, |live| {
        live.command(layout_time(1, 0), now)?;
        live.command(clock_hold(1, true), now)?;
        live.command(start(), now)?;
        live.tick(now);
        Ok(live.operating_session_report().unwrap())
    })?;
    assert_eq!(replay_operating_session(&saved)?, saved);
    with_maryport_live_features(2, None, None, FEATURES, |live| {
        let ready = live.operating_session_report();
        let mut running = saved.clone();
        running.layout_effects.as_mut().unwrap().clock_held = false;
        let mut invalid = saved.clone();
        invalid.inputs[0] = OperatingSessionInput::SetLayoutTime {
            minute_of_day: 1440,
        };
        for damaged in [running, invalid] {
            assert!(replay_operating_session(&damaged).is_err());
            assert!(live.restore_operating_checkpoint(&damaged).is_err());
            assert_eq!(live.operating_session_report(), ready);
        }
        live.restore_operating_checkpoint(&saved)?;
        let before = live.snapshot();
        let clock = before.layout_effects.unwrap();
        assert!(clock.clock_held);
        assert_eq!(clock.minute_of_day, 0);
        assert!(before.state.recovery_required);
        assert!(!before.state.railway.locks.is_empty());
        assert!(live.command(layout_time(1, 600), now).is_err());
        assert!(live.command(clock_hold(1, false), now).is_err());
        assert_eq!(live.snapshot().revision, before.revision);
        assert_eq!(live.command(clock_hold(2, false), now)?, Outcome::Applied);
        assert_eq!(live.snapshot().state, before.state);
        let report = live.operating_session_report().unwrap();
        assert_eq!(replay_operating_session(&report)?, report);
        Ok(())
    })
}

#[test]
fn layout_time_rejects_impossible_minutes_and_handles_the_repeated_hour() -> Result<(), String> {
    let now = Instant::now();
    with_maryport_live_features(1, None, None, FEATURES, |live| {
        live.command(date(1, "2026-03-29"), now)?;
        live.command(layout_time(1, 50), now)?;
        let journal = live.operating_session_report();
        let revision = live.snapshot().revision;
        for invalid in [60, 90, 119, 1440, u16::MAX] {
            assert!(live.command(layout_time(1, invalid), now).is_err());
        }
        assert_eq!(live.snapshot().revision, revision);
        assert_eq!(live.operating_session_report(), journal);
        live.command(start(), now)?;
        live.tick(now);
        let spring = live.snapshot().layout_effects.unwrap();
        assert_eq!(spring.minute_of_day, 120);
        assert_eq!(spring.utc_offset_minutes, Some(60));

        live.command(date(1, "2026-10-25"), now)?;
        live.command(layout_time(1, 110), now)?;
        let first = live.snapshot().layout_effects.unwrap();
        assert_eq!(first.minute_of_day, 110);
        assert_eq!(first.utc_offset_minutes, Some(60));
        live.tick(now);
        let second = live.snapshot().layout_effects.unwrap();
        assert_eq!(second.minute_of_day, 60);
        assert_eq!(second.utc_offset_minutes, Some(0));
        // Resubmitting 01:00 GMT must not rewind to the first occurrence.
        let change = live.command(layout_time(1, 60), now)?;
        assert_eq!(change, Outcome::Applied);
        assert_eq!(live.snapshot().layout_effects.unwrap(), second);
        let report = live.operating_session_report().unwrap();
        assert_eq!(replay_operating_session(&report)?, report);
        Ok(())
    })
}
