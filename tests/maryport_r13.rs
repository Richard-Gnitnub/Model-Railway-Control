use model_railway_control::shunting::{
    BlockEnd, ShuntingResult, ShuntingScenario, replay_shunting, simulate_shunting,
};

fn plan() -> ShuntingScenario {
    serde_json::from_str(include_str!("fixtures/maryport-r13.json")).unwrap()
}

#[test]
fn xo3_faces_the_up_east_and_deep_siding_on_r13() {
    // Maryport R13, Workington end. Neither pair of turnout exits joins directly.
    let scenario = plan();
    for (id, toe, through, end, lead) in [
        (
            "xo3-main",
            "up-east",
            "up-xo1-xo3",
            BlockEnd::B,
            BlockEnd::A,
        ),
        (
            "xo3-yard",
            "goods-siding",
            "headshunt",
            BlockEnd::A,
            BlockEnd::B,
        ),
    ] {
        let point = scenario
            .shunting
            .points
            .iter()
            .find(|p| p.id == id)
            .unwrap();
        assert_eq!(point.approach.block, toe);
        assert_eq!(point.approach.end, BlockEnd::B);
        assert_eq!(point.normal.block, through);
        assert_eq!(point.normal.end, end);
        assert_eq!(point.reverse.block, "xo3-lead");
        assert_eq!(point.reverse.end, lead);
        let mut damaged = scenario.clone();
        let point = damaged
            .shunting
            .points
            .iter_mut()
            .find(|p| p.id == id)
            .unwrap();
        std::mem::swap(&mut point.approach, &mut point.normal);
        assert!(simulate_shunting(damaged).is_err());
    }
    let mut shortcut = scenario.clone();
    let route = shortcut
        .shunting
        .routes
        .iter_mut()
        .find(|r| r.id == "up-to-siding")
        .unwrap();
    route.blocks[2] = "headshunt".to_owned();
    assert!(simulate_shunting(shortcut).is_err());

    let report = simulate_shunting(scenario).unwrap();
    assert_eq!(report, replay_shunting(&report).unwrap());
    let opening = &report.steps[1];
    assert_eq!(opening.decisions[0].result, ShuntingResult::Granted);
    assert_eq!(opening.decisions[1].result, ShuntingResult::RouteConflict);
    let arrival = &report.steps[27].state.locomotives[0];
    assert_eq!(arrival.block, "goods-siding");
    assert_eq!(arrival.speed_mm_per_tick, 0);
    assert_eq!(arrival.facing, BlockEnd::A);
    assert_eq!(
        report.steps[28].decisions[0].result,
        ShuntingResult::Reversed
    );
    let end = &report.steps.last().unwrap().state;
    assert_eq!(end.locomotives[0].block, "headshunt");
    assert_eq!(end.locomotives[1].block, "down-platform");
    assert!(end.locks.is_empty());
}
