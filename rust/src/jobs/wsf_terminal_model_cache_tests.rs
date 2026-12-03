use super::*;
use crate::wsf_terminal_refresh::{
    TerminalAddressRecord, TerminalInfoRecord, TerminalWaitTimeRecord,
    WsfTerminalCoordinatePresence, WsfTerminalLocationOrder, WsfTerminalTextPresence,
};

type Cache = WsfTerminalModelCache<String, String, String>;

#[derive(Default)]
struct Authority {
    calls: Vec<String>,
    fail_next: bool,
    absent: Option<String>,
    mismatch_next: bool,
}

impl WsfTerminalOverrideAuthority<String, String> for Authority {
    type Error = &'static str;

    /// Return deterministic typed canonical data without embedding it in the cache owner.
    fn terminal_override(
        &mut self,
        terminal_id: &str,
        record: Rc<TerminalCacheRecord<String, String>>,
    ) -> Result<Option<WsfTerminalOverrideProjection<String, String>>, Self::Error> {
        self.calls.push(terminal_id.to_owned());
        // one explicit failure proves save does not insert an unaccepted publication
        if std::mem::take(&mut self.fail_next) {
            return Err("override");
        }
        // an unknown provider terminal has no canonical aliases
        if self.absent.as_deref() == Some(terminal_id) {
            return Ok(None);
        }
        let mut overridden = record.as_ref().clone();
        // reject a projection that attempts to replace a stable ID
        if std::mem::take(&mut self.mismatch_next) {
            overridden.id = "other".to_owned();
        }
        overridden.name = format!("canonical-{terminal_id}");
        Ok(Some(WsfTerminalOverrideProjection {
            record: Rc::new(overridden),
            static_data: WsfTerminalStaticOverride {
                aliases: vec!["shared".to_owned(), format!("alias-{terminal_id}")],
                popularity: terminal_id.parse::<f64>().unwrap_or(0.0),
                slug: format!("slug-{terminal_id}"),
                vessel_watch_url: format!("https://vessel.test/{terminal_id}"),
            },
        }))
    }
}

impl WsfTerminalAliasAuthority for Authority {
    /// Cover ASCII fixture aliases while leaving full JavaScript casing to the real authority.
    fn lowercase_alias(&mut self, alias: &str) -> String {
        alias.to_ascii_lowercase()
    }
}

/// Construct one complete accepted first-pass terminal record.
fn record(id: &str, name: &str) -> TerminalCacheRecord<String, String> {
    TerminalCacheRecord {
        abbreviation: format!("T{id}"),
        bulletins: vec![format!("bulletin-{id}")],
        cameras: vec![format!("camera-{id}")],
        has_elevator: false,
        has_food: true,
        has_overhead_loading: false,
        has_restroom: true,
        has_waiting_room: true,
        id: id.to_owned(),
        info: TerminalInfoRecord {
            ada: WsfTerminalTextPresence::Absent,
            airport: String::new(),
            bicycle: WsfTerminalTextPresence::Absent,
            construction: WsfTerminalTextPresence::Absent,
            food: WsfTerminalTextPresence::Absent,
            lost: WsfTerminalTextPresence::Absent,
            motorcycle: WsfTerminalTextPresence::Absent,
            parking: String::new(),
            security: WsfTerminalTextPresence::Absent,
            train: WsfTerminalTextPresence::Absent,
            truck: WsfTerminalTextPresence::Absent,
        },
        latitude: WsfTerminalCoordinatePresence::Value(47.0),
        location_address: TerminalAddressRecord {
            city: WsfTerminalTextPresence::Value("City".to_owned()),
            line_one: WsfTerminalTextPresence::Value("1 Dock".to_owned()),
            line_two: WsfTerminalTextPresence::Absent,
            state: WsfTerminalTextPresence::Value("WA".to_owned()),
            zip: WsfTerminalTextPresence::Value("98000".to_owned()),
        },
        location_link: WsfTerminalTextPresence::Absent,
        location_order: WsfTerminalLocationOrder::Provider,
        longitude: WsfTerminalCoordinatePresence::Value(-122.0),
        name: name.to_owned(),
        terminal_url: format!("https://terminal.test/{id}"),
        wait_times: vec![TerminalWaitTimeRecord {
            description: "wait".to_owned(),
            time: 10.0,
            title: WsfTerminalTextPresence::Absent,
        }],
    }
}

/// Preserve getOrCreate's initial save, ignored existing data, and explicit second save.
#[test]
fn get_or_create_keeps_identity_and_applies_overrides_on_each_save() {
    let mut cache = Cache::new();
    let mut authority = Authority::default();
    let created = cache
        .get_or_create(record("5", "provider-one"), &mut authority)
        .expect("create");
    assert!(created.was_created);
    assert_eq!(authority.calls, ["5"]);
    assert_eq!(created.terminal.publication().record.name, "canonical-5");
    let first_publication = created.terminal.publication();

    let existing = cache
        .get_or_create(record("5", "ignored"), &mut authority)
        .expect("existing");
    assert!(!existing.was_created);
    assert!(existing.terminal.same_object(&created.terminal));
    assert_eq!(authority.calls, ["5"]);
    assert_eq!(existing.terminal.publication().record.name, "canonical-5");
    assert!(Rc::ptr_eq(
        &first_publication,
        &existing.terminal.publication()
    ));

    cache
        .save(&existing.terminal, &mut authority)
        .expect("explicit save");
    assert_eq!(authority.calls, ["5", "5"]);
    assert_eq!(first_publication.record.name, "canonical-5");
    assert_eq!(existing.terminal.publication().record.name, "canonical-5");
    assert_eq!(cache.len(), 1);
}

/// Preserve first-pass update, prior links, second-pass replacement, and reader snapshots.
#[test]
fn update_and_second_pass_links_publish_without_mate_cycles() {
    let mut cache = Cache::new();
    let mut authority = Authority::default();
    let terminal = cache
        .get_or_create(record("5", "first"), &mut authority)
        .expect("create")
        .terminal;
    let mate_fourteen = cache
        .construct::<&'static str>(record("14", "mate-fourteen"))
        .expect("construct first mate")
        .payload_handle();
    let mate_seven = cache
        .construct::<&'static str>(record("7", "mate-seven"))
        .expect("construct second mate")
        .payload_handle();
    cache.link(
        &terminal,
        vec![mate_fourteen.clone()],
        "route-old".to_owned(),
    );
    let old_links = terminal.publication();

    cache
        .update::<&'static str>(&terminal, record("5", "second"))
        .expect("first-pass update");
    assert_eq!(
        terminal
            .publication()
            .links
            .as_ref()
            .expect("old links retained")
            .mates[0]
            .publication()
            .record
            .id,
        "14"
    );
    cache
        .save(&terminal, &mut authority)
        .expect("first-pass save");
    cache.link(
        &terminal,
        vec![mate_fourteen, mate_seven],
        "route-new".to_owned(),
    );
    cache
        .save(&terminal, &mut authority)
        .expect("second-pass save");

    let publication = terminal.publication();
    let links = publication.links.as_ref().expect("new links");
    assert_eq!(
        links
            .mates
            .iter()
            .map(|mate| mate.publication().record.id.clone())
            .collect::<Vec<_>>(),
        ["14", "7"]
    );
    assert_eq!(links.routes.as_str(), "route-new");
    assert_eq!(publication.record.name, "canonical-5");
    assert_eq!(
        old_links
            .links
            .as_ref()
            .expect("frozen old links")
            .routes
            .as_str(),
        "route-old"
    );
}

/// retain the exact old mate object through purge and same-ID recreation.
#[test]
fn linked_payload_survives_purge_recreate_and_tracks_same_object_updates() {
    let mut cache = Cache::new();
    let mut authority = Authority::default();
    let root = cache
        .get_or_create(record("5", "root"), &mut authority)
        .expect("create root")
        .terminal;
    let old_mate = cache
        .get_or_create(record("14", "old mate"), &mut authority)
        .expect("create old mate")
        .terminal;
    cache.link(&old_mate, Vec::new(), "old-route".to_owned());
    cache.link(
        &root,
        vec![old_mate.payload_handle()],
        "root-route".to_owned(),
    );
    let frozen_root = root.publication();
    let retained_mate = frozen_root.links.as_ref().expect("root links").mates[0].clone();
    assert!(retained_mate.same_object(&old_mate.payload_handle()));

    cache.purge("14").expect("purge old mate");
    let replacement = cache
        .get_or_create(record("14", "replacement"), &mut authority)
        .expect("recreate mate")
        .terminal;
    assert!(!replacement.same_object(&old_mate));
    assert!(!retained_mate.same_object(&replacement.payload_handle()));

    let mut updated_old = record("14", "old live update");
    updated_old.info.airport = "old-live-airport".to_owned();
    cache
        .update::<&'static str>(&old_mate, updated_old)
        .expect("update retained old mate");
    cache.link(&old_mate, Vec::new(), "new-old-route".to_owned());
    let retained_publication = retained_mate.publication();
    assert_eq!(retained_publication.record.info.airport, "old-live-airport");
    assert_eq!(
        retained_publication
            .routes
            .as_ref()
            .expect("retained routes")
            .as_str(),
        "new-old-route"
    );
    assert_eq!(replacement.publication().record.info.airport, "");
    assert!(Rc::ptr_eq(
        retained_publication
            .routes
            .as_ref()
            .expect("payload routes"),
        &old_mate
            .publication()
            .links
            .as_ref()
            .expect("old mate links")
            .routes,
    ));
}

/// drop mutually linked model shells and their payload facets without an Rc cycle.
#[test]
fn mutual_payload_links_release_model_and_payload_allocations() {
    let mut cache = Cache::new();
    let mut authority = Authority::default();
    let left = cache
        .get_or_create(record("5", "left"), &mut authority)
        .expect("create left")
        .terminal;
    let right = cache
        .get_or_create(record("14", "right"), &mut authority)
        .expect("create right")
        .terminal;
    let weak_left_model = Rc::downgrade(&left.0);
    let weak_right_model = Rc::downgrade(&right.0);
    let weak_left_payload = Rc::downgrade(&left.0.payload.0);
    let weak_right_payload = Rc::downgrade(&right.0.payload.0);
    cache.link(&left, vec![right.payload_handle()], "left-route".to_owned());
    cache.link(
        &right,
        vec![left.payload_handle()],
        "right-route".to_owned(),
    );

    cache.purge_all();
    drop(left);
    drop(right);
    assert!(weak_left_model.upgrade().is_none());
    assert!(weak_right_model.upgrade().is_none());
    assert!(weak_left_payload.upgrade().is_none());
    assert!(weak_right_payload.upgrade().is_none());
}

/// Match Object.values integer-key ordering and first-match alias lookup.
#[test]
fn ordered_handles_use_ecmascript_key_order_and_alias_authority() {
    let mut cache = Cache::new();
    let mut authority = Authority::default();
    // insertion deliberately differs from integer-index enumeration order
    for id in ["10", "2", "alpha", "01", "3"] {
        cache
            .get_or_create(record(id, id), &mut authority)
            .expect("create ordered terminal");
    }
    assert_eq!(
        cache
            .ordered_handles()
            .iter()
            .map(WsfTerminalHandle::id)
            .collect::<Vec<_>>(),
        ["2", "3", "10", "alpha", "01"]
    );
    assert_eq!(
        cache
            .find_by_alias("SHARED", &mut authority)
            .expect("aliases present")
            .expect("first source alias")
            .id(),
        "2"
    );
}

/// Prevent removed-terminal construction and preserve detached readers across purge.
#[test]
fn removed_terminal_cannot_reinsert_and_purged_handles_remain_readable() {
    let mut cache = Cache::new();
    let mut authority = Authority::default();
    assert!(matches!(
        cache.get_or_create(record("19", "removed"), &mut authority),
        Err(WsfTerminalModelCacheError::RemovedTerminal { terminal_id }) if terminal_id == "19"
    ));
    assert_eq!(cache.purge_removed(), 0);

    let original = cache
        .get_or_create(record("5", "first"), &mut authority)
        .expect("create")
        .terminal;
    let reader = original.publication();
    cache.purge("5").expect("purged identity");
    assert!(cache.is_empty());
    assert_eq!(reader.record.name, "canonical-5");
    let replacement = cache
        .get_or_create(record("5", "second"), &mut authority)
        .expect("recreate")
        .terminal;
    assert!(!replacement.same_object(&original));
    cache.purge_all();
    assert!(cache.is_empty());
}

/// Reject identity changes and failed override insertion without corrupting cached identity.
#[test]
fn identity_and_override_failures_leave_cache_ownership_explicit() {
    let mut cache = Cache::new();
    let mut authority = Authority::default();
    let terminal = cache
        .get_or_create(record("5", "first"), &mut authority)
        .expect("create")
        .terminal;
    let before = terminal.publication();
    assert!(matches!(
        cache.update::<&'static str>(&terminal, record("14", "wrong")),
        Err(WsfTerminalModelCacheError::IdentityMismatch { expected, actual })
            if expected == "5" && actual == "14"
    ));
    assert!(Rc::ptr_eq(&before, &terminal.publication()));

    let unsaved = cache
        .construct::<&'static str>(record("14", "new"))
        .expect("construct");
    authority.fail_next = true;
    assert_eq!(
        cache.save(&unsaved, &mut authority),
        Err(WsfTerminalModelCacheError::Override("override"))
    );
    assert!(cache.get("14").is_none());
    assert_eq!(cache.len(), 1);
}

/// Missing aliases fail at their numeric enumeration position, not after a later match.
#[test]
fn alias_lookup_rejects_missing_source_aliases_before_match() {
    let mut cache = Cache::new();
    let mut authority = Authority {
        absent: Some("2".to_owned()),
        ..Default::default()
    };
    cache
        .get_or_create(record("5", "known"), &mut authority)
        .expect("known terminal");
    cache
        .get_or_create(record("2", "unknown"), &mut authority)
        .expect("unknown terminal");
    assert!(matches!(
        cache.find_by_alias("SHARED", &mut authority),
        Err(WsfTerminalAliasError { terminal_id }) if terminal_id == "2"
    ));
    cache.purge("2");
    assert_eq!(
        cache
            .find_by_alias("SHARED", &mut authority)
            .expect("lookup")
            .expect("match")
            .id(),
        "5"
    );
}

/// Override authority cannot mutate the stable model ID during initial or existing save.
#[test]
fn override_identity_mismatch_keeps_cache_and_publication() {
    let mut cache = Cache::new();
    let mut authority = Authority {
        mismatch_next: true,
        ..Default::default()
    };
    let unsaved = cache
        .construct::<&str>(record("5", "unsaved"))
        .expect("construct");
    let before = unsaved.publication();
    assert!(
        matches!(cache.save(&unsaved, &mut authority), Err(WsfTerminalModelCacheError::IdentityMismatch { expected, actual }) if expected == "5" && actual == "other")
    );
    assert!(cache.is_empty());
    assert!(Rc::ptr_eq(&before, &unsaved.publication()));
    cache.save(&unsaved, &mut authority).expect("save");
    let before = unsaved.publication();
    authority.mismatch_next = true;
    assert!(matches!(
        cache.save(&unsaved, &mut authority),
        Err(WsfTerminalModelCacheError::IdentityMismatch { .. })
    ));
    assert!(Rc::ptr_eq(&before, &unsaved.publication()));
    assert!(cache.get("5").expect("cached").same_object(&unsaved));
    assert!(cache.get("other").is_none());
}

/// retain live membership through a lookup-only view without borrowing the owner
#[test]
fn read_view_observes_membership_changes_at_each_short_read() {
    let mut cache = Cache::new();
    let mut authority = Authority::default();
    cache
        .get_or_create(record("7", "first"), &mut authority)
        .expect("first terminal");
    let read = cache.read_view();
    assert_eq!(
        read.ordered_handles()
            .iter()
            .map(WsfTerminalHandle::id)
            .collect::<Vec<_>>(),
        ["7"]
    );

    cache.purge("7").expect("purge first terminal");
    cache
        .get_or_create(record("5", "second"), &mut authority)
        .expect("second terminal");
    assert!(read.get("7").is_none());
    assert_eq!(
        read.ordered_handles()
            .iter()
            .map(WsfTerminalHandle::id)
            .collect::<Vec<_>>(),
        ["5"]
    );
}
