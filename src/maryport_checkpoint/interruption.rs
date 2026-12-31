//! Exercise storage failures before and after the directory entry changes.

use std::{
    fs,
    io::{self, Write},
    time::Instant,
};

use model_railway_control::{
    handover::Outcome,
    maryport_live::{CabRequest, LiveFeatures, MaryportLive, with_maryport_live_features},
};

use super::CheckpointStore;

const FEATURES: LiveFeatures = LiveFeatures {
    session_recovery: true,
    layout_effects: false,
    live_language: false,
};

fn with_session(
    name: &str,
    test: impl FnOnce(&mut CheckpointStore, &MaryportLive<'_, '_>) -> Result<(), String>,
) -> Result<(), String> {
    let dir = std::env::temp_dir().join(format!("maryport-{name}-{}", std::process::id()));
    fs::create_dir(&dir).unwrap();
    let mut store = CheckpointStore::open(&dir.join("session.json"))?;
    let result = with_maryport_live_features(10, None, None, FEATURES, |live| {
        let start = CabRequest::Start {
            run_id: 10,
            client: "cab".into(),
        };
        assert_eq!(live.command(start, Instant::now())?, Outcome::Applied);
        test(&mut store, live)
    });
    drop(store);
    fs::remove_dir_all(dir).unwrap();
    result
}

#[test]
fn interrupted_writer_preserves_the_committed_session_and_locks() -> Result<(), String> {
    with_session("partial", |store, live| {
        store.sync(live)?;
        let committed = fs::read(&store.path).unwrap();
        let locks = live.snapshot().state.railway.locks;
        assert!(!locks.is_empty());
        let result = super::StagedFile::write(&store.path, |writer| {
            writer.write_all(&committed[..committed.len() / 2])?;
            writer.flush()?;
            Err(io::ErrorKind::Interrupted.into())
        });
        let error = result.err().expect("interrupted temporary write");
        assert_eq!(error.kind(), io::ErrorKind::Interrupted);
        assert_eq!(fs::read(&store.path).unwrap(), committed);
        let files = fs::read_dir(store.path.parent().unwrap()).unwrap();
        assert_eq!(files.count(), 2, "temporary file left behind");
        with_maryport_live_features(11, None, None, FEATURES, |fresh| {
            store.load_committed()?.restore(fresh)?;
            let state = fresh.snapshot().state;
            assert_eq!(state.railway.locks, locks);
            assert!(!state.session_recovery.unwrap().ready());
            store.sync(fresh)?;
            assert_eq!(store.load()?.unwrap().run_id, 11);
            Ok(())
        })
    })
}

#[test]
fn failed_rename_cleans_its_temporary_file_and_allows_the_same_revision() -> Result<(), String> {
    with_session("rename", |store, live| {
        fs::create_dir(&store.path).unwrap();
        assert!(store.sync(live).is_err());
        fs::remove_dir(&store.path).unwrap();
        let files = fs::read_dir(store.path.parent().unwrap()).unwrap();
        assert_eq!(files.count(), 1, "only the writer lock should remain");
        store.sync(live)?;
        assert_eq!(store.load()?.unwrap().run_id, 10);
        Ok(())
    })
}

#[cfg(target_os = "linux")]
#[test]
fn retry_after_removal_must_sync_the_directory_without_deleting_again() -> Result<(), String> {
    use model_railway_control::maryport_live::with_maryport_live;

    with_session("remove", |store, live| {
        store.sync(live)?;
        with_maryport_live(11, |ready| {
            // Linux refuses fsync on /dev/null. Leave the real pathname intact.
            let bad = fs::File::open("/dev/null").unwrap();
            let directory = std::mem::replace(&mut store.directory, bad);
            assert!(store.sync(ready).is_err());
            assert!(!store.path.exists());
            assert!(store.sync(ready).is_err());
            store.directory = directory;
            store.sync(ready)?;
            assert!(store.load()?.is_none());
            Ok(())
        })
    })
}

#[cfg(target_os = "linux")]
#[test]
fn reset_after_a_failed_directory_sync_removes_the_published_file() -> Result<(), String> {
    use std::os::unix::fs::MetadataExt;

    use model_railway_control::maryport_live::with_maryport_live;

    with_session("publish", |store, live| {
        let bad = fs::File::open("/dev/null").unwrap();
        let directory = std::mem::replace(&mut store.directory, bad);
        assert!(store.sync(live).is_err());
        assert_eq!(store.load()?.unwrap().run_id, 10);
        let published = store.path.metadata().unwrap().ino();
        assert!(store.sync(live).is_err());
        assert_eq!(store.path.metadata().unwrap().ino(), published);
        store.directory = directory;
        with_maryport_live(11, |ready| {
            store.sync(ready)?;
            assert!(store.load()?.is_none());
            Ok(())
        })
    })
}
