//! Durable checkpoints for virtual Maryport holds and operating sessions.

#[cfg(test)]
mod corruption;
#[cfg(test)]
mod identity;
#[cfg(test)]
mod interruption;

use std::{
    fs::{self, File, OpenOptions},
    io::{self, BufReader, BufWriter, Write},
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

use model_railway_control::{
    handover::HandoverReport,
    maryport_live::{MaryportLive, OperatingSessionReport},
};
use serde::{Deserialize, Serialize};
#[cfg(unix)]
use std::os::unix::fs::OpenOptionsExt;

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
    directory: File,
    _lock: File,
    published: Option<(u64, usize)>,
    directory_dirty: bool,
}

impl CheckpointStore {
    pub fn open(path: &Path) -> Result<Self, String> {
        let open = || -> io::Result<Self> {
            if path.file_name().is_none() {
                return Err(io::Error::other("expected a checkpoint file path"));
            }
            let parent = path
                .parent()
                .filter(|parent| !parent.as_os_str().is_empty());
            let directory = File::open(parent.unwrap_or(Path::new(".")))?;
            let lock = private_file()
                .read(true)
                .create(true)
                .truncate(false)
                .open(with_suffix(path, ".lock"))?;
            lock.try_lock().map_err(io::Error::other)?;
            Ok(Self {
                path: path.to_owned(),
                directory,
                _lock: lock,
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

    pub fn load(&self) -> Result<Option<SavedCheckpoint>, String> {
        let read = || -> io::Result<Option<SavedCheckpoint>> {
            // An existing link with a missing target must not start a new session.
            match self.path.symlink_metadata() {
                Ok(_) => {}
                Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
                Err(error) => return Err(error),
            }
            let file = File::open(&self.path)?;
            let saved: SavedCheckpoint = serde_json::from_reader(BufReader::new(file))?;
            if !matches!(saved.version, DETECTOR_VERSION | SESSION_VERSION) {
                return Err(io::Error::other("unsupported checkpoint version"));
            }
            if !(1..RUN_ID_LIMIT).contains(&saved.run_id) {
                return Err(io::Error::other("invalid checkpoint run ID"));
            }
            Ok(Some(saved))
        };
        read().map_err(|error| {
            format!(
                "cannot read Maryport checkpoint {}: {error}",
                self.path.display()
            )
        })
    }

    /// A cab restart must use the exact session already committed by this
    /// writer. Even a valid, replayable older journal could lose a route lock.
    pub fn load_current_session(&self, live: &MaryportLive<'_, '_>) -> Option<SavedCheckpoint> {
        let saved = self.load().ok().flatten()?;
        let Recording::Session(report) = &saved.recording else {
            return None;
        };
        if saved.version != SESSION_VERSION
            || live.operating_checkpoint_revision() != Some((saved.run_id, report.inputs.len()))
            || live.operating_session_report().as_ref() != Some(report.as_ref())
        {
            return None;
        }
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
            if let Some((run_id, _)) = checkpoint {
                let saved = SavedCheckpoint::capture(live, run_id, operating.is_some())?;
                self.replace(|writer| {
                    serde_json::to_writer(writer, &saved)?;
                    Ok(())
                })
                .map_err(commit_error)?;
            } else {
                fs::remove_file(&self.path).map_err(commit_error)?;
            }
            // Rename or unlink has taken effect even if the directory sync fails.
            self.published = checkpoint;
            self.directory_dirty = true;
        }
        if self.directory_dirty {
            self.directory.sync_all().map_err(commit_error)?;
            self.directory_dirty = false;
        }
        Ok(())
    }

    fn replace(
        &self,
        write: impl FnOnce(&mut BufWriter<&File>) -> io::Result<()>,
    ) -> io::Result<()> {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(io::Error::other)?;
        let temporary = with_suffix(
            &self.path,
            &format!(".tmp-{}-{}", std::process::id(), now.as_nanos()),
        );
        let file = private_file().create_new(true).open(&temporary)?;
        let commit = || -> io::Result<()> {
            let mut writer = BufWriter::new(&file);
            write(&mut writer)?;
            writer.flush()?;
            file.sync_all()?;
            fs::rename(&temporary, &self.path)
        };
        let result = commit();
        if result.is_err() {
            let _ = fs::remove_file(&temporary);
        }
        result
    }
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
