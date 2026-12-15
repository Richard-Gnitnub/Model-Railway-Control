//! Routine conflict properties and extended qualification on the virtual R12 railway.

use std::{
    collections::{BTreeMap, BTreeSet},
    time::Instant,
};

use model_railway_control::{
    handover::{
        HandoverEvent, HandoverReport, HandoverScenario, HandoverState, HandoverStep, Outcome,
        Owner, RosterEntry, Session, SessionRecoveryReason, replay_handover, simulate_handover,
        with_session,
    },
    maryport_live::{MaryportPilot, with_maryport_live_pilot},
    passing_loop::{PointPosition, RouteRequest},
    shunting::{
        BlockEnd, ShuntingDecision, ShuntingLocomotive, ShuntingResult, ShuntingRoute,
        ShuntingState, ShuntingTrack,
    },
};
use serde::Serialize;
use serde_json::json;

const SHUNTER: &str = "shunter";
const PASSENGER: &str = "passenger";
const HEADSHUNT: &str = "shunt-to-headshunt";
const UP: &str = "passenger-via-up";
const DOWN: &str = "passenger-via-down";
const SIDING: &str = "shunt-to-siding";
const FROM_SIDING: &str = "siding-to-headshunt";
const FROM_HEADSHUNT: &str = "qualification-headshunt-to-up-west";
const CAB: &str = "qualification-cab";
const SEED: u64 = 0x58a7_3b59_d1ce_2106;
const CASES: usize = 10_000;
const ENDURANCE_TICKS: u64 = 8 * 60 * 60;
const SHUNT_CYCLE: [&str; 4] = [HEADSHUNT, SIDING, FROM_SIDING, FROM_HEADSHUNT];

#[derive(Debug)]
struct Authority {
    destination: String,
    berth: (BlockEnd, u32),
    resources: BTreeMap<String, Option<PointPosition>>,
}

type Oracle = BTreeMap<String, Authority>;

fn connect(pair: &[String], first: &str, second: &str) -> bool {
    (pair[0] == first && pair[1] == second) || (pair[0] == second && pair[1] == first)
}

// The final connection determines which end the train enters. Do not infer
// its stopping coordinate from the reported facing, which could also be wrong.
fn berth(track: &ShuntingTrack, route: &ShuntingRoute) -> (BlockEnd, u32) {
    let [.., from, to] = route.blocks.as_slice() else {
        panic!("route without a final connection");
    };
    let joins = track.joins.iter().map(|j| (&j.ends[0], &j.ends[1]));
    let branches = track
        .points
        .iter()
        .flat_map(|p| [(&p.approach, &p.normal), (&p.approach, &p.reverse)]);
    let (_, entry) = joins
        .chain(branches)
        .flat_map(|(a, b)| [(a, b), (b, a)])
        .find(|(a, b)| a.block == *from && b.block == *to)
        .expect("connected destination");
    let block = track.blocks.iter().find(|b| b.id == *to).unwrap();
    match entry.end {
        BlockEnd::A => (BlockEnd::B, block.length_mm),
        BlockEnd::B => (BlockEnd::A, 0),
    }
}

// Derive the expected resources from adjacency and turnout branches in the
// public track description, independently of the simulator's lock manager.
fn authority_oracle(track: &ShuntingTrack) -> Oracle {
    track
        .routes
        .iter()
        .map(|route| {
            let mut resources: BTreeMap<_, _> = route
                .blocks
                .iter()
                .map(|id| (format!("block:{id}"), None))
                .collect();
            for pair in route.blocks.windows(2) {
                for point in &track.points {
                    let position = if connect(pair, &point.approach.block, &point.normal.block) {
                        Some(PointPosition::Normal)
                    } else if connect(pair, &point.approach.block, &point.reverse.block) {
                        Some(PointPosition::Reverse)
                    } else {
                        None
                    };
                    if let Some(position) = position {
                        let previous =
                            resources.insert(format!("point:{}", point.id), Some(position));
                        assert!(
                            previous.is_none() || previous == Some(Some(position)),
                            "route {} disagrees about point {}",
                            route.id,
                            point.id
                        );
                    }
                }
            }
            (
                route.id.clone(),
                Authority {
                    destination: route.blocks.last().unwrap().clone(),
                    berth: berth(track, route),
                    resources,
                },
            )
        })
        .collect()
}

fn check_grants<'a>(
    oracle: &Oracle,
    prior: &ShuntingState,
    decisions: &'a [ShuntingDecision],
) -> Result<BTreeMap<&'a str, &'a str>, String> {
    let mut occupied: BTreeSet<_> = prior.locks.keys().collect();
    let mut grants = BTreeMap::new();
    for decision in decisions
        .iter()
        .filter(|d| d.result == ShuntingResult::Granted)
    {
        let route = decision.route.as_ref().ok_or("grant omitted its route")?;
        let authority = oracle.get(route).ok_or("grant for an unknown route")?;
        for resource in authority.resources.keys() {
            if !occupied.insert(resource) {
                return Err(format!(
                    "conflicting grant for {} on {route} shares {resource}",
                    decision.locomotive
                ));
            }
            if let Some(block) = resource.strip_prefix("block:")
                && prior.occupancy[block]
                    .as_ref()
                    .is_some_and(|occupant| occupant != &decision.locomotive)
            {
                return Err(format!("grant into occupied block {block}"));
            }
        }
        let train = decision.locomotive.as_str();
        if grants.insert(train, route.as_str()).is_some() {
            return Err(format!("multiple grants for {train}"));
        }
    }
    Ok(grants)
}

fn check_lock_state(oracle: &Oracle, railway: &ShuntingState) -> Result<(), String> {
    let mut expected = 0;
    for train in &railway.locomotives {
        let Some(route) = &train.active_route else {
            if train.speed_mm_per_tick != 0 {
                return Err(format!("{} moves without a route", train.id));
            }
            continue;
        };
        for (resource, position) in &oracle[route].resources {
            expected += 1;
            let lock = railway.locks.get(resource);
            if !lock.is_some_and(|lock| lock.locomotive == train.id && lock.route == *route) {
                return Err(format!(
                    "{} on {route} has no matching lock for {resource}",
                    train.id
                ));
            }
            if let Some(point) = resource.strip_prefix("point:") {
                if railway.points.get(point) != position.as_ref() {
                    return Err(format!("locked point {point} is unaligned for {route}"));
                }
            } else if let Some(block) = resource.strip_prefix("block:")
                && railway.occupancy[block]
                    .as_ref()
                    .is_some_and(|occupant| occupant != &train.id)
            {
                return Err(format!(
                    "foreign occupancy in {block} locked to {}",
                    train.id
                ));
            }
        }
    }
    if railway.locks.len() != expected {
        return Err("orphan lock without active authority".to_owned());
    }
    Ok(())
}

fn audit(oracle: &Oracle, before: &HandoverState, step: &HandoverStep) -> Result<u64, String> {
    let after = &step.state.railway;
    let mut grants = check_grants(oracle, &before.railway, &step.route_decisions)?;
    check_lock_state(oracle, after)?;
    if before.railway.locomotives.len() != after.locomotives.len() {
        return Err("roster changed during the movement".into());
    }
    let mut arrivals = 0;
    for (prior, current) in before.railway.locomotives.iter().zip(&after.locomotives) {
        if prior.id != current.id {
            return Err("locomotive identity changed during the movement".into());
        }
        let grant = grants.remove(current.id.as_str());
        let Some(route) = &prior.active_route else {
            if current.active_route.as_deref() != grant {
                return Err(format!("authority differs from grant for {}", current.id));
            }
            continue;
        };
        if grant.is_some() || current.active_route.as_ref().is_some_and(|r| r != route) {
            return Err(format!(
                "authority replaced before release for {}",
                prior.id
            ));
        }
        if current.active_route.is_none() {
            let authority = &oracle[route];
            let footprint = after.occupancy.iter().filter_map(|(block, occupant)| {
                (occupant.as_ref() == Some(&current.id)).then_some(block)
            });
            if current.speed_mm_per_tick != 0
                || current.block != authority.destination
                || (current.facing, current.position_mm) != authority.berth
                || !footprint.eq([&authority.destination])
            {
                return Err(format!("route {route} released before a contained stop"));
            }
            arrivals += 1;
        }
    }
    if !grants.is_empty() {
        return Err("grant for a train outside the roster".into());
    }
    if step.commands != step.acknowledgements {
        return Err("virtual actuator acknowledgement differs from the command".to_owned());
    }
    if before.session_recovery.is_some()
        && step.state.session_recovery.is_some()
        && before.railway.locks != after.locks
    {
        return Err("session hold did not retain the existing locks".to_owned());
    }
    Ok(arrivals)
}

#[derive(Default, Serialize)]
struct Counts {
    events: u64,
    route_requests: u64,
    grants: u64,
    conflicting_grants: u64,
    conflict_refusals: u64,
    occupied_refusals: u64,
    other_refusals: u64,
    arrivals: u64,
    handovers: u64,
    recovered_faults: u64,
}

#[derive(Default)]
struct Trace {
    events: Vec<HandoverEvent>,
    steps: Vec<HandoverStep>,
}

struct Checked<'a, 'track> {
    session: &'a mut Session<'track>,
    oracle: &'a Oracle,
    state: HandoverState,
    counts: &'a mut Counts,
    trace: Option<Trace>,
    case: usize,
}

impl Checked<'_, '_> {
    fn apply(&mut self, event: HandoverEvent) -> (Option<Outcome>, Vec<ShuntingResult>) {
        let step = self.session.apply(&event);
        let arrivals = audit(self.oracle, &self.state, &step).unwrap_or_else(|why| {
            panic!(
                "case {} tick {} event {event:?}: {why}",
                self.case, self.state.railway.tick
            )
        });
        self.counts.events += 1;
        self.counts.arrivals += arrivals;
        let decisions: Vec<_> = step.route_decisions.iter().map(|d| d.result).collect();
        for decision in step.route_decisions.iter().filter(|d| d.route.is_some()) {
            self.counts.route_requests += 1;
            match decision.result {
                ShuntingResult::Granted => self.counts.grants += 1,
                ShuntingResult::RouteConflict => self.counts.conflict_refusals += 1,
                ShuntingResult::BlockOccupied => self.counts.occupied_refusals += 1,
                _ => self.counts.other_refusals += 1,
            }
        }
        let outcome = step.outcome;
        if let Some(trace) = &mut self.trace {
            self.state = step.state.clone();
            trace.events.push(event);
            trace.steps.push(step);
        } else {
            self.state = step.state;
        }
        (outcome, decisions)
    }

    fn expect(&mut self, event: HandoverEvent, outcome: Outcome) {
        assert_eq!(
            self.apply(event).0,
            Some(outcome),
            "case {} tick {}",
            self.case,
            self.state.railway.tick
        );
    }

    fn reserve(&mut self, requests: Vec<RouteRequest>) -> Vec<ShuntingResult> {
        self.apply(HandoverEvent::ReserveRoutes { requests }).1
    }

    fn depart(&mut self, locomotive: &str, cruise: u32) {
        let lease = &self.state.leases[locomotive];
        let speed = lease.speed_limit_mm_per_tick.unwrap_or(cruise).min(cruise);
        if lease.owner == Owner::Automation
            && lease.requested_speed_mm_per_tick == 0
            && self
                .state
                .railway
                .locomotives
                .iter()
                .any(|train| train.id == locomotive && train.active_route.is_some())
            && speed > 0
        {
            self.expect(
                HandoverEvent::AutoSpeed {
                    locomotive: locomotive.into(),
                    epoch: lease.epoch,
                    speed_mm_per_tick: speed,
                },
                Outcome::Applied,
            );
        }
    }

    fn handover(&mut self, locomotive: &str) {
        let old_epoch = self.state.leases[locomotive].epoch;
        let locks = self.state.railway.locks.clone();
        self.expect(
            HandoverEvent::Acquire {
                locomotive: locomotive.into(),
                client: CAB.into(),
            },
            Outcome::Acquired,
        );
        self.expect(
            HandoverEvent::ManualSpeed {
                locomotive: locomotive.into(),
                client: CAB.into(),
                epoch: old_epoch,
                speed_step: 32,
            },
            Outcome::StaleLease,
        );
        let epoch = self.state.leases[locomotive].epoch;
        self.expect(
            HandoverEvent::Release {
                locomotive: locomotive.into(),
                client: CAB.into(),
                epoch,
            },
            Outcome::Released,
        );
        assert_eq!(
            self.state.railway.locks, locks,
            "handover changed route locks"
        );
        self.counts.handovers += 1;
    }
}

fn request(locomotive: &str, route: &str) -> RouteRequest {
    RouteRequest {
        locomotive: locomotive.into(),
        route: route.into(),
    }
}

fn maryport() -> HandoverScenario {
    with_maryport_live_pilot(
        1,
        None,
        Some(MaryportPilot::SignalledTimetable),
        |session| Ok(session.report().scenario),
    )
    .expect("R12 signalled timetable")
}

// SplitMix64 with an explicit seed makes the scenario corpus portable.
fn next(state: &mut u64) -> u64 {
    *state = state.wrapping_add(0x9e37_79b9_7f4a_7c15);
    let mut value = *state;
    value = (value ^ (value >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    value = (value ^ (value >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    value ^ (value >> 31)
}

fn generate(
    template: &HandoverScenario,
    index: usize,
    random: &mut u64,
) -> (HandoverScenario, bool, u64) {
    let mut scenario = template.clone();
    let between = |random: &mut u64, start, span| start + (next(random) % span) as u32;
    for train in &mut scenario.locomotives {
        let (length, cruise) = if train.id == SHUNTER {
            (between(random, 120, 80), between(random, 120, 121))
        } else {
            (between(random, 800, 375), between(random, 300, 301))
        };
        train.length_mm = length;
        train.cruise_speed_mm_per_tick = cruise;
    }
    if index % 6 == 4 {
        scenario.locomotives.push(ShuntingLocomotive {
            id: "berth-occupant".into(),
            start_block: "up-xo1-xo3".into(),
            start_facing: BlockEnd::A,
            length_mm: between(random, 20, 41),
            cruise_speed_mm_per_tick: 140,
            motion_profile: None,
            traction_profile: None,
        });
        scenario.roster.push(RosterEntry {
            locomotive: "berth-occupant".into(),
            address: "S5".into(),
        });
    }
    (scenario, next(random) & 1 == 0, next(random) % 3)
}

fn run_case(
    checked: &mut Checked<'_, '_>,
    index: usize,
    shunter_first: bool,
    gap: u64,
    reason: SessionRecoveryReason,
) {
    use ShuntingResult::{BlockOccupied, Granted, LocomotiveBusy, RecoveryRequired, RouteConflict};
    let (first, second) = if shunter_first {
        (request(SHUNTER, HEADSHUNT), request(PASSENGER, UP))
    } else {
        (request(PASSENGER, UP), request(SHUNTER, HEADSHUNT))
    };
    let expect =
        |actual: Vec<_>, expected: &[_]| assert_eq!(actual, expected, "generated case {index}");
    match index % 6 {
        0 => expect(
            checked.reserve(vec![first, second]),
            &[Granted, RouteConflict],
        ),
        1 => {
            expect(checked.reserve(vec![first]), &[Granted]);
            for _ in 0..gap {
                checked.apply(HandoverEvent::Tick {});
            }
            expect(
                checked.reserve(vec![second.clone(), second]),
                &[RouteConflict, RouteConflict],
            );
        }
        2 => expect(
            checked.reserve(vec![first.clone(), second.clone(), first, second]),
            &[Granted, RouteConflict, LocomotiveBusy, RouteConflict],
        ),
        3 => {
            let locomotive = first.locomotive.clone();
            expect(checked.reserve(vec![first]), &[Granted]);
            checked.handover(&locomotive);
            expect(checked.reserve(vec![second]), &[RouteConflict]);
        }
        4 => expect(
            checked.reserve(vec![first, second]),
            &[BlockOccupied, BlockOccupied],
        ),
        _ => {
            checked.expect(HandoverEvent::HoldSession { reason }, Outcome::Applied);
            let hold = checked.state.session_recovery.as_ref().expect("new hold");
            assert_eq!(hold.reason, reason);
            expect(
                checked.reserve(vec![first.clone(), second.clone()]),
                &[RecoveryRequired, RecoveryRequired],
            );
            checked.apply(HandoverEvent::Tick {});
            reconcile(checked);
            expect(
                checked.reserve(vec![first, second]),
                &[Granted, RouteConflict],
            );
        }
    }
}

fn finish_contenders(checked: &mut Checked<'_, '_>, locomotives: &[ShuntingLocomotive]) {
    let routes = [request(SHUNTER, HEADSHUNT), request(PASSENGER, UP)];
    for _ in 0..180 {
        let railway = &checked.state.railway;
        if routes.iter().all(|request| {
            railway.locomotives.iter().any(|train| {
                train.id == request.locomotive
                    && train.active_route.is_none()
                    && train.block == checked.oracle[&request.route].destination
            })
        }) {
            return;
        }
        let contenders: Vec<_> = routes
            .iter()
            .zip(locomotives)
            .filter(|(request, config)| {
                railway.locomotives.iter().any(|train| {
                    train.id == request.locomotive
                        && train.active_route.is_none()
                        && train.block == config.start_block
                })
            })
            .map(|(request, _)| request.clone())
            .collect();
        if !contenders.is_empty() {
            assert!(
                checked.reserve(contenders).iter().all(|decision| matches!(
                    decision,
                    ShuntingResult::Granted | ShuntingResult::RouteConflict
                )),
                "case {} refused an eligible retry",
                checked.case
            );
        }
        for train in locomotives {
            checked.depart(&train.id, train.cruise_speed_mm_per_tick);
        }
        checked.apply(HandoverEvent::Tick {});
    }
    panic!(
        "case {} did not complete both movements within 180 ticks",
        checked.case
    );
}

fn reconcile(checked: &mut Checked<'_, '_>) {
    let hold = checked
        .state
        .session_recovery
        .clone()
        .expect("session hold");
    checked.expect(
        HandoverEvent::AcknowledgeSessionRecovery { hold_id: hold.id },
        Outcome::Unreconciled,
    );
    checked.expect(
        HandoverEvent::SampleSessionRecovery {
            hold_id: hold.id,
            sample_id: hold.feedback_floor,
        },
        Outcome::Unreconciled,
    );
    checked.expect(
        HandoverEvent::SampleSessionRecovery {
            hold_id: hold.id,
            sample_id: hold.feedback_floor + 1,
        },
        Outcome::Applied,
    );
    checked.expect(
        HandoverEvent::AcknowledgeSessionRecovery { hold_id: hold.id },
        Outcome::Applied,
    );
    checked.counts.recovered_faults += 1;
}

const FAULTS: [SessionRecoveryReason; 5] = [
    SessionRecoveryReason::Detector,
    SessionRecoveryReason::Point,
    SessionRecoveryReason::CommandStation,
    SessionRecoveryReason::CabDisconnected,
    SessionRecoveryReason::Restart,
];

#[test]
fn qualification_oracle_rejects_an_impossible_grant_and_missing_lock() {
    let scenario = maryport();
    let oracle = authority_oracle(&scenario.handover);
    with_session(&scenario, |session| {
        let before = session.state();
        let mut step = session.apply(&HandoverEvent::ReserveRoutes {
            requests: vec![request(SHUNTER, HEADSHUNT), request(PASSENGER, UP)],
        });
        assert_eq!(audit(&oracle, &before, &step), Ok(0));
        let mut unreported = step.clone();
        unreported.route_decisions.clear();
        assert!(audit(&oracle, &before, &unreported).is_err());
        let mut missing = step.clone();
        missing.state.railway.locomotives.pop();
        assert!(audit(&oracle, &before, &missing).is_err());
        let mut occupied = before.clone();
        let blocks = &mut occupied.railway.occupancy;
        blocks.insert("headshunt".into(), Some("parked-stock".into()));
        assert!(audit(&oracle, &occupied, &step).is_err());
        step.route_decisions[1].result = ShuntingResult::Granted;
        assert!(
            audit(&oracle, &before, &step)
                .unwrap_err()
                .contains("conflicting grant")
        );
        step.route_decisions[1].result = ShuntingResult::RouteConflict;
        assert!(step.state.railway.locks.remove("point:xo3-yard").is_some());
        assert!(
            audit(&oracle, &before, &step)
                .unwrap_err()
                .contains("point:xo3-yard")
        );
        Ok(())
    })
    .expect("negative controls");
}

#[test]
fn stopped_head_in_the_headshunt_does_not_clear_the_tail_or_release_xo3() {
    let mut scenario = maryport();
    let oracle = authority_oracle(&scenario.handover);
    let reserve = |train, route| HandoverEvent::ReserveRoutes {
        requests: vec![request(train, route)],
    };
    let drive = |speed_mm_per_tick| HandoverEvent::AutoSpeed {
        locomotive: SHUNTER.into(),
        epoch: 0,
        speed_mm_per_tick,
    };
    // R12 has 73 + 547 mm between the starting berth and the headshunt.
    // At 660 mm the head is 40 mm inside and the tail still fouls XO3.
    let tick = HandoverEvent::Tick {};
    scenario
        .events
        .extend([reserve(SHUNTER, HEADSHUNT), drive(110)]);
    scenario.events.extend(vec![tick.clone(); 6]);
    scenario.events.extend([
        drive(0),
        tick.clone(),
        reserve(PASSENGER, UP),
        drive(120),
        tick.clone(),
        tick,
        reserve(PASSENGER, UP),
    ]);
    let report = simulate_handover(scenario).unwrap();
    let locks = &report.steps[0].state.railway.locks;
    assert!(locks.contains_key("point:xo3-yard"));
    let [brake, stopped, refused, restart, moving, arrived, granted] = &report.steps[8..] else {
        panic!("unexpected headshunt sequence");
    };
    for step in [stopped, refused, restart, moving] {
        let railway = &step.state.railway;
        assert_eq!(&railway.locks, locks);
        for block in ["xo3-lead", "headshunt"] {
            assert_eq!(railway.occupancy[block].as_deref(), Some(SHUNTER));
        }
    }
    assert_eq!(stopped.state.railway.locomotives[0].speed_mm_per_tick, 0);
    assert_eq!(stopped.state.railway.locomotives[0].position_mm, 40);
    assert_eq!(
        refused.route_decisions[0].result,
        ShuntingResult::RouteConflict
    );
    assert!(arrived.state.railway.locks.is_empty());
    assert_eq!(arrived.state.railway.occupancy["xo3-lead"], None);
    assert_eq!(granted.route_decisions[0].result, ShuntingResult::Granted);
    assert_eq!(replay_handover(&report).unwrap(), report);

    // A consistent-looking unlocked snapshot must still fail the independent audit.
    let mut premature = stopped.clone();
    premature.state.railway.locks.clear();
    premature.state.railway.locomotives[0].active_route = None;
    assert_eq!(audit(&oracle, &brake.state, stopped), Ok(0));
    assert_eq!(audit(&oracle, &moving.state, arrived), Ok(1));
    assert!(audit(&oracle, &brake.state, &premature).is_err());
    let mut short = arrived.clone();
    short.state.railway.locomotives[0].position_mm -= 1;
    assert!(audit(&oracle, &moving.state, &short).is_err());
    let mut wrong_end = arrived.clone();
    let train = &mut wrong_end.state.railway.locomotives[0];
    train.position_mm = 0;
    train.facing = BlockEnd::A;
    assert!(audit(&oracle, &moving.state, &wrong_end).is_err());
    let mut fouled = arrived.clone();
    fouled
        .state
        .railway
        .occupancy
        .insert("xo3-lead".into(), Some(SHUNTER.into()));
    assert!(audit(&oracle, &moving.state, &fouled).is_err());
}

#[test]
#[ignore = "full release qualification"]
fn qualification_generated_conflicts() {
    exercise_conflicts(CASES);
}

#[test]
fn routine_conflict_properties_cover_all_six_modes_and_five_recovery_reasons() {
    // Two cycles through the 30 combinations. Keep full qualification separate.
    exercise_conflicts(60);
}

fn exercise_conflicts(cases: usize) {
    let started = Instant::now();
    let base = maryport();
    let oracle = authority_oracle(&base.handover);
    let mut rng = SEED;
    let mut counts = Counts::default();
    let mut modes = [0; 6];
    let mut replays = 0;
    let mut signatures = BTreeSet::new();
    for index in 0..cases {
        let (mut scenario, first, gap) = generate(&base, index, &mut rng);
        let signature = scenario
            .locomotives
            .iter()
            .map(|train| (train.length_mm, train.cruise_speed_mm_per_tick))
            .collect::<Vec<_>>();
        let mode = index % 6;
        let gap_signature = if mode == 1 { gap } else { 0 };
        assert!(
            signatures.insert((mode, first, gap_signature, signature)),
            "duplicate generated case {index}"
        );
        let (initial, trace) = with_session(&scenario, |session| {
            let initial = session.state();
            let mut checked = Checked {
                session,
                oracle: &oracle,
                state: initial.clone(),
                counts: &mut counts,
                trace: (index % 101 == 0).then(Trace::default),
                case: index,
            };
            run_case(
                &mut checked,
                index,
                first,
                gap,
                FAULTS[index % FAULTS.len()],
            );
            if mode != 4 {
                finish_contenders(&mut checked, &scenario.locomotives);
            }
            Ok((initial, checked.trace))
        })
        .unwrap_or_else(|why| panic!("cannot launch generated case {index}: {why}"));
        modes[index % modes.len()] += 1;
        if let Some(trace) = trace {
            scenario.events = trace.events;
            let recorded = HandoverReport {
                scenario,
                initial,
                steps: trace.steps,
            };
            assert_eq!(
                replay_handover(&recorded),
                Ok(recorded.clone()),
                "sampled replay {index}"
            );
            replays += 1;
        }
    }
    assert!(modes.iter().all(|count| *count > 0));
    assert_eq!(replays, cases.div_ceil(101));
    assert_eq!(counts.recovered_faults, modes[5] as u64);
    assert_eq!(counts.grants as usize, (cases - modes[4]) * 2);
    assert_eq!(counts.arrivals as usize, (cases - modes[4]) * 2);
    assert!(counts.conflict_refusals > 0 && counts.occupied_refusals > 0);
    println!(
        "{}",
        json!({
            "suite":"generated_conflicts","seed": format!("0x{SEED:016x}"), "scenarios":cases,
            "distinct_generated_inputs":signatures.len(), "independent_replays":replays, "counts":counts,
            "cases_with_both_movements_complete": cases - modes[4], "occupied_cases_held": modes[4],
            "modes":{"batched_competitors":modes[0],"staggered_retry":modes[1],"duplicates":modes[2],
            "cab_takeover_and_stale_epoch":modes[3],"occupied_common_block":modes[4],"session_hold_and_recovery":modes[5]},
            "wall_seconds": started.elapsed().as_secs_f64(),
        })
    );
}

fn endurance_loop(
    checked: &mut Checked<'_, '_>,
    shunter_cruise: u32,
    passenger_cruise: u32,
) -> [u64; 6] {
    let mut grants = [0; 6];
    let mut shunt = 0;
    let mut next_up = true;
    let mut reversed = true;
    let mut quiet_ticks = [0; 2];
    for index in 0..ENDURANCE_TICKS {
        if index != 0 && index % 997 == 0 {
            let reason = FAULTS[(index / 997 - 1) as usize % FAULTS.len()];
            checked.expect(HandoverEvent::HoldSession { reason }, Outcome::Applied);
        }
        if checked.state.session_recovery.is_some() {
            checked.apply(HandoverEvent::Tick {});
            if checked
                .state
                .railway
                .locomotives
                .iter()
                .all(|train| train.speed_mm_per_tick == 0)
            {
                reconcile(checked);
            }
        } else {
            let mut requests = Vec::new();
            let parked_shunter = checked
                .state
                .railway
                .locomotives
                .iter()
                .any(|train| train.id == SHUNTER && train.active_route.is_none());
            if parked_shunter {
                if !reversed {
                    let decision = checked
                        .apply(HandoverEvent::Reverse {
                            locomotive: SHUNTER.into(),
                        })
                        .1;
                    assert_eq!(decision, [ShuntingResult::Reversed]);
                    reversed = true;
                }
                requests.push(request(SHUNTER, SHUNT_CYCLE[shunt]));
            }
            if checked
                .state
                .railway
                .locomotives
                .iter()
                .any(|train| train.id == PASSENGER && train.active_route.is_none())
            {
                requests.push(request(PASSENGER, if next_up { UP } else { DOWN }));
            }
            if !requests.is_empty() {
                let decisions = checked.reserve(requests.clone());
                assert_eq!(decisions.len(), requests.len());
                for (request, decision) in requests.iter().zip(decisions) {
                    match decision {
                        ShuntingResult::Granted if request.locomotive == SHUNTER => {
                            grants[shunt] += 1;
                            shunt = (shunt + 1) % SHUNT_CYCLE.len();
                            reversed = false;
                        }
                        ShuntingResult::Granted => {
                            grants[if next_up { 4 } else { 5 }] += 1;
                            next_up = !next_up;
                        }
                        ShuntingResult::RouteConflict | ShuntingResult::BlockOccupied => {}
                        other => {
                            panic!("tick {index} concerning {request:?}: unexpected {other:?}")
                        }
                    }
                }
            }
            checked.depart(SHUNTER, shunter_cruise);
            checked.depart(PASSENGER, passenger_cruise);
            if index % 503 == 0
                && checked
                    .state
                    .railway
                    .locomotives
                    .iter()
                    .any(|train| train.id == SHUNTER && train.speed_mm_per_tick > 0)
            {
                checked.handover(SHUNTER);
            }
            checked.apply(HandoverEvent::Tick {});
        }

        for (quiet, train) in quiet_ticks
            .iter_mut()
            .zip(&checked.state.railway.locomotives)
        {
            *quiet = if train.speed_mm_per_tick != 0 {
                0
            } else {
                *quiet + 1
            };
            assert!(
                *quiet < 500,
                "{} has remained stationary for {} ticks at tick {index}",
                train.id,
                *quiet
            );
        }
        assert_eq!(checked.state.railway.tick, index + 1);
    }
    grants
}

#[test]
#[ignore = "full release qualification"]
fn qualification_eight_hour_endurance() {
    let started = Instant::now();
    let mut scenario = maryport();
    let mut return_blocks = scenario
        .handover
        .routes
        .iter()
        .find(|route| route.id == HEADSHUNT)
        .expect("shunt to headshunt")
        .blocks
        .clone();
    return_blocks.reverse();
    scenario.handover.routes.push(ShuntingRoute {
        id: FROM_HEADSHUNT.into(),
        blocks: return_blocks,
    });
    let oracle = authority_oracle(&scenario.handover);
    let cruise = |id| {
        scenario
            .locomotives
            .iter()
            .find(|loco| loco.id == id)
            .unwrap()
            .cruise_speed_mm_per_tick
    };
    let mut counts = Counts::default();
    let grants = with_session(&scenario, |session| {
        let state = session.state();
        let mut checked = Checked {
            session,
            oracle: &oracle,
            state,
            counts: &mut counts,
            trace: None,
            case: CASES,
        };
        Ok(endurance_loop(
            &mut checked,
            cruise(SHUNTER),
            cruise(PASSENGER),
        ))
    })
    .expect("continuous R12 qualification");
    assert!(grants.iter().all(|count| *count > 100), "{grants:?}");
    assert_eq!(counts.recovered_faults, (ENDURANCE_TICKS - 1) / 997);
    assert!(counts.conflict_refusals > 0 && counts.handovers > 0 && counts.arrivals > 1000);
    println!(
        "{}",
        json!({
            "suite":"eight_hour_endurance","simulated_tick_ms":1000,"simulated_seconds":ENDURANCE_TICKS,
            "simulation_ticks":ENDURANCE_TICKS,"sessions":1,"virtual_trains":2,
            "grants_by_route": {
                (HEADSHUNT):grants[0], (SIDING):grants[1], (FROM_SIDING):grants[2],
                (FROM_HEADSHUNT):grants[3], (UP):grants[4], (DOWN):grants[5],
            },
            "counts":counts,"wall_seconds":started.elapsed().as_secs_f64(),
        })
    );
}
