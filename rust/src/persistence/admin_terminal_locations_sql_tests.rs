use std::{
    collections::VecDeque,
    convert::Infallible,
    pin::pin,
    sync::{Arc, Mutex},
    task::{Context, Poll, Waker},
};

use super::*;
use crate::{
    jobs::{
        wsf_bulletin_cache::WsfBulletinHandle,
        wsf_camera_model_cache::WsfCameraHandle,
        wsf_terminal_model_cache::{WsfTerminalOverrideAuthority, WsfTerminalOverrideProjection},
        wsf_terminal_refresh::{
            TerminalAddressRecord, TerminalCacheRecord, TerminalInfoRecord,
            WsfTerminalLocationOrder, WsfTerminalTextPresence,
        },
    },
    persistence::wsf_terminal_docks_sql::WsfTerminalDockTimestamp,
    ssr::snapshot_scalars::push_json_string,
};

const CLOCK: i64 = 1_795_610_096_789;

struct NoOverrides;
impl WsfTerminalOverrideAuthority<WsfBulletinHandle, WsfCameraHandle> for NoOverrides {
    type Error = Infallible;
    /// Preserve raw upstream fixture coordinates rather than applying a static substitution.
    fn terminal_override(
        &mut self,
        _: &str,
        _: std::rc::Rc<TerminalCacheRecord<WsfBulletinHandle, WsfCameraHandle>>,
    ) -> Result<
        Option<WsfTerminalOverrideProjection<WsfBulletinHandle, WsfCameraHandle>>,
        Self::Error,
    > {
        Ok(None)
    }
}

/// Retain actual source terminal fields without populating unrelated child models.
fn record(
    id: &str,
    name: &str,
    abbreviation: &str,
    latitude: f64,
    longitude: f64,
) -> TerminalCacheRecord<WsfBulletinHandle, WsfCameraHandle> {
    TerminalCacheRecord {
        id: id.to_owned(),
        name: name.to_owned(),
        abbreviation: abbreviation.to_owned(),
        bulletins: Vec::new(),
        cameras: Vec::new(),
        has_elevator: false,
        has_food: false,
        has_overhead_loading: false,
        has_restroom: false,
        has_waiting_room: false,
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
        latitude: WsfTerminalCoordinatePresence::Value(latitude),
        longitude: WsfTerminalCoordinatePresence::Value(longitude),
        location_address: TerminalAddressRecord {
            city: WsfTerminalTextPresence::Null,
            line_one: WsfTerminalTextPresence::Null,
            line_two: WsfTerminalTextPresence::Null,
            state: WsfTerminalTextPresence::Null,
            zip: WsfTerminalTextPresence::Null,
        },
        location_link: WsfTerminalTextPresence::Null,
        location_order: WsfTerminalLocationOrder::Provider,
        terminal_url: String::new(),
        wait_times: Vec::new(),
    }
}

/// Construct actual provider-like terminal publications in source key order.
fn directory() -> WsfRefreshTerminalCache<WsfRouteStaticMetadata> {
    let mut cache = WsfRefreshTerminalCache::new();
    // include one noncatalog source that must never become editable
    for (id, name, abbreviation, lat, lon) in [
        ("14", "Mukilteo", "MUK", 47.9, -122.4),
        ("5", "Clinton", "CLI", 51.0, -122.3),
        ("unknown", "Unknown", "UNK", 47.9, -122.3),
    ] {
        cache
            .get_or_create(record(id, name, abbreviation, lat, lon), &mut NoOverrides)
            .expect("source terminal");
    }
    cache
}

/// Return one actual driver-decoded row matching the reviewed source fixture.
fn stored(booth: bool) -> WsfTerminalDockSqlRow {
    WsfTerminalDockSqlRow {
        terminal_id: String::from("5"),
        booth_latitude: booth.then_some(47.9),
        booth_longitude: booth.then_some(-122.3),
        dock_latitude: Some(50.0),
        dock_longitude: Some(-119.0),
        created_at: WsfTerminalDockTimestamp {
            unix_micros: CLOCK * 1000,
        },
        updated_at: WsfTerminalDockTimestamp {
            unix_micros: CLOCK * 1000,
        },
    }
}

#[derive(Default)]
struct State {
    trace: Vec<&'static str>,
    writes: usize,
    fail: bool,
    wrong_saved_id: bool,
}
#[derive(Clone)]
struct Transport(Arc<Mutex<State>>);

impl AdminTerminalLocationSqlTransport for Transport {
    type Error = &'static str;

    /// Capture the full installed scan without adding a sort or filter.
    async fn list(&mut self, sql: &'static str) -> Result<Vec<WsfTerminalDockSqlRow>, Self::Error> {
        let mut state = self.0.lock().unwrap();
        state.trace.push("list");
        assert_eq!(sql, ADMIN_TERMINAL_LOCATION_LIST_SQL);
        // retain actual private source failure instead of manufacturing an empty list
        if state.fail {
            return Err("list-failure");
        }
        println!("ADMIN_TERMINAL_SQL\tlist\t{sql}\t[]");
        Ok(vec![stored(true)])
    }

    /// Verify the exact primary-key bind used by the current booth service.
    async fn read(
        &mut self,
        sql: &'static str,
        terminal_id: String,
    ) -> Result<Option<WsfTerminalDockSqlRow>, Self::Error> {
        self.0.lock().unwrap().trace.push("read");
        assert_eq!(terminal_id, "5");
        assert_eq!(sql, TERMINAL_LOCATION_READ_SQL);
        println!("ADMIN_TERMINAL_SQL\tbooth\t{sql}\t[\"{terminal_id}\"]");
        Ok(Some(stored(true)))
    }

    /// Return the model clock once immediately before an admitted upsert.
    fn model_timestamp_millis(&mut self) -> i64 {
        self.0.lock().unwrap().trace.push("clock");
        CLOCK
    }

    /// Verify the exact two-point bind and observe the actual returned model row.
    async fn upsert(
        &mut self,
        sql: &'static str,
        bind: AdminTerminalLocationUpsertBind,
    ) -> Result<WsfTerminalDockSqlRow, Self::Error> {
        let mut state = self.0.lock().unwrap();
        state.trace.push("upsert");
        state.writes += 1;
        assert_eq!(sql, ADMIN_TERMINAL_LOCATION_UPSERT_SQL);
        assert_eq!(bind.terminal_id, "5");
        assert_eq!((bind.booth_latitude, bind.booth_longitude), (None, None));
        assert_eq!(
            (bind.dock_latitude, bind.dock_longitude),
            (Some(50.0), Some(-119.0))
        );
        assert_eq!(bind.created_updated_at_millis, CLOCK);
        let stamp = ecmascript_iso(bind.created_updated_at_millis)
            .unwrap()
            .replace('T', " ")
            .replace('Z', " +00:00");
        println!(
            "ADMIN_TERMINAL_SQL\tsave\t{sql}\t[\"{}\",null,null,{},{},\"{stamp}\",\"{stamp}\"]",
            bind.terminal_id,
            bind.dock_latitude.unwrap(),
            bind.dock_longitude.unwrap()
        );
        // simulate only a named transport defect, never an inferred normal success
        if state.fail {
            return Err("upsert-failure");
        }
        let mut row = stored(false);
        if state.wrong_saved_id {
            row.terminal_id = String::from("14");
        }
        Ok(row)
    }
}

type SqlResult<T> = Result<T, AdminTerminalLocationSqlError<&'static str>>;
struct Receipt<T>(Arc<Mutex<Option<SqlResult<T>>>>);

impl<T: Send + 'static> StartedPublicRead for Receipt<T> {
    type Output = T;
    type Error = AdminTerminalLocationSqlError<&'static str>;
    /// Observe an already issued and explicitly driven inert task.
    async fn settle(self) -> SqlResult<T> {
        self.0.lock().unwrap().take().expect("task already driven")
    }
}

struct Owner {
    state: Arc<Mutex<State>>,
    tasks: VecDeque<Box<dyn FnOnce() + Send>>,
}

impl Owner {
    /// Retain source operation custody separately from every observer.
    fn new() -> Self {
        Self {
            state: Arc::new(Mutex::new(State::default())),
            tasks: VecDeque::new(),
        }
    }

    /// Drive one already started inert task under owner custody.
    fn drive(&mut self) {
        self.tasks.pop_front().expect("issued task")();
    }
}

impl AdminTerminalLocationTaskOwner for Owner {
    type Transport = Transport;
    type Read<T: Send + 'static> = Receipt<T>;

    /// Record actual transport acquisition after validation.
    fn transport(&mut self) -> Self::Transport {
        self.state.lock().unwrap().trace.push("transport");
        Transport(Arc::clone(&self.state))
    }

    /// Retain the task even if its observer disappears before polling.
    fn issue<T: Send + 'static>(
        &mut self,
        operation: impl Future<Output = SqlResult<T>> + Send + 'static,
    ) -> Self::Read<T> {
        let state = Arc::new(Mutex::new(None));
        let owned = Arc::clone(&state);
        self.tasks.push_back(Box::new(move || {
            let value = settle(operation);
            *owned.lock().unwrap() = Some(value);
        }));
        self.state.lock().unwrap().trace.push("issue");
        Receipt(state)
    }
}

/// Poll only a deliberately ready inert operation.
fn settle<T>(future: impl Future<Output = T>) -> T {
    match pin!(future).poll(&mut Context::from_waker(Waker::noop())) {
        Poll::Ready(output) => output,
        Poll::Pending => panic!("inert database fixture must settle"),
    }
}

/// Construct the exact admitted two-point replacement.
fn points() -> TerminalLocationPoints {
    TerminalLocationPoints {
        booth: None,
        dock: Some(TerminalPoint {
            latitude: 50.0,
            longitude: -119.0,
        }),
    }
}

/// Render one fixture point with the same JSON number notation as the actual source.
fn point_json(point: &Option<TerminalPoint>) -> String {
    match point {
        Some(p) => format!(
            "{{\"latitude\":{},\"longitude\":{}}}",
            p.latitude, p.longitude
        ),
        None => String::from("null"),
    }
}

/// Escape actual strings using the accepted ECMAScript writer for exact source rows.
fn string_json(value: &str) -> String {
    let mut output = Vec::new();
    push_json_string(&mut output, value);
    String::from_utf8(output).unwrap()
}

/// Emit actual projected source fields in the current TypeScript object-key order.
fn list_json(list: &AdminTerminalLocationsResponse) -> String {
    let rows = list.terminals.iter().map(|row| {
        format!("{{\"terminalId\":{},\"name\":{},\"abbreviation\":{},\"defaultDock\":{},\"booth\":{},\"dock\":{},\"updatedAt\":{}}}",
            string_json(&row.terminal_id), string_json(&row.name), string_json(&row.abbreviation),
            point_json(&row.default_dock),point_json(&row.booth),point_json(&row.dock),
            row.updated_at.as_deref().map_or_else(|| String::from("null"),string_json))
    }).collect::<Vec<_>>();
    format!("{{\"terminals\":[{}]}}", rows.join(","))
}

/// Match actual installed store statements, logical binds, and source list projection.
#[test]
fn matches_actual_sql_and_source_rows() {
    let cache = directory();
    let mut owner = Owner::new();
    let receipt = start_list_admin_terminal_locations(&cache, &mut owner, str::cmp);
    // directory capture is complete before the actual detached database task runs
    let terminal = cache.get("5").unwrap();
    cache
        .update::<Infallible>(&terminal, record("5", "Later Clinton", "CLI", 47.9, -122.3))
        .unwrap();
    owner.drive();
    let list = settle(receipt.settle()).unwrap();
    assert_eq!(list.terminals[0].name, "Clinton");
    assert!(list.terminals[0].default_dock.is_none());
    assert_eq!(list.terminals[1].terminal_id, "14");
    assert_eq!(list.terminals.len(), 2);
    println!("ADMIN_TERMINAL_SOURCE\tlist\t{}", list_json(&list));

    let read = start_read_terminal_booth(String::from("5"), &mut owner);
    owner.drive();
    assert_eq!(
        settle(read.settle()).unwrap(),
        Some(TerminalPoint {
            latitude: 47.9,
            longitude: -122.3
        })
    );

    let write = start_save_admin_terminal_locations(&cache, "5", points(), &mut owner).unwrap();
    owner.drive();
    let saved = settle(write.settle()).unwrap();
    assert_eq!(saved.name, "Later Clinton");
    assert!(saved.booth.is_none());
    assert_eq!(saved.dock, points().dock);
    assert_eq!(
        saved.updated_at.as_deref(),
        ecmascript_iso(CLOCK).as_deref()
    );
}

/// Reject unknown, malformed, and missing source records before taking a database capability.
#[test]
fn validates_before_any_database_work() {
    let cache = directory();
    let mut owner = Owner::new();
    for id in ["unknown", "7"] {
        let expected = if id == "7" {
            AdminTerminalLocationValidation::TerminalUnavailable
        } else {
            AdminTerminalLocationValidation::InvalidTerminalLocations
        };
        assert_eq!(
            start_save_admin_terminal_locations(&cache, id, points(), &mut owner).err(),
            Some(expected)
        );
    }
    let invalid = TerminalLocationPoints {
        booth: Some(TerminalPoint {
            latitude: 51.0,
            longitude: -122.3,
        }),
        dock: None,
    };
    assert_eq!(
        start_save_admin_terminal_locations(&cache, "5", invalid, &mut owner).err(),
        Some(AdminTerminalLocationValidation::InvalidTerminalLocations)
    );
    assert!(owner.state.lock().unwrap().trace.is_empty());
}

/// Ensure an observer drop does not cancel the admitted atomic replacement.
#[test]
fn detached_upsert_keeps_operation_after_observer_drop() {
    let cache = directory();
    let mut owner = Owner::new();
    drop(start_save_admin_terminal_locations(&cache, "5", points(), &mut owner).unwrap());
    owner.drive();
    let state = owner.state.lock().unwrap();
    assert_eq!(state.writes, 1);
    assert_eq!(state.trace, ["transport", "issue", "clock", "upsert"]);
}

/// Preserve failed SQL and wrong returned identity as private errors.
#[test]
fn preserves_private_failures() {
    let cache = directory();
    let mut owner = Owner::new();
    owner.state.lock().unwrap().fail = true;
    let receipt = start_list_admin_terminal_locations(&cache, &mut owner, str::cmp);
    owner.drive();
    assert_eq!(
        settle(receipt.settle()),
        Err(AdminTerminalLocationSqlError::Driver("list-failure"))
    );
    owner.state.lock().unwrap().fail = false;
    owner.state.lock().unwrap().wrong_saved_id = true;
    let receipt = start_save_admin_terminal_locations(&cache, "5", points(), &mut owner).unwrap();
    owner.drive();
    assert_eq!(
        settle(receipt.settle()),
        Err(AdminTerminalLocationSqlError::IncoherentSavedRow)
    );
}
