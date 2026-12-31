//! Private operational decisions. The controller never waits for the disk.
use std::{
    fs::{self, File, OpenOptions},
    io::{self, Seek, Write},
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU64, Ordering},
        mpsc::{self, SyncSender},
    },
    thread,
    time::{SystemTime, UNIX_EPOCH},
};

use serde::Serialize;

use crate::handover::{HandoverState, Owner};

// Lease clients may contain unverified names. Retain only roles and epochs.
pub struct Ownership(Vec<(String, Owner, u64)>);

impl Ownership {
    pub fn capture(state: &HandoverState) -> Self {
        Self(
            state
                .leases
                .iter()
                .map(|(train, lease)| (train.clone(), lease.owner, lease.epoch))
                .collect(),
        )
    }
}

#[derive(Serialize)]
pub struct Transfer {
    target: String,
    previous: Owner,
    new: Owner,
    previous_epoch: u64,
    new_epoch: u64,
}

#[derive(Serialize)]
struct Motion {
    requested_mm_per_tick: u32,
    observed_mm_per_tick: u32,
}

#[derive(Serialize)]
pub struct Decision {
    pub source: &'static str,
    pub operator: String,
    pub action: String,
    pub target: String,
    pub revision: usize,
    pub decision: &'static str,
    pub reason: String,
    pub transfers: Vec<Transfer>,
    pub duplicate_of: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    motion: Option<Motion>,
}

impl Decision {
    pub fn new(source: &'static str, action: &str, target: &str, revision: usize) -> Self {
        Self {
            source,
            operator: "unknown".into(),
            action: action.into(),
            target: target.into(),
            revision,
            decision: "refused",
            reason: "invalid_command".into(),
            transfers: Vec::new(),
            duplicate_of: None,
            motion: None,
        }
    }

    pub(crate) fn observe_motion(&mut self, state: &HandoverState) {
        let trains = &state.railway.locomotives;
        if let Some(train) = trains.iter().find(|train| train.id == self.target)
            && let Some(lease) = state.leases.get(&self.target)
        {
            self.motion = Some(Motion {
                requested_mm_per_tick: lease.requested_speed_mm_per_tick,
                observed_mm_per_tick: train.speed_mm_per_tick,
            });
        }
    }

    pub fn transfers(mut self, before: Ownership, after: &HandoverState) -> Self {
        for (target, previous, previous_epoch) in before.0 {
            let lease = &after.leases[&target];
            if (previous, previous_epoch) != (lease.owner, lease.epoch) {
                self.transfers.push(Transfer {
                    target,
                    previous,
                    new: lease.owner,
                    previous_epoch,
                    new_epoch: lease.epoch,
                });
            }
        }
        self
    }

    pub fn result(mut self, accepted: bool, reason: &str) -> Self {
        self.decision = if accepted { "accepted" } else { "refused" };
        self.reason = reason.into();
        self
    }
}

#[derive(Serialize)]
struct Record {
    session: u64,
    sequence: u64,
    time_us: u128,
    #[serde(flatten)]
    decision: Decision,
}

#[derive(Clone)]
pub struct Audit {
    session: u64,
    sender: SyncSender<Record>,
    sequence: Arc<AtomicU64>,
    lost: Arc<AtomicBool>,
}

impl Audit {
    pub fn start(session: u64) -> Self {
        let (audit, write) = Self::prepare(session, 256);
        let writer = thread::Builder::new().name("command-audit".into());
        if writer.spawn(write).is_err() {
            eprintln!("Command audit unavailable. Cannot start writer.");
        }
        audit
    }

    pub(crate) fn prepare(session: u64, capacity: usize) -> (Self, impl FnOnce()) {
        let (sender, receiver) = mpsc::sync_channel::<Record>(capacity);
        let sequence = Arc::new(AtomicU64::new(0));
        let attempted = Arc::clone(&sequence);
        let lost = Arc::new(AtomicBool::new(false));
        let failed = Arc::clone(&lost);
        let writer = move || {
            let write = || -> io::Result<()> {
                let (mut journal, mut count) = open(session)?;
                let mut length = 0;
                for record in receiver {
                    // Publish the highest assigned number first, including dropped sends.
                    count.rewind()?;
                    writeln!(count, "{}", attempted.load(Ordering::Acquire))?;
                    count.sync_data()?;
                    if failed.swap(false, Ordering::AcqRel) {
                        eprintln!("Command audit queue overflow. Decision history is incomplete.");
                    }
                    let info = journal.metadata()?;
                    if info.len() != length {
                        return Err(io::Error::other("audit length changed"));
                    }
                    #[cfg(unix)]
                    {
                        use std::os::unix::fs::MetadataExt;
                        if info.nlink() != 1 || info.mode() & 0o077 != 0 {
                            return Err(io::Error::other("linked or shared command audit"));
                        }
                    }
                    let mut row = serde_json::to_vec(&record)?;
                    row.push(b'\n');
                    journal.write_all(&row)?;
                    journal.sync_data()?;
                    length += row.len() as u64;
                }
                Ok(())
            };
            if write().is_err() {
                eprintln!("Command audit unavailable. Decision history is incomplete.");
            }
        };
        let audit = Self {
            session,
            sender,
            sequence,
            lost,
        };
        (audit, writer)
    }

    pub fn record(&self, decision: Decision) -> u64 {
        let sequence = self.sequence.fetch_add(1, Ordering::AcqRel) + 1;
        let record = Record {
            session: self.session,
            sequence,
            time_us: SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_micros(),
            decision,
        };
        if self.sender.try_send(record).is_err() {
            self.lost.store(true, Ordering::Release);
        }
        sequence
    }
}

fn open(session: u64) -> io::Result<(File, File)> {
    #[cfg(unix)]
    use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt};

    let state = |name| {
        std::env::var_os(name)
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
    };
    let root = state("XDG_STATE_HOME")
        .or_else(|| state("HOME").map(|home| home.join(".local/state")))
        .ok_or_else(|| io::Error::other("missing private state directory"))?;
    let mut directories = fs::DirBuilder::new();
    #[cfg(unix)]
    directories.mode(0o700);
    directories.recursive(true).create(&root)?;
    let dir = root.canonicalize()?.join("model-railway-control/audit");
    directories.create(&dir)?;
    if dir.canonicalize()? != dir {
        return Err(io::Error::other("redirected audit directory"));
    }
    #[cfg(unix)]
    if dir.metadata()?.permissions().mode() & 0o077 != 0 {
        return Err(io::Error::other("shared audit directory"));
    }
    let mut file = OpenOptions::new();
    #[cfg(unix)]
    file.mode(0o600);
    file.create_new(true).write(true);
    let journal = file.open(dir.join(format!("{session}.jsonl")))?;
    let count = file.open(dir.join(format!("{session}.count")))?;
    #[cfg(unix)]
    File::open(dir)?.sync_all()?;
    Ok((journal, count))
}
