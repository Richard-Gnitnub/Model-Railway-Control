//! Durable checkpoints for virtual Maryport holds and operating sessions.

#[cfg(test)]
mod corruption;
#[cfg(test)]
mod identity;
#[cfg(test)]
mod interruption;

use std::{
    fs::{self, File, OpenOptions},
    io::{self, BufWriter, Write},
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

use model_railway_control::{
    handover::HandoverReport,
    maryport_live::{MaryportLive, OperatingSessionReport},
};
use serde::{Deserialize, Serialize};
#[cfg(unix)]
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt};

const DETECTOR_VERSION: u32 = 1;
const SESSION_VERSION: u32 = 2;
pub(super) const RUN_ID_LIMIT: u64 = 1 << 53; // Browser JSON parses integers as Number.

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct SavedCheckpoint {
    version: u32,
    pub run_id: u64,
    recording: Recording,
}

#[derive(Deserialize, Serialize)]
#[serde(untagged)]
enum Recording {
    Detector(Box<HandoverReport>),
    Session(Box<OperatingSessionReport>),
}

impl SavedCheckpoint {
    fn capture(live: &MaryportLive<'_, '_>, run_id: u64, operating: bool) -> Result<Self, String> {
        let (version, recording) = if operating {
            let report = live
                .operating_session_report()
                .ok_or("missing operating session checkpoint")?;
            (SESSION_VERSION, Recording::Session(Box::new(report)))
        } else {
            (
                DETECTOR_VERSION,
                Recording::Detector(Box::new(live.report())),
            )
        };
        Ok(Self {
            version,
            run_id,
            recording,
        })
    }

    pub fn restore(self, live: &mut MaryportLive<'_, '_>) -> Result<(), String> {
        match (self.version, self.recording) {
            (DETECTOR_VERSION, Recording::Detector(recording)) => {
                live.restore_checkpoint(*recording)
            }
            (SESSION_VERSION, Recording::Session(recording)) => {
                live.restore_operating_checkpoint(&recording)
            }
            _ => Err("unsupported Maryport checkpoint format".to_owned()),
        }
    }
}

pub struct CheckpointStore {
    path: PathBuf,
    latest: PathBuf,
    directory: File,
    _lock: File,
    create_only: bool,
    published: Option<(u64, usize)>,
    directory_dirty: bool,
}

impl CheckpointStore {
    pub fn create(path: &Path) -> Result<Self, String> {
        let mut store = Self::open(path)?;
        store.require_unused()?;
        store.create_only = true;
        Ok(store)
    }

    fn require_unused(&self) -> Result<(), String> {
        for file in [&self.path, &self.latest] {
            let entry = metadata(file).map_err(|e| format!("cannot check checkpoint: {e}"))?;
            if entry.is_some() {
                return Err("refusing to overwrite Maryport checkpoint evidence".into());
            }
        }
        Ok(())
    }

    pub fn open(path: &Path) -> Result<Self, String> {
        let open = || -> io::Result<Self> {
            let name = path
                .file_name()
                .ok_or_else(|| io::Error::other("expected a checkpoint file path"))?;
            let parent = path
                .parent()
                .filter(|parent| !parent.as_os_str().is_empty());
            let parent = parent.unwrap_or(Path::new(".")).canonicalize()?;
            let directory = File::open(&parent)?;
            let path = parent.join(name);
            let latest = latest_record(&path)?;
            let lock = private_file()
                .read(true)
                .create(true)
                .truncate(false)
                .open(with_suffix(&path, ".lock"))?;
            lock.try_lock().map_err(io::Error::other)?;
            Ok(Self {
                path,
                latest,
                directory,
                _lock: lock,
                create_only: false,
                published: None,
                directory_dirty: false,
            })
        };
        open().map_err(|error| {
            format!(
                "cannot open Maryport checkpoint {}: {error}",
                path.display()
            )
        })
    }

    fn read(&self) -> Result<Option<(SavedCheckpoint, Vec<u8>)>, String> {
        let read = || -> io::Result<Option<(SavedCheckpoint, Vec<u8>)>> {
            // Preserve an existing link, including one with a missing target.
            match metadata(&self.path)? {
                Some(info) if info.is_file() => {}
                Some(_) => return Err(io::Error::other("expected a regular checkpoint file")),
                None => return Ok(None),
            }
            let bytes = fs::read(&self.path)?;
            let saved: SavedCheckpoint = serde_json::from_slice(&bytes)?;
            if !matches!(saved.version, DETECTOR_VERSION | SESSION_VERSION) {
                return Err(io::Error::other("unsupported checkpoint version"));
            }
            if !(1..RUN_ID_LIMIT).contains(&saved.run_id) {
                return Err(io::Error::other("invalid checkpoint run ID"));
            }
            Ok(Some((saved, bytes)))
        };
        read().map_err(|error| {
            format!(
                "cannot read Maryport checkpoint {}: {error}",
                self.path.display()
            )
        })
    }

    #[cfg(test)]
    fn load(&self) -> Result<Option<SavedCheckpoint>, String> {
        Ok(self.read()?.map(|(saved, _)| saved))
    }

    // Compare the exact bytes decoded above, including the run, scenario and
    // ordered history. Never derive the expected revision from the journal.
    fn verify_latest(&self, bytes: &[u8]) -> Result<(), String> {
        let read = || {
            self.check_record_directory()?;
            let info = self.latest.symlink_metadata()?;
            if !info.is_file() {
                return Err(io::Error::other("expected a regular state record"));
            }
            #[cfg(unix)]
            {
                // A bind mount can alias the journal without adding a link.
                let journal = self.path.metadata()?;
                if (info.dev(), info.ino()) == (journal.dev(), journal.ino())
                    || info.nlink() != 1
                    || info.mode() & 0o077 != 0
                {
                    return Err(io::Error::other("shared or linked state record"));
                }
            }
            fs::read(&self.latest)
        };
        let context = "cannot verify the latest committed Maryport state";
        let latest = read().map_err(|error| format!("{context}: {error}"))?;
        if bytes != latest {
            return Err("Maryport checkpoint does not match the latest committed state".into());
        }
        Ok(())
    }

    fn check_record_directory(&self) -> io::Result<()> {
        let parent = self.latest.parent().expect("private state directory");
        if parent.canonicalize()? != parent {
            return Err(io::Error::other("redirected private state directory"));
        }
        Ok(())
    }

    pub fn load_committed(&self) -> Result<SavedCheckpoint, String> {
        let (saved, bytes) = self.read()?.ok_or("missing Maryport checkpoint")?;
        self.verify_latest(&bytes)?;
        Ok(saved)
    }

    /// A cab restart must use the exact session already committed by this
    /// writer. Even a valid, replayable older journal could lose a route lock.
    pub fn load_current_session(&self, live: &MaryportLive<'_, '_>) -> Option<SavedCheckpoint> {
        let (saved, bytes) = self.read().ok().flatten()?;
        let Recording::Session(report) = &saved.recording else {
            return None;
        };
        if saved.version != SESSION_VERSION
            || live.operating_checkpoint_revision() != Some((saved.run_id, report.inputs.len()))
            || live.operating_session_report().as_ref() != Some(report.as_ref())
        {
            return None;
        }
        self.verify_latest(&bytes).ok()?;
        Some(saved)
    }

    pub fn sync(&mut self, live: &MaryportLive<'_, '_>) -> Result<(), String> {
        let operating = live.operating_checkpoint_revision();
        let checkpoint = operating.or_else(|| live.checkpoint_revision());
        let commit_error = |error: io::Error| {
            format!(
                "cannot commit Maryport checkpoint {}: {error}",
                self.path.display()
            )
        };
        if checkpoint != self.published {
            self.check_record_directory().map_err(commit_error)?;
            if let Some((run_id, _)) = checkpoint {
                let saved = SavedCheckpoint::capture(live, run_id, operating.is_some())?;
                self.publish(&saved).map_err(commit_error)?;
            } else {
                fs::remove_file(&self.path).map_err(commit_error)?;
                fs::remove_file(&self.latest).map_err(commit_error)?;
            }
            // Rename or unlink has taken effect even if the directory sync fails.
            self.published = checkpoint;
            self.create_only = checkpoint.is_none();
            self.directory_dirty = true;
        }
        if self.directory_dirty {
            self.directory.sync_all().map_err(commit_error)?;
            File::open(self.latest.parent().expect("private state directory"))
                .and_then(|directory| directory.sync_all())
                .map_err(commit_error)?;
            self.directory_dirty = false;
        }
        Ok(())
    }

    fn publish(&self, saved: &SavedCheckpoint) -> io::Result<()> {
        let bytes = serde_json::to_vec(saved)?;
        let journal = StagedFile::write(&self.path, |w| w.write_all(&bytes))?;
        let record = StagedFile::write(&self.latest, |w| w.write_all(&bytes))?;
        // Stage both before changing either destination. An interruption
        // between publications leaves a mismatch, never a usable fallback.
        if self.create_only {
            journal.create()?;
            record.create()
        } else {
            record.replace()?;
            journal.replace()
        }
    }
}

fn metadata(path: &Path) -> io::Result<Option<fs::Metadata>> {
    match path.symlink_metadata() {
        Ok(info) => Ok(Some(info)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    }
}

struct StagedFile<'a> {
    path: &'a Path,
    temporary: PathBuf,
}

impl<'a> StagedFile<'a> {
    fn write(
        path: &'a Path,
        write: impl FnOnce(&mut BufWriter<&File>) -> io::Result<()>,
    ) -> io::Result<Self> {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(io::Error::other)?;
        let temporary = with_suffix(
            path,
            &format!(".tmp-{}-{}", std::process::id(), now.as_nanos()),
        );
        let file = private_file().create_new(true).open(&temporary)?;
        let staged = Self { path, temporary };
        let mut writer = BufWriter::new(&file);
        write(&mut writer)?;
        writer.flush()?;
        file.sync_all()?;
        Ok(staged)
    }

    fn create(mut self) -> io::Result<()> {
        // A destination restored since the cab opened must win the race.
        fs::hard_link(&self.temporary, self.path)?;
        // The record must have one link before the cab receives a reply.
        fs::remove_file(&self.temporary)?;
        self.temporary.clear();
        Ok(())
    }

    fn replace(mut self) -> io::Result<()> {
        fs::rename(&self.temporary, self.path)?;
        self.temporary.clear();
        Ok(())
    }
}

impl Drop for StagedFile<'_> {
    fn drop(&mut self) {
        if !self.temporary.as_os_str().is_empty() {
            let _ = fs::remove_file(&self.temporary);
        }
    }
}

// Use a stable slot per canonical destination, outside the journal backup.
// A fresh process never scans other slots for an alternative it could accept.
fn latest_record(path: &Path) -> io::Result<PathBuf> {
    let state = std::env::var_os("XDG_STATE_HOME")
        .map(PathBuf::from)
        .filter(|dir| dir.is_absolute())
        .or_else(|| {
            std::env::var_os("HOME")
                .map(PathBuf::from)
                .filter(|dir| dir.is_absolute())
                .map(|dir| dir.join(".local/state"))
        })
        .ok_or_else(|| io::Error::other("cannot locate private Maryport state"))?;
    let mut builder = fs::DirBuilder::new();
    #[cfg(unix)]
    builder.mode(0o700);
    builder.recursive(true).create(&state)?;
    let root = state.canonicalize()?.join("model-railway-control/maryport");
    if path.starts_with(&root) {
        return Err(io::Error::other(
            "checkpoint inside private state directory",
        ));
    }
    let mut components = path.components();
    components.next();
    let latest = root.join(components.as_path());
    builder.create(latest.parent().expect("private state directory"))?;
    Ok(latest)
}

fn private_file() -> OpenOptions {
    let mut options = OpenOptions::new();
    options.write(true);
    #[cfg(unix)]
    options.mode(0o600);
    options
}

fn with_suffix(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(suffix);
    name.into()
}
