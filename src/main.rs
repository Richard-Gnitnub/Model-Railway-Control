use std::{
    env,
    ffi::OsStr,
    fs::File,
    io::{self, BufReader, Write},
    path::Path,
    process::ExitCode,
};

use model_railway_control::{Report, Scenario, replay, simulate};
use serde::de::DeserializeOwned;

const USAGE: &str = "\
Usage:
  model-railway-control simulate <scenario.json>
  model-railway-control replay <report.json>

Use - to read JSON from standard input.
";

fn read_json<T: DeserializeOwned>(source: &OsStr) -> Result<T, String> {
    if source == "-" {
        return serde_json::from_reader(io::stdin().lock())
            .map_err(|error| format!("cannot read JSON from standard input: {error}"));
    }

    let path = Path::new(source);
    let file =
        File::open(path).map_err(|error| format!("cannot open {}: {error}", path.display()))?;
    serde_json::from_reader(BufReader::new(file))
        .map_err(|error| format!("cannot read JSON from {}: {error}", path.display()))
}

fn run() -> Result<(), String> {
    let args: Vec<_> = env::args_os().skip(1).collect();
    if matches!(args.as_slice(), [flag] if flag == "--help" || flag == "-h") {
        print!("{USAGE}");
        return Ok(());
    }

    let report = match args.as_slice() {
        [command, source] if command == "simulate" => simulate(read_json::<Scenario>(source)?)?,
        [command, source] if command == "replay" => replay(&read_json::<Report>(source)?)?,
        _ => return Err(format!("expected a command and an input path\n{USAGE}")),
    };

    let mut stdout = io::stdout().lock();
    serde_json::to_writer_pretty(&mut stdout, &report)
        .map_err(|error| format!("cannot write report: {error}"))?;
    writeln!(stdout).map_err(|error| format!("cannot write report: {error}"))?;
    stdout
        .flush()
        .map_err(|error| format!("cannot flush report: {error}"))
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("error: {error}");
            ExitCode::FAILURE
        }
    }
}
