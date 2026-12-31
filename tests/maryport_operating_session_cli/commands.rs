//! Startup errors must reach the operator before either cab claims to be available.

use super::{BINARY, Command, Process, Stdio, expect_failure};
use std::net::TcpListener;

const LOCAL: &str = "127.0.0.1:0";
const DISPLAY: &str = "tools/tv-display/monitor.html";
const LIVE: &str = "tests/fixtures/b04_live.json";

fn refused(args: &[&str], reason: &str) {
    let mut child = Process(
        Command::new(BINARY)
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap(),
    );
    expect_failure(&mut child, reason);
    let stdout = std::io::read_to_string(child.0.stdout.take().unwrap()).unwrap();
    assert!(stdout.is_empty(), "{args:?} announced a service: {stdout}");
}

fn reject_options(options: &[&str], reason: &str) {
    let mut args = vec!["serve-maryport", DISPLAY, LOCAL, "3000"];
    args.extend_from_slice(options);
    refused(&args, reason);
}

fn command_help() -> String {
    let help = Command::new(BINARY).arg("--help").output().unwrap();
    assert!(help.status.success());
    assert!(help.stderr.is_empty());
    String::from_utf8(help.stdout).unwrap()
}

#[test]
fn help_distinguishes_json_streams_from_the_required_bench_file() {
    let usage = command_help();
    assert!(!usage.contains("Use - to read JSON from standard input."));
    for input in [
        "simulate (<scenario.json> | -)",
        "replay (<report.json> | -)",
        "benchmark-timetable (<timetable.json> | -)",
        "--braking-profile (<profile.json> | -)",
        "serve-withrottle (<handover.json> | -)",
        "probe-dcc-ex (<monitor.json> | -)",
        "bench-dcc-ex <bench.json> --enable-control",
        "bench-dcc-ex requires a configuration file",
        "standard input carries operator intents",
        "4096 bytes including the line ending",
    ] {
        assert!(usage.contains(input), "missing {input} in {usage}");
    }
}

#[test]
fn help_lists_local_controls_and_incomplete_commands_never_start_them() {
    let usage = command_help();
    for command in ["serve-maryport", "serve-withrottle"] {
        assert!(usage.contains(command));
        refused(&[command], "expected a command and its arguments");
    }
    assert!(usage.contains("--r13-automatic"));
    assert!(usage.contains("--session-recovery"));
    refused(&["bench-dcc-ex", "-"], "expected a command");
    refused(
        &["bench-dcc-ex", "-", "--enable-control"],
        "error: bench configuration must be a file; standard input carries operator intents",
    );
}

#[test]
fn missing_displays_and_busy_cab_or_throttle_ports_abort_startup() {
    let occupied = TcpListener::bind(LOCAL).unwrap();
    let address = occupied.local_addr().unwrap().to_string();
    let busy = TcpListener::bind(&address).unwrap_err().to_string();
    refused(
        &["serve-maryport", "missing-display.html", LOCAL, "100"],
        "cannot read Maryport display missing-display.html",
    );
    refused(
        &["serve-maryport", DISPLAY, &address, "100", "--maryport-r13"],
        "cannot listen for Maryport cab",
    );
    // The HTTP listener can bind here, but its requested throttle cannot.
    reject_options(&[&address, "--engine-driver-demo"], &busy);
    refused(&["serve-withrottle", LIVE, &address, "100"], &busy);
}

#[test]
fn invalid_listener_settings_do_not_fall_back_to_defaults() {
    let cab = "serve-maryport";
    let throttle = "serve-withrottle";
    refused(&[cab, DISPLAY, "localhost", "100"], "loopback address");
    refused(&[cab, DISPLAY, "0.0.0.0:0", "100"], "requires a loopback");
    for interval in ["0", "60001"] {
        refused(&[cab, DISPLAY, LOCAL, interval], "between 1 and 60000");
    }
    reject_options(&["localhost"], "WiThrottle loopback address");
    reject_options(&["--operator-station"], "private IPv4 address and port");
    refused(&[throttle, LIVE, "localhost", "100"], "loopback socket");
    refused(&[throttle, LIVE, LOCAL, "0"], "positive number");
}

#[test]
fn r13_opposing_routes_never_admit_an_external_throttle_or_an_old_checkpoint() {
    for plan in [
        "--r13-up-down",
        "--r13-study-c",
        "--r13-platform-loop",
        "--r13-automatic",
    ] {
        let reason = "R13 opposing routes use the local signalled cab only";
        reject_options(&[LOCAL, plan], reason);
        reject_options(&[plan, "--checkpoint", "old.json"], reason);
    }
    reject_options(&["--r13-automatic", "--signal-pilot"], "invalid Maryport");
    reject_options(&["--engine-driver-demo"], "requires a WiThrottle loopback");
}

#[test]
fn missing_recovery_file_must_not_start_a_new_session() {
    let checkpoint = super::TestCheckpoint::new();
    let path = checkpoint.path();
    reject_options(
        &["--session-recovery", "--checkpoint", path.to_str().unwrap()],
        "missing Maryport checkpoint",
    );
    assert!(!path.exists());
}

#[test]
fn new_session_cannot_overwrite_either_half_of_a_committed_checkpoint() {
    use super::{Outcome, RECOVERY_OPTIONS, Server, TestCheckpoint, recovery_command};
    use serde_json::json;
    use std::fs;

    let checkpoint = TestCheckpoint::new();
    let path = checkpoint.path();
    let server = Server::create(RECOVERY_OPTIONS, &path, "60000");
    let start = recovery_command(&server, &server.state(), "start", json!({}));
    assert_eq!(start.outcome, Outcome::Applied);
    drop(server);
    let committed = fs::read(&path).unwrap();
    let file = path.to_str().unwrap();
    let create = ["--session-recovery", "--new-checkpoint", file];
    reject_options(&create, "refusing to overwrite");
    assert_eq!(fs::read(&path).unwrap(), committed);
    fs::remove_file(&path).unwrap();
    reject_options(&create, "refusing to overwrite");
    assert!(!path.exists());

    let other = checkpoint.0.join("other.json");
    fs::write(&other, &committed).unwrap();
    super::assert_recovery_refused(&other, "cannot verify the latest committed");
    fs::write(&path, committed).unwrap();
    // Keep a matching journal and state record, but select another layout.
    reject_options(
        &[
            "--maryport-r13",
            "--signalled-timetable",
            "--session-recovery",
            "--checkpoint",
            file,
        ],
        "does not match the configured Maryport operating session",
    );
    let held = Server::recovery(&path).state();
    assert_eq!(held.state.railway.locks, start.snapshot.state.railway.locks);
}

#[test]
fn recovery_requires_a_private_state_location() {
    let checkpoint = super::TestCheckpoint::new();
    let mut command = super::Server::program(super::RECOVERY_OPTIONS, None, "120");
    command
        .env_remove("HOME")
        .env_remove("XDG_STATE_HOME")
        .arg("--new-checkpoint")
        .arg(checkpoint.path())
        .stderr(Stdio::piped());
    let mut child = Process(command.spawn().unwrap());
    expect_failure(&mut child, "cannot locate private Maryport state");
    assert!(!checkpoint.path().exists());
}

#[test]
fn a_checkpoint_flag_is_not_a_filename() {
    for flags in [
        ["--session-recovery", "--new-checkpoint", "--checkpoint"],
        ["--session-recovery", "--checkpoint", "--new-checkpoint"],
    ] {
        reject_options(&flags, "expected a checkpoint file");
    }
}

#[test]
fn recovery_and_operator_options_require_a_compatible_timetable() {
    let recovery = "--session-recovery";
    let station = "--operator-station";
    let reason = "requires a signalled virtual timetable";
    reject_options(&[recovery], "requires --checkpoint");
    reject_options(&[recovery, "--checkpoint"], "expected a checkpoint file");
    reject_options(
        &[recovery, "--new-checkpoint"],
        "expected a checkpoint file",
    );
    reject_options(
        &["--checkpoint", "old", "--new-checkpoint", "new"],
        "invalid Maryport options",
    );
    reject_options(
        &["--new-checkpoint", "new", "--checkpoint", "old"],
        "invalid Maryport options",
    );
    for drill in [
        "--point-proof-pilot",
        "--wagon-setout",
        "--false-clear-drill",
        "--wagon-pickup",
        "--train-separation-drill",
        "--separation-recovery-drill",
        "--brake-retest-drill",
    ] {
        reject_options(&[drill, recovery], reason);
        reject_options(&[drill, station, LOCAL], reason);
    }
}

#[test]
fn timetable_cabs_reject_unknown_presets_and_external_braking_rates() {
    let physics = "--driving-physics";
    let cab = "--locomotive-cab";
    reject_options(
        &[physics, "class-37"],
        "expects light, heavy or low-adhesion",
    );
    reject_options(&[cab, "heavy"], "expects class-37 or distributed-freight");
    let profile = "--braking-profile";
    let file = "tests/fixtures/maryport-braking-profile.json";
    let reason = "uses the built-in motion settings";
    for preset in ["light", "heavy", "low-adhesion"] {
        reject_options(&[physics, preset, profile, file], reason);
    }
    for kind in ["class-37", "distributed-freight"] {
        reject_options(&[cab, kind, profile, file], reason);
    }
    for plan in ["--signalled-timetable", "--brake-test-drill"] {
        reject_options(&[plan, profile, file], reason);
    }
}
