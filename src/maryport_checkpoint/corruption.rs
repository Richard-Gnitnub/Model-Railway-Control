//! Reject damaged files without losing the evidence or consuming the fresh session.

use std::{fs, time::Instant};

use model_railway_control::{
    handover::{Outcome, SessionRecoveryReason},
    maryport_live::{
        CabRequest, LiveFeatures, LiveStatus, MaryportLive, replay_operating_session,
        with_maryport_live_features,
    },
};
use serde_json::{Value, json};

use super::CheckpointStore;

const FEATURES: LiveFeatures = LiveFeatures {
    session_recovery: true,
    live_language: false,
    layout_effects: false,
};

fn with_save(
    name: &str,
    test: impl FnOnce(&CheckpointStore, &[u8], &mut MaryportLive<'_, '_>) -> Result<(), String>,
) -> Result<(), String> {
    let pid = std::process::id();
    let dir = std::env::temp_dir().join(format!("maryport-{name}-{pid}"));
    fs::create_dir(&dir).unwrap();
    let path = dir.join("session.json");
    let locks = with_maryport_live_features(31, None, None, FEATURES, |live| {
        let mut store = CheckpointStore::open(&path)?;
        let start = CabRequest::Start {
            run_id: 31,
            client: "station".into(),
        };
        let now = Instant::now();
        assert_eq!(live.command(start, now)?, Outcome::Applied);
        live.tick(now);
        store.sync(live)?;
        Ok(live.snapshot().state.railway.locks)
    })?;
    assert_eq!(locks["point:xo3-yard"].locomotive, "shunter");
    let original = fs::read(&path).unwrap();
    let result = with_maryport_live_features(32, None, None, FEATURES, |live| {
        let store = CheckpointStore::open(&path)?;
        let fresh = live.operating_session_report();
        test(&store, &original, live)?;
        assert_eq!(live.snapshot().status, LiveStatus::Ready);
        assert_eq!(live.operating_session_report(), fresh);
        assert_eq!(live.operating_checkpoint_revision(), None);

        fs::write(&path, &original).unwrap();
        store.load()?.unwrap().restore(live)?;
        let state = live.snapshot().state;
        assert_eq!(state.railway.locks, locks);
        let hold = state.session_recovery.unwrap();
        assert_eq!(hold.reason, SessionRecoveryReason::Restart);
        assert!(!hold.ready());
        let report = live.operating_session_report().unwrap();
        assert_eq!(replay_operating_session(&report)?, report);
        assert_eq!(fs::read(&path).unwrap(), original);
        Ok(())
    });
    fs::remove_dir_all(dir).unwrap();
    result
}

fn reject(store: &CheckpointStore, live: &mut MaryportLive<'_, '_>, bytes: &[u8]) {
    let before = live.operating_session_report();
    fs::write(&store.path, bytes).unwrap();
    if let Ok(saved) = store.load() {
        let checkpoint = saved.expect("damage must never look like a missing checkpoint");
        assert!(checkpoint.restore(live).is_err());
    }
    assert_eq!(fs::read(&store.path).unwrap(), bytes);
    assert_eq!(live.operating_session_report(), before);
    assert_eq!(live.snapshot().status, LiveStatus::Ready);
}

#[test]
fn corrupted_session_files_allow_retry_with_the_original_bytes() -> Result<(), String> {
    with_save("corrupt", |store, original, live| {
        let valid: Value = serde_json::from_slice(original).unwrap();
        assert_eq!(valid["version"], 2);
        reject(store, live, b"");
        reject(store, live, &original[..original.len() / 2]);
        let mut damaged = valid.clone();
        for version in [1, 99] {
            damaged["version"] = json!(version);
            reject(store, live, &serde_json::to_vec(&damaged).unwrap());
        }

        let mut reordered = valid.clone();
        let inputs = reordered["recording"]["inputs"].as_array_mut().unwrap();
        inputs.swap(0, 1);
        reject(store, live, &serde_json::to_vec(&reordered).unwrap());
        let mut missing = valid.clone();
        let events = &mut missing["recording"]["handover"]["scenario"]["events"];
        events.as_array_mut().unwrap().pop().unwrap();
        reject(store, live, &serde_json::to_vec(&missing).unwrap());

        let mut unlocked = valid;
        let steps = &mut unlocked["recording"]["handover"]["steps"];
        let last = steps.as_array_mut().unwrap().last_mut().unwrap();
        let locks = last["state"]["railway"]["locks"].as_object_mut().unwrap();
        locks.remove("point:xo3-yard").unwrap();
        reject(store, live, &serde_json::to_vec(&unlocked).unwrap());
        Ok(())
    })
}

#[test]
fn unstarted_timetable_is_not_a_saved_session() -> Result<(), String> {
    with_save("unstarted", |store, original, live| {
        let mut file: Value = serde_json::from_slice(original).unwrap();
        let ready = live.operating_session_report().unwrap();
        assert_eq!(replay_operating_session(&ready)?, ready);
        file["recording"] = serde_json::to_value(ready).unwrap();
        reject(store, live, &serde_json::to_vec(&file).unwrap());
        Ok(())
    })
}

fn reject_run_id(id: u64) -> Result<(), String> {
    with_save(&format!("run-{id}"), |store, original, _| {
        let mut file: Value = serde_json::from_slice(original).unwrap();
        file["run_id"] = json!(id);
        let bytes = serde_json::to_vec(&file).unwrap();
        fs::write(&store.path, &bytes).unwrap();
        assert!(store.load().is_err(), "invalid run ID {id}");
        assert_eq!(fs::read(&store.path).unwrap(), bytes);
        Ok(())
    })
}

#[test]
fn zero_run_id_is_refused_at_load() -> Result<(), String> {
    reject_run_id(0)
}

#[cfg(unix)]
#[test]
fn a_broken_checkpoint_link_cannot_start_a_fresh_run() -> Result<(), String> {
    with_save("link", |store, _, _| {
        fs::remove_file(&store.path).unwrap();
        assert!(store.load()?.is_none());
        std::os::unix::fs::symlink("missing.json", &store.path).unwrap();
        assert!(store.load().is_err());
        assert!(store.path.is_symlink());
        fs::remove_file(&store.path).unwrap();
        Ok(())
    })
}

#[test]
fn run_id_above_the_browser_safe_integer_limit_is_refused_at_load() -> Result<(), String> {
    reject_run_id(1 << 53)
}
