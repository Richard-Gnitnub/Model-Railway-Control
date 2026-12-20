//! Timetable for the live Maryport demonstration. Route decisions still come from the handover session.

use serde::{Deserialize, Serialize};

use crate::{handover::Owner, shunting::ShuntingResult, timetable::MovementStatus};

pub(super) const SHUNTER: &str = "shunter";
pub(super) const PASSENGER: &str = "passenger";
pub(super) const DOWN_TRAIN: &str = "passenger-down";
pub(super) const TO_HEADSHUNT: &str = "shunt-to-headshunt";
pub(super) const UP_TO_SIDING: &str = "up-to-siding";
pub(super) const TO_SIDING: &str = "shunt-to-siding";
pub(super) const SIDING_TO_HEADSHUNT: &str = "siding-to-headshunt";
pub(super) const HEADSHUNT: &str = "headshunt";
pub(super) const GOODS_SIDING: &str = "goods-siding";
pub(super) const PASSENGER_UP: &str = "passenger-via-up";
pub(super) const PASSENGER_DOWN: &str = "passenger-via-down";
const ENGINE_DRIVER_PASSENGER_DELAY_TICKS: u64 = 17;

/// An absent edition identifies the bookings used through the stopping trial.
/// A journal selects built-in timings, never user-supplied dispatch times.
#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum TimetableEdition {
    FiveMinute,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct OperatingTimetableSnapshot {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub edition: Option<TimetableEdition>,
    pub tick: u64,
    pub movements: Vec<OperatingMovementSnapshot>,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct OperatingMovementSnapshot {
    pub id: String,
    pub label: String,
    pub locomotive: String,
    pub route: String,
    pub due_tick: u64,
    pub due_arrival_tick: u64,
    pub departed_tick: Option<u64>,
    pub arrived_tick: Option<u64>,
    pub status: MovementStatus,
    pub wait_reason: Option<String>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum MovementKind {
    Running,
    Propel,
    SetOutWithdrawal,
    Pickup,
    PickupWithdrawal,
}

#[derive(Clone, Copy)]
pub(super) struct Movement {
    id: &'static str,
    label: &'static str,
    pub locomotive: &'static str,
    pub route: &'static str,
    pub destination: &'static str,
    due_tick: u64,
    due_arrival_tick: u64,
    dwell_ticks: u64,
    pub kind: MovementKind,
}

const MOVEMENTS: [Movement; 9] = [
    Movement {
        id: "goods-headshunt",
        label: "Goods to headshunt",
        locomotive: SHUNTER,
        route: TO_HEADSHUNT,
        destination: HEADSHUNT,
        due_tick: 0,
        due_arrival_tick: 4,
        dwell_ticks: 0,
        kind: MovementKind::Running,
    },
    Movement {
        id: "passenger-up",
        label: "Passenger via Up main",
        locomotive: PASSENGER,
        route: PASSENGER_UP,
        destination: "down-west",
        due_tick: 0,
        due_arrival_tick: 16,
        dwell_ticks: 0,
        kind: MovementKind::Running,
    },
    Movement {
        id: "goods-set-out",
        label: "Propel wagon into goods siding",
        locomotive: SHUNTER,
        route: TO_SIDING,
        destination: GOODS_SIDING,
        due_tick: 4,
        due_arrival_tick: 19,
        dwell_ticks: 0,
        kind: MovementKind::Propel,
    },
    Movement {
        id: "passenger-down",
        label: "Passenger to platform via Down main",
        locomotive: PASSENGER,
        route: PASSENGER_DOWN,
        destination: "down-platform",
        due_tick: 16,
        due_arrival_tick: 32,
        dwell_ticks: 0,
        kind: MovementKind::Running,
    },
    Movement {
        id: "goods-withdraw",
        label: "Leave wagon and clear siding",
        locomotive: SHUNTER,
        route: SIDING_TO_HEADSHUNT,
        destination: HEADSHUNT,
        due_tick: 20,
        due_arrival_tick: 34,
        dwell_ticks: 1,
        kind: MovementKind::SetOutWithdrawal,
    },
    Movement {
        id: "passenger-onward-up",
        label: "Passenger onward via Up main",
        locomotive: PASSENGER,
        route: PASSENGER_UP,
        destination: "down-west",
        due_tick: 39,
        due_arrival_tick: 55,
        dwell_ticks: 3,
        kind: MovementKind::Running,
    },
    Movement {
        id: "goods-pickup",
        label: "Collect wagon at crawl speed",
        locomotive: SHUNTER,
        route: TO_SIDING,
        destination: GOODS_SIDING,
        due_tick: 42,
        due_arrival_tick: 97,
        dwell_ticks: 5,
        kind: MovementKind::Pickup,
    },
    Movement {
        id: "passenger-onward-down",
        label: "Passenger completes circuit",
        locomotive: PASSENGER,
        route: PASSENGER_DOWN,
        destination: "down-platform",
        due_tick: 55,
        due_arrival_tick: 71,
        dwell_ticks: 0,
        kind: MovementKind::Running,
    },
    Movement {
        id: "goods-return",
        label: "Draw wagon clear to headshunt",
        locomotive: SHUNTER,
        route: SIDING_TO_HEADSHUNT,
        destination: HEADSHUNT,
        due_tick: 97,
        due_arrival_tick: 112,
        dwell_ticks: 0,
        kind: MovementKind::PickupWithdrawal,
    },
];

/// Absolute slots use three-second ticks from 16:30. Passenger allowances
/// are durations. The dispatcher still requires the route and actual dwell.
struct AutomaticTimes {
    opening: u64,
    entries: [u64; 4],
    up_in_out: (u64, u64),
    down_in_out: (u64, u64),
    set_out: (u64, u64),
    withdraw: (u64, u64),
    pickup: (u64, u64),
    goods_return: (u64, u64),
}

const ORIGINAL: AutomaticTimes = AutomaticTimes {
    opening: 25,
    entries: [42, 90, 137, 186],
    up_in_out: (15, 15),
    down_in_out: (25, 7),
    set_out: (0, 35),
    withdraw: (36, 56),
    pickup: (61, 114),
    goods_return: (117, 137),
};

const FIVE_MINUTE: AutomaticTimes = AutomaticTimes {
    opening: 40,
    // Down can take the short authority nine seconds after the Up leaves.
    // Up needs the complete platform route after the opposing Down exit.
    entries: [43, 105, 143, 205],
    up_in_out: (20, 21),
    down_in_out: (35, 12),
    set_out: (0, 40),
    withdraw: (41, 66),
    pickup: (71, 127),
    goods_return: (130, 155),
};

pub(super) struct OperatingTimetable {
    edition: Option<TimetableEdition>,
    movements: Vec<Movement>,
    progress: Vec<MovementProgress>,
}

#[derive(Clone, Default)]
struct MovementProgress {
    status: MovementStatus,
    departed_tick: Option<u64>,
    arrived_tick: Option<u64>,
    wait_reason: Option<&'static str>,
}

impl OperatingTimetable {
    pub(super) fn new(
        engine_driver_demo: bool,
        distributed_freight: bool,
        r13: bool,
        brake_test: bool,
    ) -> Self {
        let mut movements = MOVEMENTS.to_vec();
        if distributed_freight {
            movements[1].label = "Freight via Up main";
            movements[3].label = "Freight booked stop via Down main";
            movements[5].label = "Freight onward via Up main";
            movements[7].label = "Freight completes circuit";
        }
        if r13 {
            // The common leg of XO3 yard is the siding. Propel from the Up
            // directly, then reverse for the first trip to the headshunt.
            movements[0] = Movement {
                label: "Propel wagon via XO3",
                route: UP_TO_SIDING,
                due_tick: 0,
                due_arrival_tick: 26,
                ..movements.remove(2)
            };
            for movement in &mut movements[1..] {
                let delay = if movement.locomotive == PASSENGER {
                    26
                } else {
                    7
                };
                movement.due_tick += delay;
                movement.due_arrival_tick += delay;
                // R13 pickup starts at tick 49. Covering 3,146 mm at 60 mm/tick
                // takes 53 ticks. Once coupled, brake proof determines departure.
                if brake_test {
                    const CONTACT: u64 = 49 + 53;
                    match movement.kind {
                        MovementKind::Pickup => movement.due_arrival_tick = CONTACT,
                        MovementKind::PickupWithdrawal => movement.due_tick = CONTACT,
                        _ => {}
                    }
                }
            }
            movements.sort_by_key(|movement| movement.due_tick);
        }
        if engine_driver_demo {
            // Give the phone cab time to acquire the moving shunter before the passenger leaves.
            for movement in &mut movements {
                if movement.locomotive == PASSENGER {
                    movement.due_tick += ENGINE_DRIVER_PASSENGER_DELAY_TICKS;
                    movement.due_arrival_tick += ENGINE_DRIVER_PASSENGER_DELAY_TICKS;
                }
            }
            movements.sort_by_key(|movement| movement.due_tick);
        }
        Self {
            edition: None,
            progress: vec![MovementProgress::default(); movements.len()],
            movements,
        }
    }

    /// A call consists of an inbound authority to the platform, a dwell
    /// measured from the actual stop and a new authority towards the exit.
    /// The two distant berths are the staging limits of this model railway.
    pub(super) fn use_automatic_calls(&mut self, edition: Option<TimetableEdition>) {
        const DWELL: u64 = 15; // 45 seconds at three railway seconds per tick.
        self.edition = edition;
        let times = match edition {
            Some(TimetableEdition::FiveMinute) => FIVE_MINUTE,
            None => ORIGINAL,
        };
        let up = Movement {
            id: "up-open",
            label: "Up to Workington",
            locomotive: PASSENGER,
            route: "platform-to-up-east",
            destination: "up-east",
            due_tick: times.opening,
            due_arrival_tick: times.opening + times.up_in_out.1,
            dwell_ticks: DWELL,
            kind: MovementKind::Running,
        };
        let down = Movement {
            label: "Down to Carlisle",
            locomotive: DOWN_TRAIN,
            route: "down-from-platform",
            destination: "down-north",
            ..up
        };
        self.movements.retain(|m| m.locomotive == SHUNTER);
        for m in &mut self.movements {
            (m.due_tick, m.due_arrival_tick) = match m.kind {
                MovementKind::Propel => times.set_out,
                MovementKind::SetOutWithdrawal => times.withdraw,
                MovementKind::Pickup => times.pickup,
                MovementKind::PickupWithdrawal => times.goods_return,
                MovementKind::Running => unreachable!("R13 shunter only has yard bookings"),
            };
        }
        self.movements.push(up);
        let [down1, up1, down2, up2] = times.entries;
        for (arrival, departure, due, outbound, inbound) in [
            ("down-1-in", "down-1-out", down1, down, PASSENGER_DOWN),
            ("up-1-in", "up-1-out", up1, up, PASSENGER_UP),
            ("down-2-in", "down-2-out", down2, down, PASSENGER_DOWN),
            ("up-2-in", "up-2-out", up2, up, PASSENGER_UP),
        ] {
            let (approach, exit) = if inbound == PASSENGER_DOWN {
                times.down_in_out
            } else {
                times.up_in_out
            };
            let stop = due + approach;
            self.movements.push(Movement {
                id: arrival,
                route: inbound,
                destination: "down-platform",
                due_tick: due,
                due_arrival_tick: stop,
                dwell_ticks: 0,
                ..outbound
            });
            self.movements.push(Movement {
                id: departure,
                due_tick: stop + DWELL,
                due_arrival_tick: stop + DWELL + exit,
                ..outbound
            });
        }
        self.movements.sort_by_key(|m| m.due_tick);
        self.progress = vec![MovementProgress::default(); self.movements.len()];
    }

    // Apply on the tick before withdrawal so the release sample is fresh
    // when booked. If coupling runs late the two observations still take
    // separate ticks. Older workings start immediately after coupling.
    pub(super) fn brake_application_due(&self, tick: u64) -> bool {
        match self.edition {
            Some(TimetableEdition::FiveMinute) => tick >= FIVE_MINUTE.goods_return.0 - 1,
            None => true,
        }
    }

    pub(super) fn use_platform_loop(&mut self) {
        for movement in &mut self.movements {
            if movement.locomotive == PASSENGER {
                movement.destination = "down-platform";
                // Give both changes of ends the existing platform dwell.
                if movement.route == PASSENGER_DOWN {
                    movement.dwell_ticks = 3;
                }
            }
        }
    }

    pub(super) fn movements(&self) -> &[Movement] {
        &self.movements
    }

    pub(super) fn snapshot(&self, tick: u64) -> OperatingTimetableSnapshot {
        let movements = self
            .movements
            .iter()
            .zip(&self.progress)
            .map(|(movement, progress)| OperatingMovementSnapshot {
                id: movement.id.to_owned(),
                label: movement.label.to_owned(),
                locomotive: movement.locomotive.to_owned(),
                route: movement.route.to_owned(),
                due_tick: movement.due_tick,
                due_arrival_tick: movement.due_arrival_tick,
                departed_tick: progress.departed_tick,
                arrived_tick: progress.arrived_tick,
                status: progress.status,
                wait_reason: progress.wait_reason.map(str::to_owned),
            })
            .collect();
        OperatingTimetableSnapshot {
            edition: self.edition,
            tick,
            movements,
        }
    }

    pub(super) fn running(&self, index: usize) -> bool {
        self.progress[index].status == MovementStatus::Running
    }

    pub(super) fn complete_move(&mut self, index: usize, tick: u64) {
        let progress = &mut self.progress[index];
        progress.arrived_tick = Some(tick);
        progress.status = MovementStatus::Completed;
    }

    pub(super) fn ready(&mut self, index: usize, tick: u64, owner: Owner) -> bool {
        if !self.due_to_dispatch(index, tick) {
            return false;
        }
        let reason = self.dispatch_wait_reason(index, tick, owner);
        if let Some(reason) = reason {
            self.wait(index, reason);
        }
        reason.is_none()
    }

    pub(super) fn next_booked(&self, locomotive: &str) -> Option<(usize, Movement)> {
        self.movements
            .iter()
            .copied()
            .enumerate()
            .find(|(index, movement)| {
                movement.locomotive == locomotive
                    && self.progress[*index].status != MovementStatus::Completed
            })
    }

    pub(super) fn ready_for_request(&self, index: usize, tick: u64, owner: Owner) -> bool {
        self.due_to_dispatch(index, tick) && self.dispatch_wait_reason(index, tick, owner).is_none()
    }

    fn due_to_dispatch(&self, index: usize, tick: u64) -> bool {
        tick >= self.movements[index].due_tick
            && matches!(
                self.progress[index].status,
                MovementStatus::Scheduled | MovementStatus::Waiting
            )
    }

    fn dispatch_wait_reason(&self, index: usize, tick: u64, owner: Owner) -> Option<&'static str> {
        let movement = &self.movements[index];
        let previous = self.movements[..index]
            .iter()
            .rposition(|earlier| earlier.locomotive == movement.locomotive);
        let wait = if let Some(previous) = previous {
            match self.progress[previous].arrived_tick {
                None => Some("Previous movement still running"),
                Some(arrival) if tick - arrival < movement.dwell_ticks => Some("Scheduled dwell"),
                Some(_) => None,
            }
        } else {
            None
        };
        wait.or(match owner {
            Owner::Automation => None,
            Owner::Manual => Some("Train has a manual cab"),
            Owner::Suspended => Some("Cab disconnected. Recover the train before proceeding"),
        })
    }

    pub(super) fn dispatched(&mut self, index: usize, tick: u64, result: ShuntingResult) {
        if result == ShuntingResult::Granted {
            let progress = &mut self.progress[index];
            progress.departed_tick = Some(tick);
            progress.status = MovementStatus::Running;
        } else {
            self.wait(index, wait_reason(result));
        }
    }

    pub(super) fn wait(&mut self, index: usize, reason: &'static str) {
        let progress = &mut self.progress[index];
        progress.status = MovementStatus::Waiting;
        progress.wait_reason = Some(reason);
    }

    pub(super) fn complete(&self) -> bool {
        self.progress
            .iter()
            .all(|progress| progress.status == MovementStatus::Completed)
    }
}

fn wait_reason(result: ShuntingResult) -> &'static str {
    match result {
        ShuntingResult::RouteConflict => "Route conflict",
        ShuntingResult::BlockOccupied => "Block occupied",
        ShuntingResult::LocomotiveBusy => "Train still moving under another authority",
        ShuntingResult::DetectorHeld => "Detector feedback required",
        ShuntingResult::RecoveryRequired => "Recovery required",
        ShuntingResult::EmergencyStopActive => "Emergency stop active",
        ShuntingResult::SignalHeld => "Signal at danger",
        ShuntingResult::PointProofHeld => "Points unproved",
        ShuntingResult::WrongOrigin => "Train not at booked origin",
        ShuntingResult::WrongDirection => "Train not facing the route",
        ShuntingResult::DestinationTooShort => "Train will not fit the destination",
        ShuntingResult::UnknownLocomotive => "Unknown train",
        ShuntingResult::UnknownRoute => "Unknown route",
        ShuntingResult::Granted | ShuntingResult::Reversed => "Awaiting route grant",
    }
}
