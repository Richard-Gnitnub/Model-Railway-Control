//! Durable checkpoints for the active, virtual Maryport detector hold.

use std::{
    fs::{self, File, OpenOptions},
    io::{self, BufReader, BufWriter, Write},
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

use model_railway_control::{handover::HandoverReport, maryport_live::MaryportLive};
use serde::{Deserialize, Serialize};
#[cfg(unix)]
use std::os::unix::fs::OpenOptionsExt;

const VERSION: u32 = 1;

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct SavedCheckpoint {
    version: u32,
    pub run_id: u64,
    pub recording: HandoverReport,
}

pub struct CheckpointStore {
    path: PathBuf,
    directory: File,
    _lock: File,
    saved: Option<(u64, usize)>,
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
                saved: None,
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
            let file = match File::open(&self.path) {
                Ok(file) => file,
                Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
                Err(error) => return Err(error),
            };
            let saved: SavedCheckpoint = serde_json::from_reader(BufReader::new(file))?;
            if saved.version != VERSION {
                return Err(io::Error::other("unsupported checkpoint version"));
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

    pub fn sync(&mut self, live: &MaryportLive<'_, '_>) -> Result<(), String> {
        let checkpoint = live.checkpoint_revision();
        if checkpoint == self.saved {
            return Ok(());
        }
        let result = if let Some((run_id, _)) = checkpoint {
            self.save(&SavedCheckpoint {
                version: VERSION,
                run_id,
                recording: live.report(),
            })
        } else {
            fs::remove_file(&self.path).and_then(|()| self.directory.sync_all())
        };
        result.map_err(|error| {
            format!(
                "cannot commit Maryport checkpoint {}: {error}",
                self.path.display()
            )
        })?;
        self.saved = checkpoint;
        Ok(())
    }

    fn save(&self, saved: &SavedCheckpoint) -> io::Result<()> {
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
            serde_json::to_writer(&mut writer, saved)?;
            writer.flush()?;
            file.sync_all()?;
            fs::rename(&temporary, &self.path)?;
            self.directory.sync_all()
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
