use std::io::{self, BufRead, Read, Write};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, SyncSender, TryRecvError};
use std::thread;
use std::time::Duration;

use model_railway_control::live_bench::{BenchConfig, BenchIntent, BenchUpdate, LiveBench};

const MAX_INTENT_BYTES: usize = 4096;
const INPUT_INTERVAL: Duration = Duration::from_millis(20);

pub(super) fn run(config: BenchConfig) -> Result<(), String> {
    let mut bench = LiveBench::connect(config)?;
    let (input, requests) = mpsc::sync_channel(8);
    let (output, audit) = mpsc::sync_channel(64);
    let input_closed = Arc::new(AtomicBool::new(false));
    let reader_closed = Arc::clone(&input_closed);
    thread::spawn(move || read_input(input, &reader_closed));
    let audit_writer = thread::spawn(move || write_audit(audit));
    let result = run_writer(&mut bench, requests, &output, &input_closed);
    drop(output);
    result?;
    audit_writer
        .join()
        .map_err(|_| "bench audit writer stopped".to_owned())?
}

fn run_writer(
    bench: &mut LiveBench,
    requests: Receiver<Result<BenchIntent, String>>,
    audit: &SyncSender<BenchUpdate>,
    input_closed: &AtomicBool,
) -> Result<(), String> {
    let initial = bench.request(BenchIntent::Status {});
    publish(bench, audit, initial)?;
    loop {
        // Continue servicing the movement deadline even while stdin is idle.
        if let Some(update) = bench.poll(INPUT_INTERVAL) {
            publish(bench, audit, update)?;
        }
        let input = match requests.try_recv() {
            Ok(input) => input,
            Err(TryRecvError::Disconnected) => Ok(BenchIntent::Quit {}),
            Err(TryRecvError::Empty) => {
                if !bench.is_connected() {
                    thread::sleep(INPUT_INTERVAL);
                }
                continue;
            }
        };
        let input = if input_closed.load(Ordering::Acquire) {
            Ok(BenchIntent::Quit {})
        } else {
            input
        };
        let quit = matches!(input, Ok(BenchIntent::Quit {}));
        let update = match input {
            Ok(intent) => bench.request(intent),
            Err(error) => bench.reject_input(error),
        };
        let shutdown_error = if quit {
            update.writes.iter().find_map(|write| write.error.clone())
        } else {
            None
        };
        publish(bench, audit, update)?;
        if quit {
            return shutdown_error.map_or(Ok(()), |error| {
                Err(format!("bench shutdown stop failed: {error}"))
            });
        }
    }
}

fn publish(
    bench: &mut LiveBench,
    audit: &SyncSender<BenchUpdate>,
    update: BenchUpdate,
) -> Result<(), String> {
    if audit.try_send(update).is_ok() {
        return Ok(());
    }
    // A blocked log consumer must not stall the command and feedback writer.
    let stopped = bench.request(BenchIntent::Quit {});
    let message = stopped
        .writes
        .iter()
        .find_map(|write| write.error.as_ref())
        .map_or_else(
            || "bench audit output unavailable".into(),
            |error| format!("bench audit output unavailable, and protective stop failed: {error}"),
        );
    Err(message)
}

fn read_input(input: SyncSender<Result<BenchIntent, String>>, closed: &AtomicBool) {
    let mut stdin = io::stdin().lock();
    let mut line = Vec::new();
    loop {
        line.clear();
        match stdin
            .by_ref()
            .take((MAX_INTENT_BYTES + 1) as u64)
            .read_until(b'\n', &mut line)
        {
            Ok(0) => {
                closed.store(true, Ordering::Release);
                return;
            }
            Err(error) => {
                closed.store(true, Ordering::Release);
                let _ = input.send(Err(format!("cannot read bench intent: {error}")));
                return;
            }
            Ok(size) if size > MAX_INTENT_BYTES => {
                closed.store(true, Ordering::Release);
                let _ = input.send(Err("bench intent exceeds the line limit".into()));
                return;
            }
            Ok(_) => {}
        }
        let intent =
            serde_json::from_slice(&line).map_err(|error| format!("invalid bench intent: {error}"));
        let quit = matches!(intent, Ok(BenchIntent::Quit {}));
        if input.send(intent).is_err() || quit {
            return;
        }
    }
}

fn write_audit(audit: Receiver<BenchUpdate>) -> Result<(), String> {
    let mut stdout = io::stdout().lock();
    for update in audit {
        serde_json::to_writer(&mut stdout, &update).map_err(|error| error.to_string())?;
        writeln!(stdout)
            .and_then(|()| stdout.flush())
            .map_err(|error| error.to_string())?;
    }
    Ok(())
}
