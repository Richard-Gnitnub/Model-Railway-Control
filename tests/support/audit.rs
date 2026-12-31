//! Reopen the private files independently of the server and wait for complete rows.
use std::{
    fs,
    path::{Path, PathBuf},
    thread,
    time::{Duration, Instant},
};

pub fn journal(home: Option<&Path>, session: u64) -> PathBuf {
    let root = home.map(PathBuf::from).unwrap_or_else(|| {
        std::env::var_os("XDG_STATE_HOME")
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
            .unwrap_or_else(|| {
                let home = std::env::var_os("HOME").unwrap();
                PathBuf::from(home).join(".local/state")
            })
    });
    root.join("model-railway-control/audit")
        .join(format!("{session}.jsonl"))
}

pub fn read(home: Option<&Path>, session: u64, expected: usize) -> String {
    let journal = journal(home, session);
    let count = journal.with_extension("count");
    let deadline = Instant::now() + Duration::from_secs(3);
    let data = loop {
        let data = fs::read_to_string(&journal).unwrap_or_default();
        if data.matches('\n').count() >= expected {
            break data;
        }
        assert!(Instant::now() < deadline, "missing private decisions");
        thread::sleep(Duration::from_millis(10));
    };
    assert_eq!(data.lines().count(), expected);
    let total = fs::read_to_string(&count).unwrap();
    assert_eq!(total.trim().parse::<usize>().unwrap(), expected);
    #[cfg(unix)]
    for file in [journal, count] {
        use std::os::unix::fs::MetadataExt;
        let info = file.symlink_metadata().unwrap();
        assert!(info.is_file());
        assert_eq!(info.nlink(), 1);
        assert_eq!(info.mode() & 0o777, 0o600);
    }
    data
}
