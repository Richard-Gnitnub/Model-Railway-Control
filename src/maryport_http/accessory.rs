//! Single-writer virtual accessory drill. No station, phone listener or checkpoint.

use std::collections::BTreeMap;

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
    audit: Audit,
    decisions: BTreeMap<u64, (Action, u64)>,
    node: Node,
    run_id: u64,
    revision: u64,
    message: &'static str,
}

impl Drill {
    fn new(run_id: u64, audit: Audit) -> Self {
        Self {
            audit,
            decisions: BTreeMap::new(),
            node: Node::default(),
            run_id,
            revision: 0,
            message: "Request a route or select a jam first.",
        }
    }

    fn tick(&mut self) {
        // Commands sent before a proof arrived must not become valid merely
        // because they were delayed in transit. Expire the earlier view.
        if self.node.step(Action::Tick) && !self.node.ticking() {
            self.revision += 1;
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
        let step = self.node.report().steps.len();
        let mut entry = Decision::new("accessory", "unknown", "P01/S01", step);
        let invalid = || Response::json("400 Bad Request", json!({"error": "Invalid drill input"}));
        let Ok(cmd) = serde_json::from_slice::<Command>(body) else {
            self.audit.record(entry);
            return invalid();
        };
        let reset = cmd.action == "reset";
        let action = serde_json::from_value::<Action>(Value::String(cmd.action.clone()));
        if reset || action.is_ok() {
            entry.action = cmd.action;
        }
        if cmd.run_id != self.run_id || cmd.revision != self.revision {
            entry.reason = "stale_view".into();
            if cmd.run_id == self.run_id
                && let Ok(action) = action
                && let Some(&(original, sequence)) = self.decisions.get(&cmd.revision)
                && action == original
            {
                entry.decision = "duplicate";
                entry.duplicate_of = Some(sequence);
            }
            self.audit.record(entry);
            return Response::json("409 Conflict", json!({"error": "Refresh the cab"}));
        }
        if reset {
            if !matches!(self.node.state().phase, Phase::Idle | Phase::Complete)
                || self.run_id + 1 >= RUN_ID_LIMIT
            {
                self.audit.record(entry.result(false, "reset_unavailable"));
                return Response::json("409 Conflict", json!({"error": "Reset unavailable"}));
            }
            self.audit.record(entry.result(true, "new_session"));
            let next = self.run_id + 1;
            *self = Self::new(next, Audit::start(next));
            return self.snapshot();
        }
        let Ok(action) = action else {
            self.audit.record(entry);
            return invalid();
        };
        if matches!(
            action,
            Action::Tick | Action::StaleSample | Action::StaleCommand
        ) {
            self.audit.record(entry.result(false, "internal_only"));
            return invalid();
        }
        self.revision += 1;
        let applied = self.node.step(action);
        self.message = match (action, applied) {
            (Action::Conflict, false) => "Conflicting route refused.",
            (_, false) => "Request refused in this state.",
            (Action::Reserve, _) => "Route reserved for 08317.",
            (Action::Move, _) => "Drive request accepted.",
            (Action::JamPoint | Action::JamSignal, _) => "Jam armed. Request the route.",
            (Action::Restore, _) => "Repair simulated. Checking end contacts.",
            (Action::Acknowledge, _) => "Recovery acknowledged.",
            _ => "Fault applied. Route held.",
        };
        entry.revision = self.node.report().steps.len();
        let sequence = self.audit.record(entry.result(applied, self.message));
        self.decisions.insert(cmd.revision, (action, sequence));
        self.snapshot()
    }

    fn respond(&mut self, request: Request, display: &Arc<[u8]>) -> Response {
        match (request.post, request.path.as_str()) {
            (false, "/") => {
                Response::new("303 See Other", HTML, "Location: /cab\r\n", Arc::from([]))
            }
            (false, "/cab" | "/tv") => Response::new("200 OK", HTML, "", Arc::clone(display)),
            (false, "/favicon.ico") => Response::new("204 No Content", HTML, "", Arc::from([])),
            (false, "/api/state") => self.snapshot(),
            (false, "/api/replay") => {
                let mut bytes = serde_json::to_vec_pretty(self.node.report())
                    .expect("serializable accessory report");
                bytes.push(b'\n');
                Response::new(
                    "200 OK",
                    JSON,
                    "Content-Disposition: attachment; filename=\"maryport-accessory.json\"\r\n",
                    bytes.into(),
                )
            }
            (true, "/api/cab") => self.command(&request.body),
            _ => Response::json("404 Not Found", json!({"error": "Unknown drill endpoint"})),
        }
    }
}

impl Server {
    pub(super) fn run_accessory(self, run_id: u64) -> Result<(), String> {
        validate_sites(&[("P01", "S01")])?;
        let mut drill = Drill::new(run_id, self.audit);
        println!("Live Maryport at {}", self.origin);
        io::stdout().flush().map_err(|error| error.to_string())?;
        let mut next_tick = Instant::now() + self.interval;
        loop {
            let now = Instant::now();
            if now >= next_tick {
                drill.tick();
                next_tick = now + self.interval;
            }
            match self.listener.accept() {
                Ok((mut stream, _)) => {
                    if let Some(request) = read_request(
                        &mut stream,
                        &self.host,
                        &self.origin,
                        &drill.audit,
                        "accessory",
                        drill.node.report().steps.len(),
                    ) {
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

    fn test_drill() -> Drill {
        let id = 1 + getrandom::u64().unwrap() % (RUN_ID_LIMIT - 2);
        Drill::new(id, Audit::start(id))
    }

    fn send(drill: &mut Drill, revision: u64, action: &str) -> &'static str {
        let body = json!({"run_id":drill.run_id, "revision":revision, "action":action});
        drill.command(body.to_string().as_bytes()).status
    }

    mod recording;

    #[test]
    fn refusal_tracks_each_intermediate_tick_of_the_replay() {
        let mut drill = test_drill();
        assert_eq!(send(&mut drill, 0, "reserve"), "200 OK");
        for _ in 0..2 {
            drill.tick();
            assert_eq!(drill.revision, 1);
            assert_eq!(send(&mut drill, 0, "move"), "409 Conflict");
        }
        let data = crate::audit_test::read(None, drill.run_id, 3);
        for (line, step) in data.lines().zip([1, 2, 3]) {
            let row: Value = serde_json::from_str(line).unwrap();
            assert_eq!(row["revision"], step);
            assert_eq!(row["decision"] == "refused", step > 1);
        }
        assert_eq!(drill.node.report().steps.len(), 3);
    }

    #[test]
    fn delayed_commands_must_be_based_on_the_current_proof() {
        let mut drill = test_drill();
        assert_eq!(send(&mut drill, 0, "reserve"), "200 OK");
        let before_clear = drill.revision;
        for _ in 0..8 {
            drill.tick();
        }
        assert!(drill.node.state().can_move);
        assert_eq!(send(&mut drill, before_clear, "move"), "409 Conflict");
        assert_eq!(drill.node.state().phase, Phase::Ready);

        let ready = drill.revision;
        assert_eq!(send(&mut drill, ready, "node_reset"), "200 OK");
        let held = drill.revision;
        assert_eq!(send(&mut drill, held, "restore"), "200 OK");
        let before_proof = drill.revision;
        for _ in 0..4 {
            drill.tick();
        }
        assert!(drill.node.state().can_acknowledge);
        let delayed = send(&mut drill, before_proof, "acknowledge");
        assert_eq!(delayed, "409 Conflict");
        assert!(drill.node.state().recovery_required);
        assert_eq!(drill.node.state().locks.len(), 3);
        let current = drill.revision;
        assert_eq!(send(&mut drill, current, "acknowledge"), "200 OK");
        assert!(!drill.node.state().recovery_required);
    }

    #[test]
    fn reset_and_duplicate_commands_cannot_bypass_locks() {
        let mut drill = test_drill();
        let first = drill.run_id;
        let next = first + 1;
        let cmd = |run_id: u64, revision: u64, action: &str| {
            json!({"run_id":run_id, "revision":revision, "action":action}).to_string()
        };
        let mut post =
            |run_id, rev, action| drill.command(cmd(run_id, rev, action).as_bytes()).status;
        for invalid in ["tick", "stale_sample", "stale_command", "set_speed"] {
            assert_eq!(post(first, 0, invalid), "400 Bad Request");
        }
        assert_eq!(post(first, 0, "reset"), "200 OK");
        assert_eq!(post(first, 0, "reserve"), "409 Conflict");
        assert_eq!(post(next, 0, "reserve"), "200 OK");
        assert_eq!(post(next, 0, "reserve"), "409 Conflict");
        assert_eq!(post(next, 1, "reset"), "409 Conflict");
        assert_eq!(post(next, 1, "wifi_loss"), "200 OK");
        assert_eq!(post(next, 2, "reset"), "409 Conflict");
        assert_eq!(drill.node.state().locks.len(), 3);
        assert!(drill.node.state().recovery_required);
        assert_eq!(drill.node.report().steps.len(), 2);
    }
}
