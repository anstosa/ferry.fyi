//! Retain Terminal model identity while publishing cycle-free immutable snapshots.

use std::{cell::RefCell, collections::HashMap, ops::Deref, rc::Rc};

use super::{wsf_route_refresh::REMOVED_TERMINAL_IDS, wsf_terminal_refresh::TerminalCacheRecord};

/// Supply canonical static terminal overrides without embedding generated facts in this cache.
pub trait WsfTerminalOverrideAuthority<B, C> {
    type Error;

    /// Apply the exact canonical override for one save or return no override for an unknown ID.
    fn terminal_override(
        &mut self,
        terminal_id: &str,
        record: Rc<TerminalCacheRecord<B, C>>,
    ) -> Result<Option<WsfTerminalOverrideProjection<B, C>>, Self::Error>;
}

/// Supply JavaScript-compatible lowercase conversion for alias lookup.
pub trait WsfTerminalAliasAuthority {
    /// Apply the installed runtime's exact String.toLowerCase behavior.
    fn lowercase_alias(&mut self, alias: &str) -> String;
}

/// Carry canonical fields that exist only after Terminal.save applies static JSON data.
#[derive(Clone, Debug, PartialEq)]
pub struct WsfTerminalStaticOverride {
    pub aliases: Vec<String>,
    pub popularity: f64,
    pub slug: String,
    pub vessel_watch_url: String,
}

/// Return a complete typed record and static fields from the canonical override authority.
pub struct WsfTerminalOverrideProjection<B, C> {
    pub record: Rc<TerminalCacheRecord<B, C>>,
    pub static_data: WsfTerminalStaticOverride,
}

/// publish the fields read by a nested `withoutMates` serialization.
pub struct WsfTerminalPayloadPublication<B, C, R> {
    pub record: Rc<TerminalCacheRecord<B, C>>,
    pub static_data: Option<Rc<WsfTerminalStaticOverride>>,
    pub routes: Option<Rc<R>>,
}

struct WsfTerminalPayloadState<B, C, R> {
    publication: RefCell<Rc<WsfTerminalPayloadPublication<B, C, R>>>,
}

/// retain one live Terminal payload without retaining that Terminal's mate links.
pub struct WsfTerminalPayloadHandle<B, C, R>(Rc<WsfTerminalPayloadState<B, C, R>>);

impl<B, C, R> Clone for WsfTerminalPayloadHandle<B, C, R> {
    /// clone only the cycle-free payload identity.
    fn clone(&self) -> Self {
        Self(Rc::clone(&self.0))
    }
}

impl<B, C, R> WsfTerminalPayloadHandle<B, C, R> {
    /// return the current nested payload without cloning its record or routes.
    pub fn publication(&self) -> Rc<WsfTerminalPayloadPublication<B, C, R>> {
        Rc::clone(&self.0.publication.borrow())
    }

    /// compare the retained source object facet rather than its current fields.
    pub fn same_object(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.0, &other.0)
    }
}

/// keep live mate payloads cycle-free while sharing the accepted route collection.
pub struct WsfTerminalLinks<B, C, R> {
    pub mates: Vec<WsfTerminalPayloadHandle<B, C, R>>,
    pub routes: Rc<R>,
}

/// Publish the generic refresh record, static override, and second-pass links together.
pub struct WsfTerminalPublication<B, C, R> {
    payload: Rc<WsfTerminalPayloadPublication<B, C, R>>,
    pub links: Option<Rc<WsfTerminalLinks<B, C, R>>>,
}

impl<B, C, R> WsfTerminalPublication<B, C, R> {
    /// share the exact payload revision retained by this full publication.
    pub fn payload(&self) -> Rc<WsfTerminalPayloadPublication<B, C, R>> {
        Rc::clone(&self.payload)
    }
}

impl<B, C, R> Deref for WsfTerminalPublication<B, C, R> {
    type Target = WsfTerminalPayloadPublication<B, C, R>;

    /// preserve direct record and static field access through the payload revision.
    fn deref(&self) -> &Self::Target {
        &self.payload
    }
}

struct WsfTerminalModelState<B, C, R> {
    id: String,
    payload: WsfTerminalPayloadHandle<B, C, R>,
    publication: RefCell<Rc<WsfTerminalPublication<B, C, R>>>,
}

/// Retain one JavaScript-model identity while readers cheaply freeze a publication revision.
pub struct WsfTerminalHandle<B, C, R>(Rc<WsfTerminalModelState<B, C, R>>);

impl<B, C, R> Clone for WsfTerminalHandle<B, C, R> {
    /// Clone only the retained model identity.
    fn clone(&self) -> Self {
        Self(Rc::clone(&self.0))
    }
}

impl<B, C, R> WsfTerminalHandle<B, C, R> {
    /// Return the immutable current publication without cloning terminal payload fields.
    pub fn publication(&self) -> Rc<WsfTerminalPublication<B, C, R>> {
        Rc::clone(&self.0.publication.borrow())
    }

    /// return the live cycle-free facet stored in another terminal's mate array.
    pub fn payload_handle(&self) -> WsfTerminalPayloadHandle<B, C, R> {
        self.0.payload.clone()
    }

    /// Borrow the stable cache identity independently of mutable provider data.
    pub fn id(&self) -> &str {
        &self.0.id
    }

    /// Compare retained model identity rather than publication value.
    pub fn same_object(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.0, &other.0)
    }
}

/// Return one get-or-create handle and the exact constructor branch.
pub struct WsfTerminalModelCacheUpdate<B, C, R> {
    pub terminal: WsfTerminalHandle<B, C, R>,
    pub was_created: bool,
}

/// Reject retired IDs, identity mutation, and canonical override failure separately.
#[derive(Debug, PartialEq)]
pub enum WsfTerminalModelCacheError<E> {
    RemovedTerminal { terminal_id: String },
    IdentityMismatch { expected: String, actual: String },
    Override(E),
}

/// Reject source alias lookup when a cached terminal has no aliases.
#[derive(Debug, Eq, PartialEq)]
pub struct WsfTerminalAliasError {
    pub terminal_id: String,
}

/// hold the one mutable Terminal index shared with lookup-only views
struct TerminalIndex<B, C, R> {
    terminals: HashMap<String, WsfTerminalHandle<B, C, R>>,
    insertion_order: Vec<String>,
}

impl<B, C, R> TerminalIndex<B, C, R> {
    /// clone current handles in JavaScript Object.values key order
    fn ordered_handles(&self) -> Vec<WsfTerminalHandle<B, C, R>> {
        let mut indexed = self
            .terminals
            .iter()
            .filter_map(|(key, terminal)| {
                js_array_index(key).map(|index| (index, terminal.clone()))
            })
            .collect::<Vec<_>>();
        indexed.sort_by_key(|(index, _)| *index);
        let mut ordered = indexed
            .into_iter()
            .map(|(_, terminal)| terminal)
            .collect::<Vec<_>>();
        // non-index object keys retain first-insertion order after numeric keys
        for key in &self.insertion_order {
            // numeric keys were already emitted in ascending index order
            if js_array_index(key).is_none()
                && let Some(terminal) = self.terminals.get(key)
            {
                ordered.push(terminal.clone());
            }
        }
        ordered
    }
}

/// read current Terminal identities without borrowing the mutable cache owner
#[derive(Clone)]
pub struct WsfTerminalModelCacheRead<B, C, R> {
    index: Rc<RefCell<TerminalIndex<B, C, R>>>,
}

impl<B, C, R> WsfTerminalModelCacheRead<B, C, R> {
    /// clone one current handle while releasing the index borrow before returning
    pub fn get(&self, terminal_id: &str) -> Option<WsfTerminalHandle<B, C, R>> {
        self.index.borrow().terminals.get(terminal_id).cloned()
    }

    /// snapshot current handles in source own-key order
    pub fn ordered_handles(&self) -> Vec<WsfTerminalHandle<B, C, R>> {
        self.index.borrow().ordered_handles()
    }
}

/// Own Terminal's process-local cache and JavaScript object-key creation order.
pub struct WsfTerminalModelCache<B, C, R> {
    index: Rc<RefCell<TerminalIndex<B, C, R>>>,
}

impl<B, C, R> WsfTerminalModelCache<B, C, R> {
    /// Construct an empty Terminal cache.
    pub fn new() -> Self {
        Self {
            index: Rc::new(RefCell::new(TerminalIndex {
                terminals: HashMap::new(),
                insertion_order: Vec::new(),
            })),
        }
    }

    /// clone a lookup-only view without duplicating Terminal index state
    pub fn read_view(&self) -> WsfTerminalModelCacheRead<B, C, R> {
        WsfTerminalModelCacheRead {
            index: Rc::clone(&self.index),
        }
    }

    /// Construct one uncached model before CacheableModel's initial save.
    pub fn construct<E>(
        &self,
        record: TerminalCacheRecord<B, C>,
    ) -> Result<WsfTerminalHandle<B, C, R>, WsfTerminalModelCacheError<E>> {
        let terminal_id = record.id.clone();
        reject_removed(&terminal_id)?;
        let payload = Rc::new(WsfTerminalPayloadPublication {
            record: Rc::new(record),
            static_data: None,
            routes: None,
        });
        let payload_handle = WsfTerminalPayloadHandle(Rc::new(WsfTerminalPayloadState {
            publication: RefCell::new(Rc::clone(&payload)),
        }));
        Ok(WsfTerminalHandle(Rc::new(WsfTerminalModelState {
            id: terminal_id,
            payload: payload_handle,
            publication: RefCell::new(Rc::new(WsfTerminalPublication {
                payload,
                links: None,
            })),
        })))
    }

    /// Find the current same-object terminal by stable ID.
    pub fn get(&self, terminal_id: &str) -> Option<WsfTerminalHandle<B, C, R>> {
        self.index.borrow().terminals.get(terminal_id).cloned()
    }

    /// Match CacheableModel.getOrCreate including the constructor's initial save.
    pub fn get_or_create<A>(
        &mut self,
        record: TerminalCacheRecord<B, C>,
        authority: &mut A,
    ) -> Result<WsfTerminalModelCacheUpdate<B, C, R>, WsfTerminalModelCacheError<A::Error>>
    where
        A: WsfTerminalOverrideAuthority<B, C>,
    {
        let terminal_id = record.id.clone();
        reject_removed(&terminal_id)?;
        // existing getOrCreate ignores new data until the caller performs explicit update
        if let Some(terminal) = self.get(&terminal_id) {
            return Ok(WsfTerminalModelCacheUpdate {
                terminal,
                was_created: false,
            });
        }
        let terminal = self.construct(record)?;
        self.save(&terminal, authority)?;
        Ok(WsfTerminalModelCacheUpdate {
            terminal,
            was_created: true,
        })
    }

    /// Apply first-pass provider data without changing retained model identity or old links.
    pub fn update<E>(
        &self,
        terminal: &WsfTerminalHandle<B, C, R>,
        record: TerminalCacheRecord<B, C>,
    ) -> Result<(), WsfTerminalModelCacheError<E>> {
        let expected = terminal.id();
        // a refresh cannot alias one retained object under a second terminal ID
        if record.id != expected {
            return Err(WsfTerminalModelCacheError::IdentityMismatch {
                expected: expected.to_owned(),
                actual: record.id,
            });
        }
        reject_removed(expected)?;
        let current = terminal.publication();
        publish_terminal(
            terminal,
            Rc::new(record),
            current.static_data.clone(),
            current.links.clone(),
        );
        Ok(())
    }

    /// publish cycle-free live mate payloads and routes during the second terminal pass.
    pub fn link(
        &self,
        terminal: &WsfTerminalHandle<B, C, R>,
        mates: Vec<WsfTerminalPayloadHandle<B, C, R>>,
        routes: R,
    ) {
        let current = terminal.publication();
        let routes = Rc::new(routes);
        publish_terminal(
            terminal,
            Rc::clone(&current.record),
            current.static_data.clone(),
            Some(Rc::new(WsfTerminalLinks { mates, routes })),
        );
    }

    /// Apply canonical overrides and write the same model handle into the cache.
    pub fn save<A>(
        &mut self,
        terminal: &WsfTerminalHandle<B, C, R>,
        authority: &mut A,
    ) -> Result<(), WsfTerminalModelCacheError<A::Error>>
    where
        A: WsfTerminalOverrideAuthority<B, C>,
    {
        let terminal_id = terminal.id();
        reject_removed(terminal_id)?;
        let current = terminal.publication();
        let projection = authority
            .terminal_override(terminal_id, Rc::clone(&current.record))
            .map_err(WsfTerminalModelCacheError::Override)?;
        // canonical static data overwrites provider fields on every save when present
        if let Some(projection) = projection {
            // reject an authority projection that would change the model identity
            if projection.record.id != terminal_id {
                return Err(WsfTerminalModelCacheError::IdentityMismatch {
                    expected: terminal_id.to_owned(),
                    actual: projection.record.id.clone(),
                });
            }
            publish_terminal(
                terminal,
                projection.record,
                Some(Rc::new(projection.static_data)),
                current.links.clone(),
            );
        }
        let mut index = self.index.borrow_mut();
        // a newly cached key joins creation order only on its first save
        if !index.terminals.contains_key(terminal_id) {
            index.insertion_order.push(terminal_id.to_owned());
        }
        index
            .terminals
            .insert(terminal_id.to_owned(), terminal.clone());
        Ok(())
    }

    /// Clone current handles in JavaScript Object.values key order.
    pub fn ordered_handles(&self) -> Vec<WsfTerminalHandle<B, C, R>> {
        self.index.borrow().ordered_handles()
    }

    /// Resolve the first source-ordered terminal containing an authority-normalized alias.
    pub fn find_by_alias<A>(
        &self,
        alias: &str,
        authority: &mut A,
    ) -> Result<Option<WsfTerminalHandle<B, C, R>>, WsfTerminalAliasError>
    where
        A: WsfTerminalAliasAuthority,
    {
        let alias = authority.lowercase_alias(alias);
        // source lookup throws at the first terminal without aliases
        for terminal in self.ordered_handles() {
            let publication = terminal.publication();
            let data = publication
                .static_data
                .as_ref()
                .ok_or_else(|| WsfTerminalAliasError {
                    terminal_id: terminal.id().to_owned(),
                })?;
            // first source-order match ends lookup before later entries
            if data.aliases.contains(&alias) {
                return Ok(Some(terminal));
            }
        }
        Ok(None)
    }

    /// Return the number of currently cached model identities.
    pub fn len(&self) -> usize {
        self.index.borrow().terminals.len()
    }

    /// Report whether no terminal identities are cached.
    pub fn is_empty(&self) -> bool {
        self.index.borrow().terminals.is_empty()
    }

    /// Purge one cached identity while existing reader handles remain valid.
    pub fn purge(&mut self, terminal_id: &str) -> Option<WsfTerminalHandle<B, C, R>> {
        let mut index = self.index.borrow_mut();
        let terminal = index.terminals.remove(terminal_id);
        // deletion removes non-index creation order before any later reinsertion
        if terminal.is_some() {
            index.insertion_order.retain(|key| key != terminal_id);
        }
        terminal
    }

    /// Purge every canonical removed terminal and return the number actually removed.
    pub fn purge_removed(&mut self) -> usize {
        let mut removed = 0;
        // canonical removed IDs are owned by the existing route/terminal source boundary
        for terminal_id in REMOVED_TERMINAL_IDS {
            removed += usize::from(self.purge(terminal_id).is_some());
        }
        removed
    }

    /// Purge the complete model cache while retained reader handles remain valid.
    pub fn purge_all(&mut self) {
        let mut index = self.index.borrow_mut();
        index.terminals.clear();
        index.insertion_order.clear();
    }
}

/// publish one frozen full revision and its shared live nested payload facet.
fn publish_terminal<B, C, R>(
    terminal: &WsfTerminalHandle<B, C, R>,
    record: Rc<TerminalCacheRecord<B, C>>,
    static_data: Option<Rc<WsfTerminalStaticOverride>>,
    links: Option<Rc<WsfTerminalLinks<B, C, R>>>,
) {
    let routes = links.as_ref().map(|links| Rc::clone(&links.routes));
    let payload = Rc::new(WsfTerminalPayloadPublication {
        record,
        static_data,
        routes,
    });
    *terminal.0.payload.0.publication.borrow_mut() = Rc::clone(&payload);
    *terminal.0.publication.borrow_mut() = Rc::new(WsfTerminalPublication { payload, links });
}

impl<B, C, R> Default for WsfTerminalModelCache<B, C, R> {
    /// Construct the source's initially empty model cache.
    fn default() -> Self {
        Self::new()
    }
}

/// Reject canonical retired terminals before construction or save can republish them.
fn reject_removed<E>(terminal_id: &str) -> Result<(), WsfTerminalModelCacheError<E>> {
    // the removed list is exact source data shared with route refresh
    if REMOVED_TERMINAL_IDS.contains(&terminal_id) {
        return Err(WsfTerminalModelCacheError::RemovedTerminal {
            terminal_id: terminal_id.to_owned(),
        });
    }
    Ok(())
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
#[path = "wsf_terminal_model_cache_tests.rs"]
mod tests;
