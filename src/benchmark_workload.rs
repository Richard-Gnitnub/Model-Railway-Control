//! Fixed timetable workloads for the B10 scalability benchmark.

use crate::{
    Block, SCHEMA_VERSION,
    shunting::{
        BlockEnd, ShuntingLocomotive, ShuntingPoint, ShuntingRoute, ShuntingTrack, TrackEndpoint,
    },
    timetable::{Timetable, TimetableEvent, TimetableMovement, TimetableScenario},
};

const TICKS: usize = 21;
const TRAINS_PER_STATION: usize = 2;
const BLOCK_SPEED_LIMIT_MM_PER_TICK: u32 = 500;
const BLOCK_NAMES: [&str; 6] = ["west-a", "west-b", "main", "east-a", "east-b", "link"];

struct TrainProfile {
    length_mm: u32,
    cruise_mm_per_tick: u32,
}

struct StationProfile {
    block_lengths_mm: [u32; BLOCK_NAMES.len()],
    trains: [TrainProfile; TRAINS_PER_STATION],
    onward_departure_tick: u64,
}

const STATION_PROFILES: [StationProfile; 4] = [
    StationProfile {
        block_lengths_mm: [800, 900, 1200, 950, 900, 700],
        trains: [train_profile(320, 450), train_profile(360, 400)],
        onward_departure_tick: 4,
    },
    StationProfile {
        block_lengths_mm: [750, 850, 1050, 800, 900, 1000],
        trains: [train_profile(290, 400), train_profile(400, 350)],
        onward_departure_tick: 5,
    },
    StationProfile {
        block_lengths_mm: [950, 900, 1350, 1100, 950, 750],
        trains: [train_profile(420, 450), train_profile(310, 350)],
        onward_departure_tick: 7,
    },
    StationProfile {
        block_lengths_mm: [850, 1000, 900, 850, 1000, 1100],
        trains: [train_profile(300, 330), train_profile(410, 300)],
        onward_departure_tick: 9,
    },
];

const fn train_profile(length_mm: u32, cruise_mm_per_tick: u32) -> TrainProfile {
    TrainProfile {
        length_mm,
        cruise_mm_per_tick,
    }
}

/// Generate a connected station ring for the 2–64 train benchmark series.
///
/// Each station has two local movements due at tick 1 that share both throats.
/// The first train then joins the ring towards the next station's second arrival
/// block. Four station profiles vary lengths, speeds and onward departure ticks.
/// The timetable row order and 21 tick events are fixed without random inputs.
pub fn scenario(train_count: usize) -> Result<TimetableScenario, String> {
    if !matches!(train_count, 2 | 4 | 8 | 16 | 32 | 64) {
        return Err("Timetable workload requires 2, 4, 8, 16, 32 or 64 trains".to_owned());
    }

    let station_count = train_count / TRAINS_PER_STATION;
    let mut scenario = TimetableScenario {
        schema_version: SCHEMA_VERSION,
        track: ShuntingTrack {
            blocks: Vec::with_capacity(station_count * BLOCK_NAMES.len()),
            points: Vec::with_capacity(station_count * 4),
            joins: Vec::new(),
            routes: Vec::with_capacity(station_count * 3),
        },
        locomotives: Vec::with_capacity(train_count),
        timetable: Timetable {
            movements: Vec::with_capacity(station_count * 3),
        },
        events: vec![TimetableEvent::Tick {}; TICKS],
    };

    for index in 0..station_count {
        add_station(&mut scenario, index, station_count);
    }
    Ok(scenario)
}

fn station_name(index: usize) -> String {
    format!("station-{:02}", index + 1)
}

fn add_station(scenario: &mut TimetableScenario, index: usize, station_count: usize) {
    use BlockEnd::{A, B};

    let station = station_name(index);
    let previous = station_name((index + station_count - 1) % station_count);
    let next = station_name((index + 1) % station_count);
    let profile = &STATION_PROFILES[index % STATION_PROFILES.len()];
    let [west_a, west_b, main, east_a, east_b, link] =
        BLOCK_NAMES.map(|name| format!("{station}-{name}"));

    for (id, length_mm) in [&west_a, &west_b, &main, &east_a, &east_b, &link]
        .into_iter()
        .zip(profile.block_lengths_mm)
    {
        scenario.track.blocks.push(Block {
            id: id.clone(),
            length_mm,
            speed_limit_mm_per_tick: BLOCK_SPEED_LIMIT_MM_PER_TICK,
        });
    }

    let point = |name, approach, normal, reverse| ShuntingPoint {
        id: format!("{station}-{name}"),
        approach,
        normal,
        reverse,
    };
    scenario.track.points.extend([
        point(
            "arrival",
            endpoint(&format!("{previous}-link"), B),
            endpoint(&west_a, A),
            endpoint(&west_b, A),
        ),
        point(
            "west-throat",
            endpoint(&main, A),
            endpoint(&west_a, B),
            endpoint(&west_b, B),
        ),
        point(
            "east-throat",
            endpoint(&main, B),
            endpoint(&east_a, A),
            endpoint(&east_b, A),
        ),
        point(
            "departure",
            endpoint(&link, A),
            endpoint(&east_a, B),
            endpoint(&east_b, B),
        ),
    ]);

    for ((lane, origin, destination), train) in
        [("a", west_a, east_a.clone()), ("b", west_b, east_b)]
            .into_iter()
            .zip(&profile.trains)
    {
        let locomotive = train_name(index, lane);
        let route = format!("{station}-platform-{lane}");
        scenario.locomotives.push(ShuntingLocomotive {
            id: locomotive.clone(),
            start_block: origin.clone(),
            start_facing: B,
            length_mm: train.length_mm,
            cruise_speed_mm_per_tick: train.cruise_mm_per_tick,
            motion_profile: None,
            traction_profile: None,
        });
        scenario.track.routes.push(ShuntingRoute {
            id: route.clone(),
            blocks: vec![origin, main.clone(), destination],
        });
        scenario.timetable.movements.push(TimetableMovement {
            id: format!("{locomotive}-platform"),
            locomotive,
            route,
            departure_tick: 1,
        });
    }

    let locomotive = train_name(index, "a");
    let route = format!("{station}-onward");
    scenario.track.routes.push(ShuntingRoute {
        id: route.clone(),
        blocks: vec![east_a, link, format!("{next}-west-b")],
    });
    scenario.timetable.movements.push(TimetableMovement {
        id: format!("{locomotive}-onward"),
        locomotive,
        route,
        departure_tick: profile.onward_departure_tick,
    });
}

fn train_name(index: usize, lane: &str) -> String {
    format!("train-{:02}-{lane}", index + 1)
}

fn endpoint(block: &str, end: BlockEnd) -> TrackEndpoint {
    TrackEndpoint {
        block: block.to_owned(),
        end,
    }
}
