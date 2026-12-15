//! Single-writer virtual accessory drill. No station, phone listener or checkpoint.

use model_railway_control::accessory_node::{Action, Node, Phase, validate_sites};
use serde::Deserialize;

use super::*;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Command {
    run_id: u64,
    revision: u64,
    action: String,
}

struct Drill {
    node: Node,
    run_id: u64,
    revision: u64,
    message: &'static str,
}

impl Drill {
    fn new(run_id: u64) -> Self {
        Self {
            node: Node::default(),
            run_id,
            revision: 0,
            message: "Request a route or select a jam first.",
        }
    }

    fn snapshot(&self) -> Response {
        Response::json(
            "200 OK",
            json!({
                "run_id": self.run_id,
                "revision": self.revision,
                "state": self.node.state(),
                "message": self.message,
            }),
        )
    }

    fn command(&mut self, body: &[u8]) -> Response {
        let invalid = || Response::json("400 Bad Request", json!({"error": "Invalid drill input"}));
        let Ok(cmd) = serde_json::from_slice::<Command>(body) else {
            return invalid();
        };
        if cmd.run_id != self.run_id || cmd.revision != self.revision {
            return Response::json("409 Conflict", json!({"error": "Refresh the cab"}));
        }
        if cmd.action == "reset" {
            if !matches!(self.node.state().phase, Phase::Idle | Phase::Complete)
                || self.run_id + 1 >= RUN_ID_LIMIT
            {
                return Response::json("409 Conflict", json!({"error": "Reset unavailable"}));
            }
            *self = Self::new(self.run_id + 1);
            return self.snapshot();
        }
        let Ok(action) = serde_json::from_value::<Action>(Value::String(cmd.action)) else {
            return invalid();
        };
        if matches!(action, Action::Tick | Action::StaleSample | Action::StaleCommand) {
            return invalid();
        }
        self.revision += 1;
        self.message = match (action, self.node.step(action)) {
            (Action::Conflict, false) => "Conflicting route refused.",
            (_, false) => "Request refused in this state.",
            (Action::Reserve, _) => "Route reserved for 08317.",
            (Action::Move, _) => "Drive request accepted.",
            (Action::JamPoint | Action::JamSignal, _) => "Jam armed. Request the route.",
            (Action::Restore, _) => "Repair simulated. Checking end contacts.",
            (Action::Acknowledge, _) => "Recovery acknowledged.",
            _ => "Fault applied. Route held.",
        };
        self.snapshot()
    }

    fn respond(&mut self, request: Request, display: &Arc<[u8]>) -> Response {
        match (request.post, request.path.as_str()) {
            (false, "/") => Response::new(
                "303 See Other",
                HTML,
                "Location: /cab\r\n",
                Arc::from([]),
            ),
            (false, "/cab" | "/tv") => Response::new("200 OK", HTML, "", Arc::clone(display)),
            (false, "/favicon.ico") => Response::new("204 No Content", HTML, "", Arc::from([])),
            (false, "/api/state") => self.snapshot(),
            (false, "/api/replay") => Response::new(
                "200 OK",
                JSON,
                "Content-Disposition: attachment; filename=\"maryport-accessory.json\"\r\n",
                serde_json::to_vec(self.node.report()).unwrap().into(),
            ),
            (true, "/api/cab") => self.command(&request.body),
            _ => Response::json("404 Not Found", json!({"error": "Unknown drill endpoint"})),
        }
    }
}

impl Server {
    fn run_accessory(&self, run_id: u64) -> Result<(), String> {
        validate_sites(&[("P01", "S01")])?;
        let mut drill = Drill::new(run_id);
        println!("Live Maryport at {}", self.origin);
        io::stdout().flush().map_err(|error| error.to_string())?;
        let mut next_tick = Instant::now() + self.interval;
        loop {
            let now = Instant::now();
            if now >= next_tick {
                drill.node.step(Action::Tick);
                next_tick = now + self.interval;
            }
            match self.listener.accept() {
                Ok((mut stream, _)) => {
                    if let Some(request) = read_request(&mut stream, &self.host, &self.origin) {
                        drill.respond(request, &self.display).write(&mut stream);
                    }
                }
                Err(error)
                    if matches!(
                        error.kind(),
                        io::ErrorKind::WouldBlock | io::ErrorKind::Interrupted
                    ) =>
                {
                    thread::sleep(POLL_INTERVAL.min(next_tick.saturating_duration_since(now)));
                }
                Err(error) => return Err(format!("Maryport listener failed: {error}")),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reset_and_duplicate_commands_cannot_bypass_locks() {
        let mut drill = Drill::new(1);
        let cmd = |run_id: u64, revision: u64, action: &str| {
            json!({"run_id":run_id, "revision":revision, "action":action}).to_string()
        };
        let mut post = |run_id, rev, action| drill.command(cmd(run_id, rev, action).as_bytes()).status;
        for invalid in ["tick", "stale_sample", "stale_command", "set_speed"] {
            assert_eq!(post(1, 0, invalid), "400 Bad Request");
        }
        assert_eq!(post(1, 0, "reset"), "200 OK");
        assert_eq!(post(1, 0, "reserve"), "409 Conflict");
        assert_eq!(post(2, 0, "reserve"), "200 OK");
        assert_eq!(post(2, 0, "reserve"), "409 Conflict");
        assert_eq!(post(2, 1, "reset"), "409 Conflict");
        assert_eq!(post(2, 1, "wifi_loss"), "200 OK");
        assert_eq!(post(2, 2, "reset"), "409 Conflict");
        assert_eq!(drill.node.state().locks.len(), 3);
        assert!(drill.node.state().recovery_required);
        assert_eq!(drill.node.report().steps.len(), 2);
    }
}
