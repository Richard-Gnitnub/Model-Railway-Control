//! Stop under the approach locks or extend them without resetting the train.

use super::{ActiveMovement, RouteRequest, ShuntingResult, Simulation};
use crate::route_locking;

impl<'a> Simulation<'a> {
    fn signalled_movement(&mut self, locomotive: &str) -> &mut ActiveMovement<'a> {
        let index = self.train_index(locomotive).expect("reserved train");
        let movement = self.trains[index]
            .movement
            .as_mut()
            .expect("reserved route");
        debug_assert!(movement.signal_braking.is_some());
        movement
    }

    /// The interlocking has proved a stopping berth inside the final block.
    pub(crate) fn set_approach_stop(&mut self, locomotive: &str, stop_mm: u64) {
        let movement = self.signalled_movement(locomotive);
        debug_assert!(stop_mm < movement.route.length_mm());
        movement.service_stop_mm = Some(stop_mm);
    }

    pub(crate) fn brake_at_destination(&mut self, locomotive: &str) {
        let movement = self.signalled_movement(locomotive);
        if movement.service_stop_mm.is_none() {
            movement.service_stop_mm = Some(movement.route.length_mm());
        }
    }

    /// Extend a signalled, plain-line approach. The caller has checked the
    /// signal and control holds for the complete route. All old blocks stay
    /// locked even while the rear of the train is still crossing them.
    pub(crate) fn extend_approach(
        &mut self,
        request: &RouteRequest,
        prefix: &str,
    ) -> Result<(), ShuntingResult> {
        let id = request.locomotive.as_str();
        let index = self.train_index(id)?;
        let route = self
            .layout
            .routes
            .get(request.route.as_str())
            .ok_or(ShuntingResult::UnknownRoute)?;
        let train = &self.trains[index];
        let active = train.movement.as_ref().ok_or(ShuntingResult::WrongOrigin)?;
        let approach = active.route;
        // The planner lists blocks in train order before any point locks.
        // Each pair has exactly one connection, so a matching sequence of
        // plain joins also proves the facing and the distance coordinates.
        if approach.id != prefix
            || !approach.points.is_empty()
            || approach.segments.len() >= route.segments.len()
        {
            return Err(ShuntingResult::WrongOrigin);
        }
        let added = route
            .resources
            .strip_prefix(approach.resources.as_slice())
            .ok_or(ShuntingResult::WrongOrigin)?;
        let observed = self.control_observation(id).expect("known train");
        if !observed.route_locked || !observed.position_reconciled {
            return Err(ShuntingResult::RouteConflict);
        }
        if observed.train_separated || observed.restricted_pickup || observed.profiled_motion {
            return Err(ShuntingResult::LocomotiveBusy);
        }
        let Some(stop) = active.service_stop_mm else {
            return Err(ShuntingResult::SignalHeld);
        };
        let speed = active.speed_limit_mm_per_tick;
        if stop >= approach.length_mm()
            || active.station.position_mm > stop
            || active.signal_braking.is_none()
            || train.speed_mm_per_tick > speed
            || observed.requested_speed_mm_per_tick > speed
            || route
                .segments
                .iter()
                .any(|section| section.block.speed_limit_mm_per_tick < speed)
        {
            return Err(ShuntingResult::SignalHeld);
        }

        let destination = route.segments.last().expect("validated route");
        if train.length_mm >= destination.block.length_mm {
            return Err(ShuntingResult::DestinationTooShort);
        }
        if route_locking::conflicts(&self.locks, added) {
            return Err(ShuntingResult::RouteConflict);
        }
        if route.segments.iter().any(|section| {
            let block = &section.block.id;
            self.wagon
                .as_ref()
                .is_some_and(|wagon| wagon.parks_in(block))
                || self
                    .trains
                    .iter()
                    .any(|other| other.config.id != id && other.occupies(block))
        }) {
            return Err(ShuntingResult::BlockOccupied);
        }

        // No mutation before this point. Retag the original locks and take
        // the additional blocks and points in the same writer transition.
        self.lock_route(route, id);
        let active = self.signalled_movement(id);
        active.route = route;
        active.service_stop_mm = None;
        Ok(())
    }
}

#[cfg(test)]
mod tests;
