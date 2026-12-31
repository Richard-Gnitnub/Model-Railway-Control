//! A restart must distinguish an absent journal from a different or unreadable one.

use std::{fs, path::Path, time::Instant};

use model_railway_control::{
    handover::Outcome,
    maryport_live::{
        CabRequest, LiveFeatures, replay_operating_session, with_maryport_live,
        with_maryport_live_features,
    },
};

use super::{CheckpointStore, DETECTOR_VERSION, SavedCheckpoint};

fn with_store(
    name: &str,
    test: impl FnOnce(&mut CheckpointStore) -> Result<(), String>,
) -> Result<(), String> {
    let dir = std::env::temp_dir().join(format!("maryport-{name}-{}", std::process::id()));
    fs::create_dir(&dir).unwrap();
    let result = CheckpointStore::create(&dir.join("session.json")).and_then(|mut store| {
        assert!(store.load()?.is_none());
        test(&mut store)
    });
    fs::remove_dir_all(dir).unwrap();
    result
}

#[test]
fn a_restart_accepts_only_the_exact_published_journal() -> Result<(), String> {
    let features = LiveFeatures {
        session_recovery: true,
        ..LiveFeatures::default()
    };
    let now = Instant::now();
    let alternative = with_maryport_live_features(37, None, None, features, |other| {
        let request = CabRequest::StartDrill {
            run_id: 37,
            client: "cab".into(),
        };
        assert_eq!(other.command(request, now)?, Outcome::Applied);
        let report = other.operating_session_report().unwrap();
        assert_eq!(report.inputs.len(), 1);
        assert_eq!(replay_operating_session(&report)?, report);
        SavedCheckpoint::capture(other, 37, true)
    })?;
    with_store("identity", |store| {
        with_maryport_live_features(37, None, None, features, |live| {
            let request = CabRequest::Start {
                run_id: 37,
                client: "cab".into(),
            };
            assert_eq!(live.command(request, now)?, Outcome::Applied);
            let before = live.operating_session_report().unwrap();
            assert_eq!(before.inputs.len(), 1);
            assert!(!live.snapshot().state.railway.locks.is_empty());
            assert!(store.load_current_session(live).is_none());
            store.sync(live)?;
            // A clean revision must leave the last published journal untouched.
            let original = fs::read(&store.path).unwrap();
            store.sync(live)?;
            assert!(!store.directory_dirty);
            assert_eq!(fs::read(&store.path).unwrap(), original);
            let mut wrong_version = store.load_current_session(live).unwrap();
            wrong_version.version = DETECTOR_VERSION;
            let mut wrong_run = store.load()?.unwrap();
            wrong_run.run_id += 1;

            // The signal drill is replayable and has the same run and input count.
            for other in [wrong_version, wrong_run, alternative] {
                let bytes = serde_json::to_vec(&other).unwrap();
                fs::write(&store.path, &bytes).unwrap();
                assert!(store.load()?.is_some());
                assert!(store.load_current_session(live).is_none());
                assert_eq!(fs::read(&store.path).unwrap(), bytes);
                assert_eq!(live.operating_session_report().unwrap(), before);
            }
            fs::write(&store.path, original).unwrap();
            assert!(store.load_current_session(live).is_some());
            live.tick(now);
            assert!(store.load_current_session(live).is_none());
            store.sync(live)?;
            assert!(store.load_current_session(live).is_some());
            Ok(())
        })
    })
}

#[test]
fn detector_hold_restores_only_as_a_detector_checkpoint() -> Result<(), String> {
    with_store("detector-format", |store| {
        let locks = with_maryport_live(40, |live| {
            let now = Instant::now();
            let request = CabRequest::StartDrill {
                run_id: 40,
                client: "cab".into(),
            };
            assert_eq!(live.command(request, now)?, Outcome::Applied);
            for _ in 0..60 {
                live.tick(now);
                if live.checkpoint_revision().is_some() {
                    break;
                }
            }
            let locks = live.snapshot().state.railway.locks;
            assert_eq!(locks["block:up-ne-liftout"].locomotive, "passenger");
            store.sync(live)?;
            assert_eq!(store.load()?.unwrap().version, DETECTOR_VERSION);
            assert!(store.load_current_session(live).is_none());
            Ok(locks)
        })?;
        with_maryport_live(41, |fresh| {
            store.load()?.unwrap().restore(fresh)?;
            let state = fresh.snapshot().state;
            assert_eq!(state.railway.locks, locks);
            assert!(state.detector_hold.is_some());
            Ok(())
        })
    })
}

#[test]
fn a_checkpoint_needs_a_filename_and_an_accessible_parent() -> Result<(), String> {
    let error = CheckpointStore::open(Path::new(".")).err().unwrap();
    assert!(error.contains("expected a checkpoint file path"));
    with_store("missing-directory", |store| {
        // A file in place of a directory reports NotADirectory, not a new layout.
        fs::write(&store.path, b"existing journal").unwrap();
        let existing = store.require_unused().unwrap_err();
        assert!(existing.contains("refusing to overwrite"));
        store.path.push("session.json");
        let inaccessible = store.require_unused().unwrap_err();
        assert!(inaccessible.contains("cannot check checkpoint"));
        assert!(store.load().is_err());
        let bytes = fs::read(store.path.parent().unwrap()).unwrap();
        assert_eq!(bytes, b"existing journal");
        Ok(())
    })
}
