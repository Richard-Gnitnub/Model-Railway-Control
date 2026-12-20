//! Two fixed-direction passenger sets share one platform. Neither changes ends.
//! Keep the older turnback timetable and its journals on their original pilot.

use super::{
    BlockEnd, CabRequest, HandoverEvent, HandoverScenario, MaryportLive, Movement,
    OperatingSessionInput, Owner, PASSENGER, PASSENGER_DOWN, PlanSource, RosterEntry,
    ShuntingLocomotive, ShuntingResult, ShuntingRoute, request,
};

use crate::handover::RunningHead;
use crate::maryport_schedule::TimetableEdition;
use crate::shunting::ServiceMotion;

pub(crate) mod xo3_observation;

const APPROACH: &str = "down-approach";
pub(super) const DOWN: &str = crate::maryport_schedule::DOWN_TRAIN;

pub(super) fn edition(source: Option<PlanSource<'_>>) -> Option<TimetableEdition> {
    match source {
        None => Some(TimetableEdition::FiveMinute),
        Some(PlanSource::Replay(_, edition)) => edition,
        #[cfg(test)]
        Some(_) => None,
    }
}

pub(super) fn configure(
    scenario: &mut HandoverScenario,
    source: Option<PlanSource<'_>>,
) -> Result<(), String> {
    let up = scenario
        .locomotives
        .iter()
        .find(|train| train.id == PASSENGER)
        .expect("validated R13 passenger");
    scenario.locomotives.push(ShuntingLocomotive {
        id: DOWN.into(),
        start_block: "down-north".into(),
        start_facing: BlockEnd::B,
        ..up.clone()
    });
    scenario.roster.push(RosterEntry {
        locomotive: DOWN.into(),
        address: "S5".into(),
    });
    // Bind proof, approach braking and signal replacement to the actual set.
    for signal in &mut scenario.route_signals {
        if matches!(
            signal.route.as_str(),
            PASSENGER_DOWN | "down-from-platform" | "down-through"
        ) {
            signal.locomotive = DOWN.into();
        }
    }

    // Reconstruct the previous two-aspect timetable for replay only.
    // Never import routes, distances or aspect choices from the journal.
    if let Some(PlanSource::Replay(saved, None)) = source
        && saved.route_signals.iter().all(|s| s.running.is_none())
    {
        return Ok(());
    }
    study_d(scenario)?;
    // Regenerate the historical plan from known settings. Replay still
    // compares every recorded state, including the configuration itself.
    if let Some(PlanSource::Replay(saved, None)) = source
        && !has_service_motion(saved)
    {
        return Ok(());
    }
    #[cfg(test)]
    if matches!(source, Some(PlanSource::StudyD)) {
        return Ok(());
    }
    #[cfg(test)]
    if matches!(source, Some(PlanSource::BrakingOnly)) {
        scenario.handover.routes.retain(|r| r.id != APPROACH);
        for s in &mut scenario.route_signals {
            if s.running.is_some() {
                s.running = Some(RunningHead::Starter);
            }
        }
        return Ok(());
    }
    configure_stops(scenario);
    Ok(())
}

pub(super) fn has_service_motion(scenario: &HandoverScenario) -> bool {
    scenario.route_signals.iter().any(|s| s.service.is_some())
}

fn configure_stops(scenario: &mut HandoverScenario) {
    const MARGIN: u32 = 135;
    for signal in &mut scenario.route_signals {
        let mut inset = 0;
        match signal.id.as_str() {
            "platform-up" | "ms47" => {
                // The existing berth ends are the car stop markers. Both
                // adjoining lengths are plain track before the first points.
                let up = signal.id == "platform-up";
                signal.approach_block = signal.protected_block.clone();
                signal.protected_block = if up { "down-t1-xo1" } else { "down-t2-xo2" }.into();
                signal.post_distance_mm = Some(MARGIN);
                // The Down North staging block has only 128 mm to spare.
                inset = if up { MARGIN } else { 100 };
            }
            "down-lift-out" => {
                if let Some(RunningHead::Approach {
                    stop_distance_mm, ..
                }) = &mut signal.running
                {
                    *stop_distance_mm = 3_200 - MARGIN;
                }
            }
            "workington-shunt" | "goods-exit" | "goods-entry" => {
                signal.braking_mm_per_tick_squared = 45;
                signal.service = Some(ServiceMotion::new(35, 0));
                continue;
            }
            "ms14" | "ms48" | "up-lift-out" => {}
            _ => continue,
        }
        signal.braking_mm_per_tick_squared = 69;
        signal.service = Some(ServiceMotion::new(60, inset));
    }
}

fn study_d(scenario: &mut HandoverScenario) -> Result<(), String> {
    use RunningHead::{Approach, Entry, Starter, Three};

    // The independent route owns Down East including the overlap to XO1.
    // 3,000 mm contains the 1,174 mm set and leaves 200 mm to the post.
    scenario.handover.routes.push(ShuntingRoute {
        id: APPROACH.into(),
        blocks: ["down-north", "down-ne-liftout", "down-east"]
            .map(String::from)
            .into(),
    });
    let three = |next: &str, feather| Three {
        next: next.into(),
        feather,
    };
    for signal in &mut scenario.route_signals {
        signal.running = Some(match signal.id.as_str() {
            "down-lift-out" => Approach {
                home: "ms48".into(),
                prefix: APPROACH.into(),
                stop_distance_mm: 3_000,
            },
            "up-lift-out" => Entry {
                home: "ms14".into(),
            },
            "ms48" | "ms14" => {
                let route = scenario
                    .handover
                    .routes
                    .iter()
                    .find(|r| r.id == signal.route)
                    .ok_or("Missing junction route")?;
                match (signal.id.as_str(), route.blocks.last().map(String::as_str)) {
                    ("ms48", Some("down-platform")) => three("ms47", false),
                    ("ms14", Some("down-platform")) => three("platform-up", true),
                    ("ms48", Some("down-west")) => three("down-circuit", true),
                    ("ms14", Some("up-west")) => three("ms18", false),
                    _ => return Err("Unknown junction route".into()),
                }
            }
            "ms18" => three("up-lift-out", false),
            "down-circuit" => three("down-lift-out", false),
            "ms47" | "platform-up" => Starter,
            _ => continue,
        });
    }
    Ok(())
}

impl MaryportLive<'_, '_> {
    fn book_running(&mut self, locomotive: &str, route: &str) -> ShuntingResult {
        self.record(HandoverEvent::ReserveRoutes {
            requests: vec![request(locomotive, route)],
        })
        .route_decisions[0]
            .result
    }

    pub(super) fn dispatch_automatic(&mut self, movement: &Movement) -> ShuntingResult {
        let result = self.book_running(movement.locomotive, movement.route);
        if movement.route == PASSENGER_DOWN
            && matches!(
                result,
                ShuntingResult::RouteConflict | ShuntingResult::BlockOccupied
            )
            && self
                .scenario
                .handover
                .routes
                .iter()
                .any(|r| r.id == APPROACH)
        {
            return self.book_running(DOWN, APPROACH);
        }
        result
    }

    pub(super) fn extend_down_approach(&mut self, movement: &Movement, owner: Owner) {
        if movement.route == PASSENGER_DOWN
            && owner == Owner::Automation
            && self.train(DOWN).active_route.as_deref() == Some(APPROACH)
        {
            self.book_running(DOWN, PASSENGER_DOWN);
        }
    }
}

pub(super) fn valid_command(request: &CabRequest) -> bool {
    matches!(
        request,
        CabRequest::Start { .. }
            | CabRequest::EmergencyStop { .. }
            | CabRequest::ResetEmergencyStop { .. }
            | CabRequest::Reset { .. }
    )
}

pub(super) fn valid_input(input: &OperatingSessionInput) -> bool {
    matches!(
        input,
        OperatingSessionInput::Start
            | OperatingSessionInput::Tick
            | OperatingSessionInput::Control {
                event: HandoverEvent::EmergencyStop {} | HandoverEvent::ResetEmergencyStop { .. }
            }
    )
}

#[cfg(test)]
mod tests;
