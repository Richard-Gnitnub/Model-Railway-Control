//! Resolution of directed routes through oriented points and fixed joins.

use std::collections::{BTreeMap, BTreeSet};

use super::{BlockEnd, ShuntingJoin, ShuntingPoint, ShuntingRoute, ShuntingTrack, TrackEndpoint};
use crate::{Block, passing_loop::PointPosition};

pub(super) struct Layout<'a> {
    pub blocks: BTreeMap<&'a str, &'a Block>,
    pub routes: BTreeMap<&'a str, PlannedRoute<'a>>,
}

pub(super) struct PlannedRoute<'a> {
    pub id: &'a str,
    pub segments: Vec<RouteSegment<'a>>,
    pub points: Vec<PlannedPoint<'a>>,
    pub resources: Vec<String>,
}

pub(super) struct PlannedPoint<'a> {
    pub id: &'a str,
    pub position: PointPosition,
    pub entrance_mm: u64,
}

impl<'a> PlannedRoute<'a> {
    pub fn length_mm(&self) -> u64 {
        self.segments.last().expect("validated route").end_mm
    }

    pub fn entrance_to(&self, approach: &str, protected: &str) -> Option<u64> {
        self.segments.windows(2).find_map(|pair| {
            (pair[0].block.id == approach && pair[1].block.id == protected)
                .then_some(pair[1].start_mm)
        })
    }

    pub fn locate_head(&self, progress_mm: u64) -> &RouteSegment<'a> {
        // At an exact crossing the head is still reported in the block it is leaving.
        let index = self
            .segments
            .partition_point(|segment| segment.end_mm < progress_mm);
        &self.segments[index]
    }
}

pub(super) struct RouteSegment<'a> {
    pub block: &'a Block,
    pub facing: BlockEnd,
    pub start_mm: u64,
    pub end_mm: u64,
}

impl<'a> Layout<'a> {
    pub fn new(track: &'a ShuntingTrack) -> Result<Self, String> {
        let mut blocks = BTreeMap::new();
        for block in &track.blocks {
            if block.id.trim().is_empty() || blocks.insert(block.id.as_str(), block).is_some() {
                return Err(format!("blank or duplicate block ID: {:?}", block.id));
            }
            if block.length_mm == 0 || block.speed_limit_mm_per_tick == 0 {
                return Err(format!(
                    "block {} needs a positive length and speed limit",
                    block.id
                ));
            }
        }

        validate_connections(track, &blocks)?;
        let mut routes = BTreeMap::new();
        for route in &track.routes {
            if route.id.trim().is_empty() || routes.contains_key(route.id.as_str()) {
                return Err(format!("blank or duplicate route ID: {:?}", route.id));
            }
            routes.insert(route.id.as_str(), plan_route(route, &blocks, track)?);
        }
        if routes.is_empty() {
            return Err("shunting track must contain at least one route".to_owned());
        }

        Ok(Self { blocks, routes })
    }
}

fn validate_connections(
    track: &ShuntingTrack,
    blocks: &BTreeMap<&str, &Block>,
) -> Result<(), String> {
    let mut point_ids = BTreeSet::new();
    let mut assigned_ends = BTreeSet::new();
    for point in &track.points {
        if point.id.trim().is_empty() || !point_ids.insert(point.id.as_str()) {
            return Err(format!("blank or duplicate point ID: {:?}", point.id));
        }
        let ends = [&point.approach, &point.normal, &point.reverse];
        let block_ids: BTreeSet<_> = ends.iter().map(|end| end.block.as_str()).collect();
        if block_ids.len() != ends.len() || block_ids.iter().any(|id| !blocks.contains_key(id)) {
            return Err(format!(
                "point {} must connect three distinct known blocks",
                point.id
            ));
        }
        for endpoint in ends {
            if !assigned_ends.insert((endpoint.block.as_str(), endpoint.end)) {
                return Err(format!(
                    "block {} end {:?} is assigned to more than one point",
                    endpoint.block, endpoint.end
                ));
            }
        }
    }
    for join in &track.joins {
        let [first, second] = &join.ends;
        if first.block == second.block
            || join
                .ends
                .iter()
                .any(|end| !blocks.contains_key(end.block.as_str()))
        {
            return Err("a plain join must connect two distinct known blocks".to_owned());
        }
        for endpoint in &join.ends {
            if !assigned_ends.insert((endpoint.block.as_str(), endpoint.end)) {
                return Err(format!(
                    "plain join reuses block {} end {:?}",
                    endpoint.block, endpoint.end
                ));
            }
        }
    }
    Ok(())
}

fn plan_route<'a>(
    route: &'a ShuntingRoute,
    layout_blocks: &BTreeMap<&'a str, &'a Block>,
    track: &'a ShuntingTrack,
) -> Result<PlannedRoute<'a>, String> {
    let id = route.id.as_str();
    if route.blocks.len() < 2 {
        return Err(format!("route {id} must traverse at least two blocks"));
    }
    let mut visited_blocks = BTreeSet::new();
    let mut blocks = Vec::with_capacity(route.blocks.len());
    for block_id in &route.blocks {
        if !visited_blocks.insert(block_id.as_str()) {
            return Err(format!("route {id} repeats block {block_id}"));
        }
        let block = layout_blocks
            .get(block_id.as_str())
            .ok_or_else(|| format!("route {id} references unknown block {block_id}"))?;
        blocks.push(*block);
    }

    let mut exit_ends = Vec::with_capacity(blocks.len());
    let mut point_positions = Vec::new();
    let mut visited_points = BTreeSet::new();
    let mut required_exit = None;
    for (index, pair) in blocks.windows(2).enumerate() {
        let from = &pair[0].id;
        let to = &pair[1].id;
        let mut matches = track
            .points
            .iter()
            .filter_map(|point| point_connection(point, from, to))
            .chain(
                track
                    .joins
                    .iter()
                    .filter_map(|join| plain_connection(join, from, to)),
            );
        let connection_error = || {
            let alternatives = if track.joins.is_empty() {
                "point connection"
            } else {
                "point connection or plain join"
            };
            format!("route {id}: {from} to {to} must match exactly one {alternatives}")
        };
        let connection = matches.next().ok_or_else(connection_error)?;
        if matches.next().is_some() {
            return Err(connection_error());
        }
        if let Some((point, position)) = connection.point {
            if !visited_points.insert(point) {
                return Err(format!("route {id} repeats point {point}"));
            }
            point_positions.push((point, position, index));
        }
        if required_exit.is_some_and(|exit| connection.exit != exit) {
            return Err(format!("route {id} reverses implicitly in block {from}"));
        }
        exit_ends.push(connection.exit);
        required_exit = Some(connection.entry.opposite());
    }
    exit_ends.push(required_exit.expect("validated route has a connection"));

    let mut segments = Vec::with_capacity(blocks.len());
    let mut start_mm = 0_u64;
    for (block, facing) in blocks.into_iter().zip(exit_ends) {
        let end_mm = start_mm
            .checked_add(u64::from(block.length_mm))
            .ok_or_else(|| format!("route {id} length exceeds u64"))?;
        segments.push(RouteSegment {
            block,
            facing,
            start_mm,
            end_mm,
        });
        start_mm = end_mm;
    }
    let points: Vec<_> = point_positions
        .into_iter()
        .map(|(id, position, index)| PlannedPoint {
            id,
            position,
            entrance_mm: segments[index].end_mm,
        })
        .collect();
    let resources = segments
        .iter()
        .map(|segment| format!("block:{}", segment.block.id))
        .chain(points.iter().map(|point| format!("point:{}", point.id)))
        .collect();

    Ok(PlannedRoute {
        id,
        segments,
        points,
        resources,
    })
}

struct Connection<'a> {
    point: Option<(&'a str, PointPosition)>,
    exit: BlockEnd,
    entry: BlockEnd,
}

fn point_connection<'a>(point: &'a ShuntingPoint, from: &str, to: &str) -> Option<Connection<'a>> {
    let (other, from_approach) = if from == point.approach.block {
        (to, true)
    } else if to == point.approach.block {
        (from, false)
    } else {
        return None;
    };
    let (branch, position): (&TrackEndpoint, _) = if other == point.normal.block {
        (&point.normal, PointPosition::Normal)
    } else if other == point.reverse.block {
        (&point.reverse, PointPosition::Reverse)
    } else {
        return None;
    };
    let (exit, entry) = if from_approach {
        (point.approach.end, branch.end)
    } else {
        (branch.end, point.approach.end)
    };
    Some(Connection {
        point: Some((&point.id, position)),
        exit,
        entry,
    })
}

fn plain_connection(join: &ShuntingJoin, from: &str, to: &str) -> Option<Connection<'static>> {
    let [first, second] = &join.ends;
    let (exit, entry) = if first.block == from && second.block == to {
        (first.end, second.end)
    } else if second.block == from && first.block == to {
        (second.end, first.end)
    } else {
        return None;
    };
    Some(Connection {
        point: None,
        exit,
        entry,
    })
}
