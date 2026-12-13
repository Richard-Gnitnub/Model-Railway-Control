use std::collections::BTreeMap;

use crate::passing_loop::RouteLock;

pub(crate) fn conflicts(locks: &BTreeMap<String, RouteLock>, resources: &[String]) -> bool {
    resources
        .iter()
        .any(|resource| locks.contains_key(resource))
}

// The single writer calls this after validating the whole route.
pub(crate) fn acquire(
    locks: &mut BTreeMap<String, RouteLock>,
    resources: &[String],
    locomotive: &str,
    route: &str,
) {
    let owner = RouteLock {
        locomotive: locomotive.to_owned(),
        route: route.to_owned(),
    };
    for resource in resources {
        locks.insert(resource.clone(), owner.clone());
    }
}

pub(crate) fn release(locks: &mut BTreeMap<String, RouteLock>, resources: &[String]) {
    for resource in resources {
        locks.remove(resource);
    }
}
