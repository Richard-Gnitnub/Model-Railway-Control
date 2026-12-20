//! Two fixed-direction passenger sets share one platform. Neither changes ends.
//! Keep the older turnback timetable and its journals on their original pilot.

use super::{
    BlockEnd, CabRequest, HandoverEvent, HandoverScenario, MaryportLive, Movement,
    OperatingSessionInput, Owner, PASSENGER, PASSENGER_DOWN, PlanSource, RosterEntry,
    ShuntingLocomotive, ShuntingResult, ShuntingRoute, request,
};

use crate::handover::RunningHead;

const APPROACH: &str = "down-approach";
pub(super) const DOWN: &str = crate::maryport_schedule::DOWN_TRAIN;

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
    if let Some(PlanSource::Replay(saved)) = source
        && saved.route_signals.iter().all(|s| s.running.is_none())
    {
        return Ok(());
    }
    study_d(scenario)?;
    #[cfg(test)]
    if matches!(source, Some(PlanSource::BrakingOnly)) {
        scenario.handover.routes.retain(|r| r.id != APPROACH);
        for s in &mut scenario.route_signals {
            if s.running.is_some() {
                s.running = Some(RunningHead::Starter);
            }
        }
    }
    Ok(())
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
