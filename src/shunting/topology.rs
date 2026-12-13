//! Resolution of directed shunting routes against oriented point connections.

use std::collections::{BTreeMap, BTreeSet};

use super::{BlockEnd, ShuntingPoint, ShuntingRoute, ShuntingTrack, TrackEndpoint};
use crate::{Block, passing_loop::PointPosition};

pub(super) struct Layout<'a> {
    pub blocks: BTreeMap<&'a str, &'a Block>,
    pub routes: BTreeMap<&'a str, PlannedRoute<'a>>,
}

pub(super) struct PlannedRoute<'a> {
    pub id: &'a str,
    pub segments: Vec<RouteSegment<'a>>,
    pub point_positions: Vec<(&'a str, PointPosition)>,
    pub resources: Vec<String>,
}

impl<'a> PlannedRoute<'a> {
    pub fn length_mm(&self) -> u64 {
        self.segments.last().expect("validated route").end_mm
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

        validate_points(&track.points, &blocks)?;
        let mut routes = BTreeMap::new();
        for route in &track.routes {
            if route.id.trim().is_empty() || routes.contains_key(route.id.as_str()) {
                return Err(format!("blank or duplicate route ID: {:?}", route.id));
            }
            routes.insert(
                route.id.as_str(),
                plan_route(route, &blocks, &track.points)?,
            );
        }
        if routes.is_empty() {
            return Err("shunting track must contain at least one route".to_owned());
        }

        Ok(Self { blocks, routes })
    }
}

fn validate_points(
    points: &[ShuntingPoint],
    blocks: &BTreeMap<&str, &Block>,
) -> Result<(), String> {
    let mut point_ids = BTreeSet::new();
    let mut assigned_ends = BTreeSet::new();
    for point in points {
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
    Ok(())
}

fn plan_route<'a>(
    route: &'a ShuntingRoute,
    layout_blocks: &BTreeMap<&'a str, &'a Block>,
    points: &'a [ShuntingPoint],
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
    for pair in blocks.windows(2) {
        let from = &pair[0].id;
        let to = &pair[1].id;
        let mut matches = points
            .iter()
            .filter_map(|point| connection(point, from, to));
        let connection_error =
            || format!("route {id}: {from} to {to} must match exactly one point connection");
        let connection = matches.next().ok_or_else(connection_error)?;
        if matches.next().is_some() {
            return Err(connection_error());
        }
        if !visited_points.insert(connection.point) {
            return Err(format!("route {id} repeats point {}", connection.point));
        }
        if required_exit.is_some_and(|exit| connection.exit != exit) {
            return Err(format!("route {id} reverses implicitly in block {from}"));
        }
        exit_ends.push(connection.exit);
        point_positions.push((connection.point, connection.position));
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
    let resources = segments
        .iter()
        .map(|segment| format!("block:{}", segment.block.id))
        .chain(
            point_positions
                .iter()
                .map(|(point, _)| format!("point:{point}")),
        )
        .collect();

    Ok(PlannedRoute {
        id,
        segments,
        point_positions,
        resources,
    })
}

struct Connection<'a> {
    point: &'a str,
    position: PointPosition,
    exit: BlockEnd,
    entry: BlockEnd,
}

fn connection<'a>(point: &'a ShuntingPoint, from: &str, to: &str) -> Option<Connection<'a>> {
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
        point: &point.id,
        position,
        exit,
        entry,
    })
}
