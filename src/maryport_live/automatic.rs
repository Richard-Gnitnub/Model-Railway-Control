//! Two fixed-direction passenger sets share one platform. Neither changes ends.
//! Keep the older turnback timetable and its journals on their original pilot.

use super::{
    BlockEnd, CabRequest, HandoverEvent, HandoverScenario, OperatingSessionInput, PASSENGER,
    PASSENGER_DOWN, RosterEntry, ShuntingLocomotive,
};

pub(super) const DOWN: &str = crate::maryport_schedule::DOWN_TRAIN;

pub(super) fn configure(scenario: &mut HandoverScenario) {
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
