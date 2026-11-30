//! Retain Route model identity and source-ordered terminal relationships.

use std::{
    cell::RefCell,
    cmp::Ordering,
    collections::{HashMap, HashSet},
    rc::Rc,
};

use super::wsf_route_refresh::{REMOVED_TERMINAL_IDS, WsfRouteProjection};

/// Resolve terminal handles and the exact installed name comparator without retaining cycles.
pub trait WsfRouteMateAuthority {
    type Terminal;

    /// Resolve one current terminal identity or report it absent from cache.
    fn terminal_by_id(&mut self, terminal_id: &str) -> Option<Self::Terminal>;

    /// Apply the installed localeCompare terminal-name ordering.
    fn compare_terminal_names(&mut self, left: &Self::Terminal, right: &Self::Terminal)
    -> Ordering;
}

/// Publish accepted provider/static route data beside its merged terminal order.
pub struct WsfRoutePublication<S> {
    pub projection: Rc<WsfRouteProjection<S>>,
    pub terminal_ids: Rc<[String]>,
}

struct WsfRouteModelState<S> {
    id: String,
    publication: Rc<WsfRoutePublication<S>>,
}

/// Retain one CacheableModel route identity while readers freeze immutable revisions cheaply.
pub struct WsfRouteHandle<S>(Rc<RefCell<WsfRouteModelState<S>>>);

impl<S> Clone for WsfRouteHandle<S> {
    /// Clone only the retained route-model identity.
    fn clone(&self) -> Self {
        Self(Rc::clone(&self.0))
    }
}

impl<S> WsfRouteHandle<S> {
    /// Return the current immutable publication without cloning static route data.
    pub fn publication(&self) -> Rc<WsfRoutePublication<S>> {
        Rc::clone(&self.0.borrow().publication)
    }

    /// Copy the stable cache identity independently of provider updates.
    pub fn id(&self) -> String {
        self.0.borrow().id.clone()
    }

    /// Compare source model identity rather than publication values.
    pub fn same_object(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.0, &other.0)
    }
}

/// Return one get-or-create handle and its exact constructor branch.
pub struct WsfRouteModelCacheUpdate<S> {
    pub route: WsfRouteHandle<S>,
    pub was_created: bool,
}

/// Reject an attempted route-ID mutation on an existing same-object handle.
#[derive(Debug, Eq, PartialEq)]
pub struct WsfRouteIdentityMismatch {
    pub expected: String,
    pub actual: String,
}

/// Own Route's process-local cache and JavaScript property creation order.
pub struct WsfRouteModelCache<S> {
    insertion_order: Vec<String>,
    routes: HashMap<String, WsfRouteHandle<S>>,
}

impl<S> WsfRouteModelCache<S> {
    /// Construct the source's initially empty route cache.
    pub fn new() -> Self {
        Self {
            insertion_order: Vec::new(),
            routes: HashMap::new(),
        }
    }

    /// Construct one uncached model before CacheableModel's initial save.
    pub fn construct(
        &self,
        projection: WsfRouteProjection<S>,
        terminal_ids: Vec<String>,
    ) -> WsfRouteHandle<S> {
        let route_id = projection.details.route_id.clone();
        WsfRouteHandle(Rc::new(RefCell::new(WsfRouteModelState {
            id: route_id,
            publication: Rc::new(WsfRoutePublication {
                projection: Rc::new(projection),
                terminal_ids: terminal_ids.into(),
            }),
        })))
    }

    /// Find the current same-object route by stable provider ID.
    pub fn get(&self, route_id: &str) -> Option<WsfRouteHandle<S>> {
        self.routes.get(route_id).cloned()
    }

    /// Match CacheableModel.getOrCreate including its constructor's initial save.
    pub fn get_or_create(
        &mut self,
        projection: WsfRouteProjection<S>,
        terminal_ids: Vec<String>,
    ) -> WsfRouteModelCacheUpdate<S> {
        let route_id = projection.details.route_id.clone();
        // existing getOrCreate ignores new data until the caller explicitly updates
        if let Some(route) = self.get(&route_id) {
            return WsfRouteModelCacheUpdate {
                route,
                was_created: false,
            };
        }
        let route = self.construct(projection, terminal_ids);
        self.save(&route);
        WsfRouteModelCacheUpdate {
            route,
            was_created: true,
        }
    }

    /// Replace provider/static data and terminal order without changing model identity.
    pub fn update(
        &self,
        route: &WsfRouteHandle<S>,
        projection: WsfRouteProjection<S>,
        terminal_ids: Vec<String>,
    ) -> Result<(), WsfRouteIdentityMismatch> {
        let expected = route.id();
        // the route actor cannot alias one model under a new provider route ID
        if projection.details.route_id != expected {
            return Err(WsfRouteIdentityMismatch {
                expected,
                actual: projection.details.route_id,
            });
        }
        route.0.borrow_mut().publication = Rc::new(WsfRoutePublication {
            projection: Rc::new(projection),
            terminal_ids: terminal_ids.into(),
        });
        Ok(())
    }

    /// Replace only static/inferred metadata while retaining route identity and terminal revisions.
    pub fn update_static_data(&self, route: &WsfRouteHandle<S>, static_data: S) {
        let previous = route.publication();
        route.0.borrow_mut().publication = Rc::new(WsfRoutePublication {
            projection: Rc::new(WsfRouteProjection {
                details: previous.projection.details.clone(),
                static_data,
            }),
            terminal_ids: Rc::clone(&previous.terminal_ids),
        });
    }

    /// Merge one directed terminal pair in existing-first Set insertion order and update.
    pub fn update_pair(
        &self,
        route: &WsfRouteHandle<S>,
        projection: WsfRouteProjection<S>,
        departing_terminal_id: &str,
        arriving_terminal_id: &str,
    ) -> Result<(), WsfRouteIdentityMismatch> {
        let mut terminal_ids = route.publication().terminal_ids.to_vec();
        // the two directed endpoints append only when absent from the existing route
        for terminal_id in [departing_terminal_id, arriving_terminal_id] {
            if !terminal_ids.iter().any(|existing| existing == terminal_id) {
                terminal_ids.push(terminal_id.to_owned());
            }
        }
        self.update(route, projection, terminal_ids)
    }

    /// Save the same model handle under its stable ID without changing publication data.
    pub fn save(&mut self, route: &WsfRouteHandle<S>) {
        let route_id = route.id();
        // a newly cached non-index key joins creation order only on its first save
        if !self.routes.contains_key(&route_id) {
            self.insertion_order.push(route_id.clone());
        }
        self.routes.insert(route_id, route.clone());
    }

    /// Clone handles in JavaScript Object.values integer-key then creation order.
    pub fn ordered_handles(&self) -> Vec<WsfRouteHandle<S>> {
        let mut indexed = self
            .routes
            .iter()
            .filter_map(|(key, route)| js_array_index(key).map(|index| (index, route.clone())))
            .collect::<Vec<_>>();
        indexed.sort_by_key(|(index, _)| *index);
        let mut ordered = indexed
            .into_iter()
            .map(|(_, route)| route)
            .collect::<Vec<_>>();
        // non-index properties retain creation order after every integer-index key
        for key in &self.insertion_order {
            if js_array_index(key).is_none()
                && let Some(route) = self.routes.get(key)
            {
                ordered.push(route.clone());
            }
        }
        ordered
    }

    /// Return source-ordered routes whose terminal IDs include the selected terminal.
    pub fn routes_by_terminal(&self, terminal_id: &str) -> Vec<WsfRouteHandle<S>> {
        self.ordered_handles()
            .into_iter()
            .filter(|route| {
                route
                    .publication()
                    .terminal_ids
                    .iter()
                    .any(|candidate| candidate == terminal_id)
            })
            .collect()
    }

    /// Resolve reverse-prepended unique mate IDs, skip absent terminals, then sort by name.
    pub fn route_mates<A>(&self, terminal_id: &str, authority: &mut A) -> Vec<A::Terminal>
    where
        A: WsfRouteMateAuthority,
    {
        let mut terminal_ids = Vec::new();
        // each later source-ordered route prepends its complete terminal list
        for route in self.routes_by_terminal(terminal_id) {
            let publication = route.publication();
            terminal_ids.splice(0..0, publication.terminal_ids.iter().cloned());
        }
        let mut seen = HashSet::new();
        let mut terminals = Vec::new();
        // Set retains the first ID after reverse prepending before lookup and sorting
        for mate_id in terminal_ids {
            if mate_id == terminal_id || !seen.insert(mate_id.clone()) {
                continue;
            }
            // missing terminal cache entries are omitted exactly like the source filter
            if let Some(terminal) = authority.terminal_by_id(&mate_id) {
                terminals.push(terminal);
            }
        }
        terminals.sort_by(|left, right| authority.compare_terminal_names(left, right));
        terminals
    }

    /// Purge one route identity while retained reader handles remain valid.
    pub fn purge(&mut self, route_id: &str) -> Option<WsfRouteHandle<S>> {
        let route = self.routes.remove(route_id);
        // deletion removes non-index creation order before any later reinsertion
        if route.is_some() {
            self.insertion_order.retain(|key| key != route_id);
        }
        route
    }

    /// Purge every route containing a canonical removed terminal ID.
    pub fn purge_removed(&mut self) -> usize {
        let route_ids = self
            .ordered_handles()
            .into_iter()
            .filter_map(|route| {
                let publication = route.publication();
                publication
                    .terminal_ids
                    .iter()
                    .any(|terminal_id| REMOVED_TERMINAL_IDS.contains(&terminal_id.as_str()))
                    .then(|| route.id())
            })
            .collect::<Vec<_>>();
        // snapshot IDs before mutation to match values(Route.getAll()) traversal ownership
        for route_id in &route_ids {
            self.purge(route_id);
        }
        route_ids.len()
    }

    /// Return the number of currently cached route identities.
    pub fn len(&self) -> usize {
        self.routes.len()
    }

    /// Report whether the route cache is empty.
    pub fn is_empty(&self) -> bool {
        self.routes.is_empty()
    }

    /// Purge every cached route while reader handles retain frozen publications.
    pub fn purge_all(&mut self) {
        self.insertion_order.clear();
        self.routes.clear();
    }
}

impl<S> Default for WsfRouteModelCache<S> {
    /// Construct the source's initially empty route cache.
    fn default() -> Self {
        Self::new()
    }
}

/// Parse one canonical ECMAScript array-index property key.
fn js_array_index(key: &str) -> Option<u32> {
    // only zero itself may use a leading zero in canonical integer spelling
    if key.len() > 1 && key.starts_with('0') {
        return None;
    }
    let index = key.parse::<u32>().ok()?;
    // 2^32-1 is excluded from ECMAScript array-index property ordering
    if index == u32::MAX || index.to_string() != key {
        return None;
    }
    Some(index)
}

#[cfg(test)]
#[path = "wsf_route_model_cache_tests.rs"]
mod tests;
