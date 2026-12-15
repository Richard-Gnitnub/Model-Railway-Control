use std::time::Instant;

use model_railway_control::{
    handover::Outcome,
    maryport_live::{
        CabRequest, LayoutLighting, LayoutSeason, LayoutWeather, LiveFeatures,
        OperatingSessionReport, replay_operating_session, with_maryport_live_features,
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
        assert_eq!(effects.lighting, LayoutLighting::Day);
        assert!(!spring.state.railway.locks.is_empty());
        let winter = || season(1, LayoutSeason::Winter);
        assert_eq!(live.command(winter(), now)?, Outcome::Applied);
        let changed = live.snapshot();
        assert_eq!(changed.revision, spring.revision + 1);
        assert_eq!(changed.state, spring.state);
        let dusk = changed.layout_effects.unwrap();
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
