//! Operator-directed R13 goods work. Orders change the booking or consist at rest.
//! Only a cab with the active throttle lease may move the shunter.

use serde::{Deserialize, Serialize};

use super::{
    BlockEnd, HandoverEvent, LiveStatus, MaryportLive, Movement, MovementKind, OperatingSessionInput,
    Outcome, Owner, SHUNTER, ShuntingResult,
};

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum GoodsAction {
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
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct GoodsDesk {
    pub next: Option<GoodsAction>,
    pub can_take: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum GoodsMode {
    Booked,
    Manual,
    ReturnRequested,
}

impl GoodsMode {
    // Start and RequestReturn change the desk without a railway event.
    pub(super) fn orders_without_steps(self) -> usize {
        match self {
            Self::Booked => 0,
            Self::Manual => 1,
            Self::ReturnRequested => 2,
        }
    }

    pub(super) fn manual_throttle(self, id: &str) -> bool {
        self != Self::Booked && id == SHUNTER
    }

    pub(super) fn awaits_order(self, movement: &Movement) -> bool {
        self.manual_throttle(movement.locomotive)
            && !(self == Self::ReturnRequested && movement.kind == MovementKind::PickupWithdrawal)
    }
}

impl MaryportLive<'_, '_> {
    pub(super) fn goods_desk(&self) -> Option<GoodsDesk> {
        if self.goods_mode == GoodsMode::Booked {
            return (self.xo3_available() && !self.session_recovery).then_some(GoodsDesk {
                next: Some(GoodsAction::Start),
                can_take: false,
            });
        }
        Some(GoodsDesk {
            next: self.next_goods_order(),
            can_take: self.can_take_goods(SHUNTER),
        })
    }

    pub(super) fn can_take_goods(&self, id: &str) -> bool {
        let state = self.state();
        let lease = &state.leases[SHUNTER];
        self.goods_mode.manual_throttle(id)
            && state.emergency_stop.is_none()
            && !state.recovery_required
            && lease.owner == Owner::Automation
            && self.train(SHUNTER).active_route.is_some()
            && lease.speed_limit_mm_per_tick.is_some_and(|limit| limit > 0)
    }

    pub(super) fn goods_control_refusal(&self, event: &HandoverEvent) -> Option<Outcome> {
        if self.goods_mode == GoodsMode::Booked {
            return None;
        }
        match event {
            HandoverEvent::Acquire { locomotive, .. } if locomotive != SHUNTER => {
                Some(Outcome::NoAuthority)
            }
            HandoverEvent::Release { locomotive, .. }
                if locomotive == SHUNTER && self.train(SHUNTER).speed_mm_per_tick != 0 =>
            {
                Some(Outcome::Unreconciled)
            }
            _ => None,
        }
    }

    // Recompute at the writer. The displayed order is never itself proof.
    fn next_goods_order(&self) -> Option<GoodsAction> {
        let state = self.state();
        let train = self.train(SHUNTER);
        let lease = &state.leases[SHUNTER];
        if self.status != LiveStatus::Running
            || self.goods_mode != GoodsMode::Manual
            || state.emergency_stop.is_some()
            || state.recovery_required
            || lease.owner != Owner::Automation
            || lease.requested_speed_mm_per_tick != 0
            || train.speed_mm_per_tick != 0
        {
            return None;
        }
        let table = self.operating_timetable.as_ref()?;
        let (index, movement) = table.next_booked(SHUNTER)?;
        if table.running(index) {
            return self.at_pickup_contact().then_some(GoodsAction::Couple);
        }
        if !table.ready_for_request(index, state.railway.tick, lease.owner) {
            return None;
        }
        match movement.kind {
            MovementKind::Propel if train.facing != BlockEnd::B => Some(GoodsAction::FaceSiding),
            MovementKind::Propel => Some(GoodsAction::SetOut),
            MovementKind::SetOutWithdrawal if !self.wagon_parked_in_siding() => {
                Some(GoodsAction::Uncouple)
            }
            MovementKind::SetOutWithdrawal if train.facing != BlockEnd::B => {
                Some(GoodsAction::FaceHeadshunt)
            }
            MovementKind::SetOutWithdrawal => Some(GoodsAction::Withdraw),
            MovementKind::Pickup if train.facing != BlockEnd::A => Some(GoodsAction::FaceWagon),
            MovementKind::Pickup => Some(GoodsAction::Collect),
            MovementKind::PickupWithdrawal => Some(GoodsAction::RequestReturn),
            MovementKind::Running => None,
        }
    }

    pub(super) fn goods_order(&mut self, operation: GoodsAction) -> Outcome {
        if self.goods_desk().and_then(|desk| desk.next) != Some(operation) {
            return Outcome::NoAuthority;
        }
        let input = OperatingSessionInput::ManualGoods { operation };
        if operation == GoodsAction::Start {
            self.goods_mode = GoodsMode::Manual;
            self.start_operating(input);
            return Outcome::Applied;
        }
        let (index, movement) = self
            .operating_timetable
            .as_ref()
            .and_then(|table| table.next_booked(SHUNTER))
            .expect("an offered order has a current goods booking");
        let tick = self.state().railway.tick;
        self.operating_inputs.push(input);
        let locomotive = SHUNTER.to_owned();
        match operation {
            GoodsAction::Start => unreachable!(),
            GoodsAction::FaceSiding | GoodsAction::FaceHeadshunt | GoodsAction::FaceWagon => {
                let step = self.record(HandoverEvent::Reverse { locomotive });
                if step.route_decisions[0].result != ShuntingResult::Reversed {
                    return Outcome::Unreconciled;
                }
            }
            GoodsAction::Uncouple => {
                let step = self.record(HandoverEvent::UncoupleWagon { locomotive });
                return step.outcome.expect("uncoupling has an outcome");
            }
            GoodsAction::SetOut | GoodsAction::Withdraw | GoodsAction::Collect => {
                let result = self.dispatch_operating_move(&movement);
                if result != Ok(ShuntingResult::Granted) {
                    return Outcome::Unreconciled;
                }
                self.operating_timetable.as_mut().unwrap().dispatched(
                    index,
                    tick,
                    ShuntingResult::Granted,
                );
            }
            GoodsAction::Couple => {
                let step = self.record(HandoverEvent::CoupleWagon { locomotive });
                if step.outcome != Some(Outcome::Applied) {
                    return Outcome::Unreconciled;
                }
                self.operating_timetable
                    .as_mut()
                    .unwrap()
                    .complete_move(index, tick);
            }
            GoodsAction::RequestReturn => {
                // Sample the two virtual brake observations only after the
                // order. The interlocking reverses under lock on fresh proof.
                self.goods_mode = GoodsMode::ReturnRequested;
            }
        }
        Outcome::Applied
    }
}
