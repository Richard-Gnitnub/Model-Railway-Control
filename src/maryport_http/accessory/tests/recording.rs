use super::*;
use crate::maryport_http::tests::test_request;
use model_railway_control::accessory_node::{Report, replay_accessory};

#[test]
fn replay_preserves_the_route_after_a_jam_and_a_refused_move() {
    let mut drill = test_drill();
    let run = drill.run_id;
    let display: Arc<[u8]> = Arc::from([]);
    let call = |drill: &mut Drill, path: &str, body: Option<Value>| {
        drill.respond(test_request(path, body), &display)
    };
    let cab = "/api/cab";
    let malformed = json!({"run_id":run, "action":"reserve"});
    let reply = call(&mut drill, cab, Some(malformed));
    assert_eq!(reply.status, "400 Bad Request");
    assert_eq!(drill.revision, 0);
    assert!(drill.node.report().steps.is_empty());

    assert_eq!(send(&mut drill, 0, "jam_point"), "200 OK");
    assert_eq!(send(&mut drill, 1, "reserve"), "200 OK");
    for _ in 0..8 {
        drill.tick();
    }
    let held = call(&mut drill, "/api/state", None);
    let snapshot: Value = serde_json::from_slice(&held.body).unwrap();
    assert_eq!(snapshot["state"]["phase"], "held");
    assert_eq!(snapshot["state"]["can_move"], false);
    let locks = &snapshot["state"]["locks"];
    assert_eq!(locks.as_object().unwrap().len(), 3);
    for action in ["conflict", "move"] {
        let command = json!({"run_id":run, "revision":drill.revision, "action":action});
        let reply = call(&mut drill, cab, Some(command));
        let state: Value = serde_json::from_slice(&reply.body).unwrap();
        assert_eq!(&state["state"]["locks"], locks);
        assert_eq!(state["state"]["position"], 0);
    }
    let download = call(&mut drill, "/api/replay", None);
    assert_eq!(download.status, "200 OK");
    assert!(download.extra.contains("maryport-accessory.json"));
    let mut report: Report = serde_json::from_slice(&download.body).unwrap();
    assert_eq!(replay_accessory(&report).unwrap(), report);
    let last = report.steps.last_mut().unwrap();
    assert_eq!(last.action, Action::Move);
    assert!(!last.applied);
    last.applied = true;
    assert!(replay_accessory(&report).is_err());
}
