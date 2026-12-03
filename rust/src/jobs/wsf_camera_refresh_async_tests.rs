use std::{
    cell::Cell,
    collections::{HashMap, VecDeque},
    future::{Future, Ready, ready},
    pin::pin,
    task::{Context, Poll, Waker},
};

use super::*;
use crate::jobs::wsf_camera_refresh::{
    CameraImageRecord, CameraLocationRecord, CameraOwnerRecord, CameraPatchField,
    WsfCameraOwnerUrl, WsfCameraRefreshPhase,
};
use crate::jobs::wsf_job_json_provider::WsfJobJsonProvider;
use js_json_text::{Json, Kind};

#[derive(Clone, Copy)]
pub(crate) struct Node(usize);

enum Value {
    Null,
    Bool(bool),
    Number(f64),
    String(String),
    Array(Vec<Node>),
    Object(HashMap<String, Node>),
}

#[derive(Default)]
pub(crate) struct Fixture {
    values: Vec<Value>,
}

impl Fixture {
    /// Store one decoded fixture value.
    fn push(&mut self, value: Value) -> Node {
        let node = Node(self.values.len());
        self.values.push(value);
        node
    }

    /// Store one explicit JSON null.
    pub(crate) fn null(&mut self) -> Node {
        self.push(Value::Null)
    }

    /// Store one decoded boolean.
    pub(crate) fn bool(&mut self, value: bool) -> Node {
        self.push(Value::Bool(value))
    }

    /// Store one decoded number.
    pub(crate) fn number(&mut self, value: f64) -> Node {
        self.push(Value::Number(value))
    }

    /// Store one decoded string.
    pub(crate) fn string(&mut self, value: &str) -> Node {
        self.push(Value::String(value.to_owned()))
    }

    /// Store one dense array.
    pub(crate) fn array(&mut self, values: Vec<Node>) -> Node {
        self.push(Value::Array(values))
    }

    /// Store one own-field-only object.
    pub(crate) fn object(&mut self, fields: Vec<(&str, Node)>) -> Node {
        self.push(Value::Object(
            fields
                .into_iter()
                .map(|(name, value)| (name.to_owned(), value))
                .collect(),
        ))
    }
}

impl Json for Fixture {
    type Node = Node;

    /// Expose one decoded JSON kind.
    fn kind(&self, node: Self::Node) -> Kind<'_> {
        match &self.values[node.0] {
            Value::Null => Kind::Null,
            Value::Bool(value) => Kind::Bool(*value),
            Value::Number(value) => Kind::Number(*value),
            Value::String(value) => Kind::String(value),
            Value::Array(_) => Kind::Array,
            Value::Object(_) => Kind::Object,
        }
    }

    /// Read one own object field.
    fn field(&self, node: Self::Node, name: &str) -> Option<Self::Node> {
        match &self.values[node.0] {
            Value::Object(fields) => fields.get(name).copied(),
            _ => None,
        }
    }

    /// Return only dense array lengths.
    fn array_len(&self, node: Self::Node) -> Option<usize> {
        match &self.values[node.0] {
            Value::Array(values) => Some(values.len()),
            _ => None,
        }
    }

    /// Read one dense array element.
    fn array_item(&self, node: Self::Node, index: usize) -> Option<Self::Node> {
        match &self.values[node.0] {
            Value::Array(values) => values.get(index).copied(),
            _ => None,
        }
    }
}

#[derive(Default)]
pub(crate) struct Parser {
    documents: VecDeque<(Fixture, Node)>,
    syntax_failure: bool,
}

impl Parser {
    /// Queue one syntax-valid decoded document.
    pub(crate) fn push(&mut self, json: Fixture, root: Node) {
        self.documents.push_back((json, root));
    }
}

impl WsfJobJsonParser for Parser {
    type Error = &'static str;
    type Node = Node;
    type View<'body> = Fixture;

    /// Return one scripted decoded view for the shared provider projection.
    fn decode<'body>(
        &mut self,
        _bytes: &'body [u8],
    ) -> Result<
        super::super::wsf_job_json_provider::WsfJobJsonDocument<Self::View<'body>>,
        Self::Error,
    > {
        // explicit malformed JSON is distinct from decoded null
        if self.syntax_failure {
            return Err("syntax");
        }
        let (json, root) = self.documents.pop_front().expect("parser fixture");
        Ok(super::super::wsf_job_json_provider::WsfJobJsonDocument::new(json, root))
    }
}

#[derive(Clone, Copy, Default)]
pub(crate) enum TransportScript {
    #[default]
    Success,
    Timeout,
    HttpFailure,
    Refuse,
}

#[derive(Default)]
pub(crate) struct Transport {
    pub(crate) urls: Vec<String>,
    script: TransportScript,
    pub(crate) scripts: VecDeque<TransportScript>,
}

impl WsfJobJsonAsyncTransport for Transport {
    type Error = &'static str;
    type BodyFuture =
        Ready<super::super::wsf_job_json_async_provider::WsfJobJsonAsyncBodyDelivery<Self::Error>>;
    type RequestFuture = Ready<
        super::super::wsf_job_json_async_provider::WsfJobJsonAsyncHeaderDelivery<
            Self::Error,
            Self::BodyFuture,
        >,
    >;

    /// Return one immediate successful response while retaining the exact physical URL.
    fn start_wsf_job_json_request(
        &mut self,
        request: super::super::wsf_json_provider::WsfJsonRequest,
    ) -> Result<Self::RequestFuture, Self::Error> {
        self.urls.push(request.url().to_owned());
        let script = self.scripts.pop_front().unwrap_or(self.script);
        // retain the actual phase that rejected this synthetic provider request
        if matches!(script, TransportScript::Refuse) {
            return Err("refused");
        }
        if matches!(script, TransportScript::Timeout) {
            return Ok(ready(
                super::super::wsf_job_json_async_provider::WsfJobJsonAsyncHeaderDelivery::Timeout,
            ));
        }
        let status = if matches!(script, TransportScript::HttpFailure) {
            503
        } else {
            200
        };
        Ok(ready(
            super::super::wsf_job_json_async_provider::WsfJobJsonAsyncHeaderDelivery::Response {
                status,
                body: ready(
                    super::super::wsf_job_json_async_provider::WsfJobJsonAsyncBodyDelivery::Bytes(
                        b"fixture".to_vec(),
                    ),
                ),
            },
        ))
    }
}

#[derive(Default)]
struct ConfiguredSource {
    calls: Cell<usize>,
    records: Vec<ConfiguredCameraRecord>,
}

impl WsfConfiguredCameraSource for ConfiguredSource {
    /// Transfer configured records once while recording the missing-response guard.
    fn configured_cameras(&mut self) -> Vec<ConfiguredCameraRecord> {
        self.calls.set(self.calls.get() + 1);
        std::mem::take(&mut self.records)
    }
}

#[derive(Default)]
struct Overrides {
    calls: Vec<String>,
    fail_at: Option<usize>,
    patches: HashMap<String, ConfiguredCameraRecord>,
}

impl WsfCameraOverrideAuthority for Overrides {
    type Error = &'static str;

    /// Return the configured save override or reject at one exact save cursor.
    fn camera_override(
        &mut self,
        camera_id: &str,
    ) -> Result<Option<ConfiguredCameraRecord>, Self::Error> {
        self.calls.push(camera_id.to_owned());
        // fail only after recording the attempted source save
        if self.fail_at == Some(self.calls.len()) {
            return Err("override unavailable");
        }
        Ok(self.patches.get(camera_id).cloned())
    }
}

/// Poll an immediately-ready synthetic async graph to completion.
fn block_on_ready<F: Future>(future: F) -> F::Output {
    let mut future = pin!(future);
    let mut context = Context::from_waker(Waker::noop());
    match future.as_mut().poll(&mut context) {
        Poll::Ready(output) => output,
        Poll::Pending => panic!("ready-only camera fixture unexpectedly pended"),
    }
}

/// Return the fixed timeout used by every synthetic request.
fn timeout() -> WsfJsonTimeout {
    WsfJsonTimeout::from_number(5_000.0)
}

/// Build one decoded null response.
fn null_document() -> (Fixture, Node) {
    let mut json = Fixture::default();
    let root = json.null();
    (json, root)
}

/// Build one present response with no feed rows.
fn empty_document() -> (Fixture, Node) {
    let mut json = Fixture::default();
    let rows = json.array(Vec::new());
    let root = json.object(vec![("FeedContentList", rows)]);
    (json, root)
}

/// Build one present provider row, including a removed terminal ID the source retains.
fn camera_document() -> (Fixture, Node) {
    let mut json = Fixture::default();
    let camera_id = json.number(9.0);
    let height = json.number(480.0);
    let image_url = json.string("https://images.test/9.jpg");
    let width = json.number(640.0);
    let active = json.bool(true);
    let latitude = json.number(47.6);
    let longitude = json.number(-122.3);
    let owner_name = json.string("fixture owner");
    let owner_url = json.string("https://owner.test");
    let title = json.string("Provider title");
    let camera = json.object(vec![
        ("CamID", camera_id),
        ("ImgHeight", height),
        ("ImgURL", image_url),
        ("ImgWidth", width),
        ("IsActive", active),
        ("Lat", latitude),
        ("Lon", longitude),
        ("CamOwner", owner_name),
        ("OwnerURL", owner_url),
        ("Title", title),
    ]);
    let terminal_id = json.number(19.0);
    let row = json.object(vec![("TerminalID", terminal_id), ("FerryCamera", camera)]);
    let rows = json.array(vec![row]);
    let root = json.object(vec![("FeedContentList", rows)]);
    (json, root)
}

/// Build one complete configured-only camera.
fn configured_record(id: &str, title: &str) -> ConfiguredCameraRecord {
    ConfiguredCameraRecord {
        car_capacity: CameraPatchField::Value(None),
        cars_to_boat: CameraPatchField::Value(None),
        id: id.to_owned(),
        image: CameraPatchField::Value(CameraImageRecord {
            height: 480.0,
            url: format!("https://images.test/{id}.jpg"),
            width: 640.0,
        }),
        is_active: CameraPatchField::Value(true),
        location: CameraPatchField::Value(CameraLocationRecord {
            latitude: 47.6,
            longitude: -122.3,
        }),
        order_from_terminal: CameraPatchField::Value(1),
        owner: CameraPatchField::Value(Some(CameraOwnerRecord {
            name: "fixture owner".to_owned(),
            url: WsfCameraOwnerUrl::Null,
        })),
        terminal_id: CameraPatchField::Value("7".to_owned()),
        title: CameraPatchField::Value(title.to_owned()),
    }
}

type TestAsyncError = WsfCameraRefreshAsyncError<
    WsfCameraRefreshProviderError<&'static str, &'static str>,
    WsfCameraModelCacheError<&'static str>,
>;

/// Run one bridge invocation with already-scripted provider and cache authorities.
fn run(
    document: (Fixture, Node),
    configured: &mut ConfiguredSource,
    cache: &mut WsfCameraModelCache,
    overrides: &mut Overrides,
) -> Result<WsfCameraRefreshResult, Box<TestAsyncError>> {
    let mut provider = WsfJobJsonProvider::new();
    let mut transport = Transport::default();
    let mut parser = Parser::default();
    parser.push(document.0, document.1);
    let result = {
        let client = WsfJobJsonAsyncClient::new(&mut provider, &mut transport, &mut parser);
        let provider = WsfCameraRefreshProvider::new(&client, "fake key", timeout());
        block_on_ready(refresh_wsf_cameras_async(
            &provider, configured, cache, overrides,
        ))
        .map(|outcome| {
            assert!(outcome.unavailable.is_none());
            assert!(!outcome.provider_status.offline());
            outcome.result
        })
        .map_err(Box::new)
    };
    assert_eq!(
        transport.urls,
        ["https://www.wsdot.wa.gov/ferries/vesselwatch/Cameras.ashx?apiaccesscode=fake%20key"]
    );
    result
}

/// Keep decoded null distinct from a present response with zero provider rows.
#[test]
fn missing_response_skips_configured_while_present_empty_runs_it() {
    let mut missing_configured = ConfiguredSource {
        calls: Cell::new(0),
        records: vec![configured_record("fyi-missing", "Missing")],
    };
    let mut missing_cache = WsfCameraModelCache::new();
    let mut missing_overrides = Overrides::default();
    assert_eq!(
        run(
            null_document(),
            &mut missing_configured,
            &mut missing_cache,
            &mut missing_overrides,
        )
        .expect("null response is a source skip"),
        WsfCameraRefreshResult::SkippedNoResponse
    );
    assert_eq!(missing_configured.calls.get(), 0);
    assert!(missing_cache.is_empty());

    let mut empty_configured = ConfiguredSource {
        calls: Cell::new(0),
        records: vec![configured_record("fyi", "Present")],
    };
    let mut empty_cache = WsfCameraModelCache::new();
    let mut empty_overrides = Overrides::default();
    assert_eq!(
        run(
            empty_document(),
            &mut empty_configured,
            &mut empty_cache,
            &mut empty_overrides,
        )
        .expect("present empty response continues to configured cameras"),
        WsfCameraRefreshResult::Refreshed {
            cached_cameras: 1,
            configured_cameras: 1,
            terminal_ids: Vec::new(),
            wsf_cameras: 0,
        }
    );
    assert_eq!(empty_configured.calls.get(), 1);
    assert!(empty_cache.get("fyi").is_some());
}

/// Preserve provider-first configured order, both new saves, and no camera terminal filter.
#[test]
fn provider_and_configured_rows_use_exact_save_order() {
    let mut configured = ConfiguredSource {
        calls: Cell::new(0),
        records: vec![
            configured_record("not-configured", "Ignored"),
            configured_record("fyi-b", "B"),
            configured_record("fyi", "Exact"),
            configured_record("fyi-a", "A"),
        ],
    };
    let mut cache = WsfCameraModelCache::new();
    let mut reviewed = configured_record("9", "Reviewed title");
    reviewed.car_capacity = CameraPatchField::Absent;
    reviewed.cars_to_boat = CameraPatchField::Absent;
    reviewed.image = CameraPatchField::Absent;
    reviewed.is_active = CameraPatchField::Absent;
    reviewed.location = CameraPatchField::Absent;
    reviewed.order_from_terminal = CameraPatchField::Absent;
    reviewed.owner = CameraPatchField::Absent;
    reviewed.terminal_id = CameraPatchField::Absent;
    let mut overrides = Overrides {
        calls: Vec::new(),
        fail_at: None,
        patches: HashMap::from([("9".to_owned(), reviewed)]),
    };
    assert_eq!(
        run(
            camera_document(),
            &mut configured,
            &mut cache,
            &mut overrides,
        )
        .expect("refresh ordered camera rows"),
        WsfCameraRefreshResult::Refreshed {
            cached_cameras: 2,
            configured_cameras: 1,
            terminal_ids: vec!["19".to_owned()],
            wsf_cameras: 1,
        }
    );
    assert_eq!(overrides.calls, ["9", "9", "fyi", "fyi"]);
    let provider = cache.get("9").expect("provider Camera remains cached");
    let provider = provider
        .complete_record()
        .expect("complete provider Camera");
    assert_eq!(provider.terminal_id, "19");
    assert_eq!(provider.title, "Reviewed title");
    assert!(cache.get("not-configured").is_none());
    assert!(cache.get("fyi-a").is_none());
    assert!(cache.get("fyi-b").is_none());
    let ids = cache
        .ordered_handles()
        .iter()
        .map(WsfCameraHandle::id)
        .collect::<Vec<_>>();
    println!(
        "TRACE [\"camera-refresh-composition\",[{:?},{:?},{:?},{:?}]]",
        ids, overrides.calls, provider.terminal_id, provider.title
    );
}

/// Retain the accepted created-save phase and preincrement progress cursors.
#[test]
fn override_failure_preserves_created_save_cursor() {
    let mut configured = ConfiguredSource::default();
    let mut cache = WsfCameraModelCache::new();
    let mut overrides = Overrides {
        calls: Vec::new(),
        fail_at: Some(2),
        patches: HashMap::new(),
    };
    let error = *run(
        camera_document(),
        &mut configured,
        &mut cache,
        &mut overrides,
    )
    .expect_err("second new-camera save must reject");
    assert_eq!(error.phase, WsfCameraRefreshPhase::CreatedWsfSave);
    assert_eq!(error.processed_wsf_cameras, 0);
    assert_eq!(error.processed_configured_cameras, 0);
    match error.source {
        WsfCameraRefreshAsyncSource::Cache(WsfCameraModelCacheError::Override(
            "override unavailable",
        )) => {}
        _ => panic!("created-save rejection must retain the cache override category"),
    }
    assert_eq!(configured.calls.get(), 0);
    assert!(cache.get("9").is_some());
}

/// Surface valid JSON with an invalid camera job shape before cache mutation.
#[test]
fn invalid_camera_shape_is_a_provider_phase_error() {
    let mut json = Fixture::default();
    let root = json.array(Vec::new());
    let mut configured = ConfiguredSource::default();
    let mut cache = WsfCameraModelCache::new();
    let mut overrides = Overrides::default();
    let error = *run((json, root), &mut configured, &mut cache, &mut overrides)
        .expect_err("invalid job shape must not become no response");
    assert_eq!(error.phase, WsfCameraRefreshPhase::FetchCameras);
    assert_eq!(error.processed_wsf_cameras, 0);
    assert_eq!(error.processed_configured_cameras, 0);
    match error.source {
        WsfCameraRefreshAsyncSource::Provider(WsfCameraRefreshProviderError::InvalidShape {
            status,
            ..
        }) => assert!(!status.offline()),
        _ => panic!("invalid shape must retain the provider category"),
    }
    assert_eq!(configured.calls.get(), 0);
    assert!(cache.is_empty());
}

/// Verify actual timeout, HTTP, syntax, and start refusal evidence survives a source skip.
#[test]
fn unavailable_camera_refresh_retains_actual_source_failure() {
    use crate::jobs::wsf_job_json_async_provider::{
        WsfJobJsonAsyncBodyFailure, WsfJobJsonAsyncSourceFailure,
    };
    use crate::jobs::wsf_json_provider::{WsfJsonHeaderFailure, WsfJsonStartError};
    // every unavailable response keeps configured work unstarted
    for (script, syntax) in [
        (TransportScript::Timeout, false),
        (TransportScript::HttpFailure, false),
        (TransportScript::Success, true),
        (TransportScript::Refuse, false),
    ] {
        let mut common = WsfJobJsonProvider::new();
        let mut transport = Transport {
            script,
            ..Default::default()
        };
        let mut parser = Parser {
            syntax_failure: syntax,
            ..Default::default()
        };
        let client = WsfJobJsonAsyncClient::new(&mut common, &mut transport, &mut parser);
        let provider = WsfCameraRefreshProvider::new(&client, "fake key", timeout());
        let mut configured = ConfiguredSource::default();
        let mut cache = WsfCameraModelCache::new();
        let mut overrides = Overrides::default();
        let outcome = block_on_ready(refresh_wsf_cameras_async(
            &provider,
            &mut configured,
            &mut cache,
            &mut overrides,
        ))
        .expect("source fallback");
        assert_eq!(outcome.result, WsfCameraRefreshResult::SkippedNoResponse);
        match (script, syntax, outcome.unavailable) {
            (
                TransportScript::Timeout,
                false,
                Some(WsfJobJsonAsyncSourceFailure::Header(WsfJsonHeaderFailure::Timeout)),
            ) => {}
            (
                TransportScript::HttpFailure,
                false,
                Some(WsfJobJsonAsyncSourceFailure::Body(WsfJobJsonAsyncBodyFailure::Http {
                    status: 503,
                    ..
                })),
            ) => {}
            (
                TransportScript::Success,
                true,
                Some(WsfJobJsonAsyncSourceFailure::Body(WsfJobJsonAsyncBodyFailure::Decode(
                    "syntax",
                ))),
            ) => {}
            (
                TransportScript::Refuse,
                false,
                Some(WsfJobJsonAsyncSourceFailure::Start(WsfJsonStartError::Transport("refused"))),
            ) => {}
            _ => panic!("source failure evidence changed"),
        }
        assert_eq!(configured.calls.get(), 0);
        assert!(cache.is_empty());
    }
}
