//! Matched R13 trials. The driver calls every goods move. The signaller
//! protects both trains and the passenger keeps its automatic timetable.

use std::path::Path;
use std::time::{Duration, Instant};

use model_railway_control::{
    handover::{
        BrakeFeedback, BrakeTestStage, HandoverEvent, HandoverState, Outcome, Owner, SignalAspect,
        replay_handover,
    },
    maryport_live::{
        CabRequest, GoodsAction, LiveFeatures, LiveStatus, MaryportLive, MaryportPilot,
        OperatingSessionInput, OperatingSessionReport, replay_operating_session,
        with_maryport_plan,
    },
    shunting::{Direction, ShuntingObservation, ShuntingResult},
    timetable::MovementStatus,
};

const RUN: u64 = 13;
const CAB: &str = "goods-driver";
const SHUNTER: &str = "shunter";
const PASSENGER: &str = "passenger";
const OPENING: &str = "up-to-siding";
const EXIT: &str = "siding-to-headshunt";
const PICKUP: &str = "shunt-to-siding";

fn shunter(state: &HandoverState) -> &ShuntingObservation {
    state
        .railway
        .locomotives
        .iter()
        .find(|train| train.id == SHUNTER)
        .unwrap()
}

fn check_locks(state: &HandoverState, route: &str) {
    let keys: &[&str] = if route == OPENING {
        &[
            "block:up-east",
            "block:xo3-lead",
            "block:goods-siding",
            "point:xo3-main",
            "point:xo3-yard",
        ]
    } else {
        &["block:goods-siding", "block:headshunt", "point:xo3-yard"]
    };
    assert_eq!(shunter(state).active_route.as_deref(), Some(route));
    let locks = &state.railway.locks;
    let count = locks.values().filter(|l| l.locomotive == SHUNTER).count();
    assert_eq!(count, keys.len());
    for &key in keys {
        assert_eq!(locks[key].locomotive, SHUNTER);
        assert_eq!(locks[key].route, route);
    }
}

fn intent(operation: GoodsAction) -> CabRequest {
    CabRequest::ManualGoods {
        run_id: RUN,
        client: CAB.into(),
        operation,
    }
}

fn acquire() -> CabRequest {
    CabRequest::Acquire {
        run_id: RUN,
        client: CAB.into(),
    }
}

fn speed(epoch: u64, speed_step: u8) -> CabRequest {
    CabRequest::Speed {
        run_id: RUN,
        client: CAB.into(),
        epoch,
        speed_step,
    }
}

fn release(epoch: u64) -> CabRequest {
    CabRequest::Release {
        run_id: RUN,
        client: CAB.into(),
        epoch,
    }
}

struct Driver<'a, 'track, 'run> {
    live: &'a mut MaryportLive<'track, 'run>,
    now: Instant,
}

fn session<T>(run: impl FnOnce(&mut Driver<'_, '_, '_>) -> T) -> T {
    let pilot = Some(MaryportPilot::SignalledTimetable);
    let features = LiveFeatures::default();
    with_maryport_plan(RUN, None, pilot, features, true, |live| {
        let mut driver = Driver {
            live,
            now: Instant::now(),
        };
        Ok(run(&mut driver))
    })
    .unwrap()
}

impl Driver<'_, '_, '_> {
    fn send(&mut self, request: CabRequest) -> Outcome {
        self.live.command(request, self.now).unwrap()
    }

    fn act(&mut self, operation: GoodsAction) {
        let desk = self.live.snapshot().manual_goods.unwrap();
        assert_eq!(desk.next, Some(operation));
        assert_eq!(self.send(intent(operation)), Outcome::Applied);
    }

    fn reject(&mut self, operation: GoodsAction) {
        let before = self.live.snapshot().state;
        assert_eq!(self.send(intent(operation)), Outcome::NoAuthority);
        assert_eq!(self.live.snapshot().state, before);
    }

    fn tick(&mut self) -> HandoverState {
        self.now += Duration::from_millis(550);
        self.live.tick(self.now);
        self.live.snapshot().state
    }

    fn wait_stopped(&mut self, ticks: u64) {
        for _ in 0..ticks {
            let state = self.tick();
            assert_eq!(shunter(&state).speed_mm_per_tick, 0);
            assert_eq!(state.leases[SHUNTER].requested_speed_mm_per_tick, 0);
        }
    }

    fn take(&mut self, route: &str) -> u64 {
        let before = self.live.snapshot();
        assert!(before.manual_goods.unwrap().can_take);
        check_locks(&before.state, route);
        assert_eq!(before.state.leases[SHUNTER].requested_speed_mm_per_tick, 0);
        let name = match route {
            OPENING => "workington-shunt",
            PICKUP => "goods-entry",
            EXIT => "goods-exit",
            _ => panic!("unexpected route"),
        };
        let signals = &before.state.route_signals;
        let signal = signals.iter().find(|s| s.id == name).unwrap();
        if route == PICKUP {
            assert_eq!(signal.aspect, SignalAspect::Red);
            assert!(signal.restricted);
        } else {
            assert_eq!(signal.aspect, SignalAspect::Green);
            assert_eq!(signal.clear_sample_tick, Some(before.state.railway.tick));
        }
        assert_eq!(self.send(acquire()), Outcome::Acquired);
        let taken = self.live.snapshot().state;
        assert_eq!(taken.railway, before.state.railway);
        taken.leases[SHUNTER].epoch
    }

    fn drive(&mut self, route: &str, step: u8, rate: u32, ticks: u64) {
        let epoch = self.take(route);
        assert_eq!(self.send(speed(epoch, step)), Outcome::Applied);
        for elapsed in 1..=ticks {
            let state = self.tick();
            let observed = shunter(&state).speed_mm_per_tick;
            assert_eq!(state.leases[SHUNTER].owner, Owner::Manual);
            if elapsed == ticks {
                assert_eq!(observed, 0);
                assert_eq!(state.leases[SHUNTER].requested_speed_mm_per_tick, 0);
                if route == PICKUP {
                    check_locks(&state, route);
                    assert_eq!(shunter(&state).position_mm, 80);
                } else {
                    assert!(shunter(&state).active_route.is_none());
                }
                break;
            }
            assert_eq!(observed, rate);
            check_locks(&state, route);
            if elapsed.is_multiple_of(4) {
                let beat = CabRequest::Heartbeat {
                    run_id: RUN,
                    client: CAB.into(),
                    epoch,
                };
                assert_eq!(self.send(beat), Outcome::Applied);
            }
        }
        let stopped = self.live.snapshot().state;
        assert_eq!(self.send(release(epoch)), Outcome::Released);
        assert_eq!(self.live.snapshot().state.railway, stopped.railway);
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Trial {
    Prompt,
    LateFirst,
    LateWithdrawal,
    Slower,
}

fn operate(trial: Trial) -> OperatingSessionReport {
    use GoodsAction::*;

    session(|cab| {
        cab.act(Start);
        cab.act(FaceSiding);
        cab.act(SetOut);
        if trial == Trial::LateFirst {
            cab.wait_stopped(6);
        }
        // Travel distances from the accepted R13 geometry and stock lengths.
        // The signalled speeds give ceil(6065 / 180), then ceil(3146 / rate).
        cab.drive(OPENING, 95, 180, 34);
        cab.wait_stopped(1);
        cab.act(Uncouple);
        let wagon = cab.live.snapshot().state.railway.wagon.unwrap();
        assert_eq!((wagon.start_mm, wagon.end_mm), (Some(0), Some(80)));
        if trial == Trial::LateWithdrawal {
            cab.wait_stopped(6);
        }
        cab.act(FaceHeadshunt);
        cab.act(Withdraw);
        if trial == Trial::Slower {
            cab.drive(EXIT, 63, 120, 27);
        } else {
            cab.drive(EXIT, 84, 160, 20);
        }
        cab.wait_stopped(5);
        cab.act(FaceWagon);
        cab.act(Collect);
        cab.drive(PICKUP, 32, 60, 53);
        cab.act(Couple);
        cab.act(RequestReturn);
        let applied = cab.tick();
        check_locks(&applied, PICKUP);
        let test = applied.brake_test.unwrap();
        assert_eq!(test.stage, BrakeTestStage::AwaitingRelease);
        let proved = cab.tick();
        check_locks(&proved, EXIT);
        assert_eq!(shunter(&proved).direction, Direction::Forward);
        let passed = proved.brake_test.unwrap();
        assert_eq!(passed.stage, BrakeTestStage::Passed);
        assert!(passed.withdrawn);
        cab.drive(EXIT, 84, 160, 20);
        for _ in 0..80 {
            if cab.live.snapshot().status == LiveStatus::Complete {
                return cab.live.operating_session_report().unwrap();
            }
            cab.tick();
        }
        panic!("passenger did not finish");
    })
}

fn check_timing(report: &OperatingSessionReport, trial: Trial) {
    // Only the opening movement shares Up East with the passenger. Waiting
    // after set-out leaves passenger timings unchanged. The slower withdrawal
    // needs 27 rather than 20 ticks, shifting all remaining goods moves by 7.
    let (opening, withdrawal, later) = match trial {
        Trial::Prompt => (0, 0, 0),
        Trial::LateFirst => (6, 6, 6),
        Trial::LateWithdrawal => (0, 6, 6),
        Trial::Slower => (0, 0, 7),
    };
    let expected = [
        ("goods-set-out", 0, 34 + opening),
        ("goods-withdraw", 35 + withdrawal, 55 + later),
        ("goods-pickup", 60 + later, 113 + later),
        ("goods-return", 115 + later, 135 + later),
        ("passenger-up", 34 + opening, 66 + opening),
        ("passenger-down", 66 + opening, 96 + opening),
        ("passenger-onward-up", 99 + opening, 131 + opening),
        ("passenger-onward-down", 131 + opening, 161 + opening),
    ];
    let table = &report.operating_session;
    assert_eq!(table.tick, 161 + opening);
    assert_eq!(table.movements.len(), expected.len());
    for (id, start, end) in expected {
        let row = table.movements.iter().find(|row| row.id == id).unwrap();
        assert_eq!(row.status, MovementStatus::Completed, "{id}");
        assert_eq!(row.departed_tick, Some(start), "{id}");
        assert_eq!(row.arrived_tick, Some(end), "{id}");
    }
}

fn check_journal(report: &OperatingSessionReport, trial: Trial) {
    use GoodsAction::*;

    let actions: Vec<_> = report
        .inputs
        .iter()
        .filter_map(|input| match input {
            OperatingSessionInput::ManualGoods { operation } => Some(*operation),
            _ => None,
        })
        .collect();
    assert_eq!(
        actions,
        [
            Start,
            FaceSiding,
            SetOut,
            Uncouple,
            FaceHeadshunt,
            Withdraw,
            FaceWagon,
            Collect,
            Couple,
            RequestReturn,
        ]
    );

    let steps = &report.handover.steps;
    let events = &report.handover.scenario.events;
    let mut reversals = 0;
    let mut returns = 0;
    let mut acquisitions = 0;
    let mut releases = 0;
    let mut speeds = Vec::new();
    let mut samples = Vec::new();
    let mut conflicts = Vec::new();
    assert_eq!(steps.len(), events.len());
    for (event, step) in events.iter().zip(steps) {
        let state = &step.state;
        let tick = state.railway.tick;
        assert_eq!(step.commands, step.acknowledgements);
        assert_eq!(state.leases[PASSENGER].owner, Owner::Automation);
        assert_eq!(state.route_signals.len(), 7);
        assert!(!state.recovery_required);
        if shunter(state).speed_mm_per_tick > 0 {
            assert_eq!(state.leases[SHUNTER].owner, Owner::Manual);
        }
        for d in &step.route_decisions {
            if d.locomotive == PASSENGER && d.result == ShuntingResult::RouteConflict {
                check_locks(state, OPENING);
                conflicts.push(tick);
            }
        }
        match event {
            HandoverEvent::AutoSpeed { locomotive, .. } => assert_eq!(locomotive, PASSENGER),
            HandoverEvent::Acquire { locomotive, .. } => {
                assert_eq!(locomotive, SHUNTER);
                assert_eq!(step.outcome, Some(Outcome::Acquired));
                acquisitions += 1;
            }
            HandoverEvent::Release { locomotive, .. } => {
                assert_eq!(locomotive, SHUNTER);
                assert_eq!(shunter(state).speed_mm_per_tick, 0);
                assert_eq!(step.outcome, Some(Outcome::Released));
                releases += 1;
            }
            HandoverEvent::ManualSpeed { locomotive, .. } => {
                assert_eq!(locomotive, SHUNTER);
                assert_eq!(step.outcome, Some(Outcome::Applied));
                speeds.push(state.leases[SHUNTER].requested_speed_mm_per_tick);
            }
            HandoverEvent::Reverse { locomotive } => {
                assert_eq!(locomotive, SHUNTER);
                assert_eq!(shunter(state).speed_mm_per_tick, 0);
                assert_eq!(step.route_decisions[0].result, ShuntingResult::Reversed);
                reversals += 1;
            }
            HandoverEvent::SampleBrakeTest {
                test_id,
                sample_id,
                feedback,
            } => {
                check_locks(state, PICKUP);
                assert_eq!(step.outcome, Some(Outcome::Applied));
                assert_eq!(state.brake_test.as_ref().unwrap().test_id, *test_id);
                samples.push((tick, *sample_id, *feedback));
            }
            HandoverEvent::WithdrawWagonPickup { .. } => {
                check_locks(state, EXIT);
                assert_eq!(step.route_decisions[0].result, ShuntingResult::Granted);
                returns += 1;
            }
            _ => {}
        }
    }
    let moves = &report.operating_session.movements;
    let pickup = moves.iter().find(|row| row.id == "goods-pickup").unwrap();
    let contact = pickup.arrived_tick.unwrap();
    assert_eq!(
        samples,
        [
            (contact + 1, 1, BrakeFeedback::Applied),
            (contact + 2, 2, BrakeFeedback::Released),
        ]
    );
    assert_eq!(reversals, 3);
    assert_eq!(returns, 1);
    assert_eq!((acquisitions, releases), (4, 4));
    let withdrawal = if trial == Trial::Slower { 120 } else { 160 };
    assert_eq!(speeds, [180, withdrawal, 60, 160]);
    let opening = moves.iter().find(|row| row.id == "goods-set-out").unwrap();
    let blocked: Vec<_> = (26..opening.arrived_tick.unwrap()).collect();
    assert_eq!(conflicts, blocked);
    let end = &steps.last().unwrap().state;
    assert!(end.railway.locks.is_empty());
    assert_eq!(shunter(end).block, "headshunt");
    let wagon = end.railway.wagon.as_ref().unwrap();
    assert_eq!(wagon.attached_to.as_deref(), Some(SHUNTER));
    assert_eq!(end.railway.occupancy["goods-siding"], None);
}

#[test]
fn manual_goods_drives_all_four_legs_under_automatic_signals() {
    for (name, trial) in [
        ("prompt", Trial::Prompt),
        ("late-first", Trial::LateFirst),
        ("late-withdrawal", Trial::LateWithdrawal),
        ("slower", Trial::Slower),
    ] {
        let report = operate(trial);
        assert!(report.maryport_r13 && !report.engine_driver_demo);
        check_timing(&report, trial);
        check_journal(&report, trial);
        assert!(report == operate(trial));
        assert!(replay_operating_session(&report).unwrap() == report);
        assert!(replay_handover(&report.handover).unwrap() == report.handover);
        let directory = Path::new("target/evidence");
        if directory.is_dir() {
            let mut bytes = serde_json::to_vec_pretty(&report).unwrap();
            bytes.push(b'\n');
            std::fs::write(directory.join(format!("r13-goods-{name}.json")), bytes).unwrap();
        }
    }
}

#[test]
fn manual_goods_rejects_stale_unproved_and_moving_commands() {
    use GoodsAction::*;

    session(|cab| {
        let stale = CabRequest::ManualGoods {
            run_id: RUN - 1,
            client: CAB.into(),
            operation: Start,
        };
        assert!(cab.live.command(stale, cab.now).is_err());
        cab.act(Start);
        cab.reject(SetOut);
        cab.reject(Collect);
        assert_eq!(cab.send(acquire()), Outcome::NoAuthority);
        cab.act(FaceSiding);
        cab.reject(FaceSiding);
        cab.act(SetOut);
        cab.reject(Uncouple);
        let epoch = cab.take(OPENING);
        assert_eq!(cab.send(speed(epoch - 1, 95)), Outcome::StaleLease);
        assert_eq!(cab.send(speed(epoch, 126)), Outcome::InvalidSpeed);
        assert_eq!(cab.send(speed(epoch, 95)), Outcome::Applied);
        let moving = cab.tick();
        assert_eq!(shunter(&moving).speed_mm_per_tick, 180);
        assert_eq!(cab.send(release(epoch)), Outcome::Unreconciled);
        cab.reject(Uncouple);
        cab.reject(FaceHeadshunt);
        assert_eq!(cab.live.snapshot().state, moving);
    });
}

#[test]
fn manual_goods_replay_rejects_missing_reordered_and_damaged_commands() {
    let report = operate(Trial::Prompt);
    assert!(replay_operating_session(&report).is_ok());
    let positions: Vec<_> = report
        .inputs
        .iter()
        .enumerate()
        .filter_map(|(i, input)| match input {
            OperatingSessionInput::ManualGoods { .. } => Some(i),
            _ => None,
        })
        .collect();
    assert_eq!(positions.len(), 10);
    for &index in &positions {
        let mut missing = report.clone();
        missing.inputs.remove(index);
        assert!(replay_operating_session(&missing).is_err());
    }
    let mut reordered = report.clone();
    reordered.inputs.swap(positions[8], positions[9]);
    assert!(replay_operating_session(&reordered).is_err());
    let mut damaged = report;
    let step = damaged
        .handover
        .steps
        .iter_mut()
        .find(|s| s.state.railway.tick == 114)
        .unwrap();
    assert!(step.state.railway.locks.remove("point:xo3-yard").is_some());
    assert!(replay_handover(&damaged.handover).is_err());
    assert!(replay_operating_session(&damaged).is_err());
}
