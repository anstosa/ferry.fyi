//! public terminal dock projection and get-route response decisions

extern crate alloc;

use alloc::{boxed::Box, collections::BTreeMap, string::String};

use crate::contract::{HttpMethod, Terminal, TerminalPoint, WsfStatus};

/// optional dock storage result behind the public fallback boundary
#[derive(Clone, Debug, PartialEq)]
pub enum TerminalDockReadOutcome {
    Completed(BTreeMap<String, TerminalPoint>),
    Failed,
}

impl TerminalDockReadOutcome {
    /// hide optional dock storage failures behind an empty override set
    fn into_docks(self) -> BTreeMap<String, TerminalPoint> {
        match self {
            Self::Completed(docks) => docks,
            Self::Failed => BTreeMap::new(),
        }
    }
}

/// overlay terminal and nested mate docks without mutating the source value
pub fn apply_terminal_docks(
    terminal: &Terminal,
    docks: &BTreeMap<String, TerminalPoint>,
) -> Terminal {
    let mut projected = terminal.clone();
    // replace only the public map coordinates for an admitted dock
    if let Some(dock) = docks.get(&terminal.id) {
        projected.location.latitude = dock.latitude;
        projected.location.longitude = dock.longitude;
    }
    // preserve mate omission while recursively projecting each present mate
    if let Some(mates) = &terminal.mates {
        projected.mates = Some(
            mates
                .iter()
                .map(|mate| apply_terminal_docks(mate, docks))
                .collect(),
        );
    }
    projected
}

/// assemble the public keyed directory with optional dock fallback
pub fn assemble_public_terminals(
    terminals: BTreeMap<String, Terminal>,
    dock_outcome: TerminalDockReadOutcome,
) -> BTreeMap<String, Terminal> {
    let docks = dock_outcome.into_docks();
    // retain every directory key while projecting its detached terminal
    terminals
        .into_iter()
        .map(|(key, terminal)| (key, apply_terminal_docks(&terminal, &docks)))
        .collect()
}

/// exact public service result for one terminal lookup
#[derive(Clone, Debug, PartialEq)]
pub enum PublicTerminalResult {
    Available { terminal: Box<Terminal> },
    NotFound,
    Warming,
}

/// project one model lookup using optional docks and current readiness
pub fn classify_public_terminal(
    terminal: Option<Terminal>,
    dock_outcome: TerminalDockReadOutcome,
    service_status: WsfStatus,
) -> PublicTerminalResult {
    match terminal {
        Some(terminal) => {
            let docks = dock_outcome.into_docks();
            PublicTerminalResult::Available {
                terminal: Box::new(apply_terminal_docks(&terminal, &docks)),
            }
        }
        None if service_status.core_ready == Some(true) => PublicTerminalResult::NotFound,
        None => PublicTerminalResult::Warming,
    }
}

/// completed directory read or one private rejected model effect
#[derive(Clone, Debug, PartialEq)]
pub enum TerminalDirectoryReadOutcome {
    Completed(BTreeMap<String, Terminal>),
    Failed,
}

/// completed detail read or one private rejected model effect
#[derive(Clone, Debug, PartialEq)]
pub enum TerminalDetailReadOutcome {
    Completed(PublicTerminalResult),
    Failed,
}

/// exact error values returned by the ordinary api boundary
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TerminalErrorBody {
    InternalError,
    ResourceNotFound,
}

impl TerminalErrorBody {
    /// return the exact public error field value
    pub const fn value(self) -> &'static str {
        match self {
            Self::InternalError => "internal_error",
            Self::ResourceNotFound => "resource_not_found",
        }
    }
}

/// exact availability status returned by the terminal detail route
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TerminalStatusBody {
    Warming,
}

impl TerminalStatusBody {
    /// return the exact public status field value
    pub const fn value(self) -> &'static str {
        match self {
            Self::Warming => "warming",
        }
    }
}

/// typed body admitted inside the ordinary api envelope
#[derive(Clone, Debug, PartialEq)]
pub enum TerminalResponseBody {
    Directory(BTreeMap<String, Terminal>),
    Error(TerminalErrorBody),
    Status(TerminalStatusBody),
    Terminal(Box<Terminal>),
}

/// preserve the current wrapper and error-handler field ordering boundaries
#[derive(Clone, Debug, PartialEq)]
pub enum TerminalApiEnvelope {
    Route {
        wsf_status: WsfStatus,
        body: TerminalResponseBody,
    },
    ErrorHandler {
        body: TerminalResponseBody,
        wsf_status: WsfStatus,
    },
}

/// handler-adjacent metadata shared by the public terminal get routes
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct TerminalResponseMetadata {
    pub cache_control: &'static str,
    pub cdn_cache_control: &'static str,
    pub content_type: &'static str,
    pub status: u16,
    pub surrogate_control: &'static str,
    pub x_robots_tag: Option<&'static str>,
}

/// one transport-neutral public terminal response
#[derive(Clone, Debug, PartialEq)]
pub struct TerminalResponse {
    pub envelope: TerminalApiEnvelope,
    pub metadata: TerminalResponseMetadata,
}

impl TerminalResponse {
    /// preserve express implicit head while retaining semantic response metadata
    pub const fn emits_body(&self, method: HttpMethod) -> bool {
        !matches!(method, HttpMethod::Head)
    }
}

/// map one public terminal directory through the ordinary api wrapper
pub fn handle_list_terminals(
    outcome: TerminalDirectoryReadOutcome,
    wsf_status: WsfStatus,
) -> TerminalResponse {
    match outcome {
        TerminalDirectoryReadOutcome::Completed(terminals) => route_response(
            200,
            TerminalResponseBody::Directory(terminals),
            wsf_status,
            None,
        ),
        TerminalDirectoryReadOutcome::Failed => failed_response(wsf_status),
    }
}

/// map one public terminal lookup through its route-specific states
pub fn handle_get_terminal(
    outcome: TerminalDetailReadOutcome,
    wsf_status: WsfStatus,
) -> TerminalResponse {
    match outcome {
        TerminalDetailReadOutcome::Completed(PublicTerminalResult::Available { terminal }) => {
            route_response(
                200,
                TerminalResponseBody::Terminal(terminal),
                wsf_status,
                None,
            )
        }
        TerminalDetailReadOutcome::Completed(PublicTerminalResult::Warming) => route_response(
            503,
            TerminalResponseBody::Status(TerminalStatusBody::Warming),
            wsf_status,
            Some("noindex, noarchive"),
        ),
        TerminalDetailReadOutcome::Completed(PublicTerminalResult::NotFound) => route_response(
            404,
            TerminalResponseBody::Error(TerminalErrorBody::ResourceNotFound),
            wsf_status,
            Some("noindex, noarchive"),
        ),
        TerminalDetailReadOutcome::Failed => failed_response(wsf_status),
    }
}

/// build one response produced by a registered terminal route
fn route_response(
    status: u16,
    body: TerminalResponseBody,
    wsf_status: WsfStatus,
    x_robots_tag: Option<&'static str>,
) -> TerminalResponse {
    TerminalResponse {
        envelope: TerminalApiEnvelope::Route { wsf_status, body },
        metadata: metadata(status, x_robots_tag),
    }
}

/// hide one rejected model effect behind the shared error handler
fn failed_response(wsf_status: WsfStatus) -> TerminalResponse {
    TerminalResponse {
        envelope: TerminalApiEnvelope::ErrorHandler {
            body: TerminalResponseBody::Error(TerminalErrorBody::InternalError),
            wsf_status,
        },
        metadata: metadata(500, Some("noindex, noarchive")),
    }
}

/// bind ordinary live-api response metadata
const fn metadata(status: u16, x_robots_tag: Option<&'static str>) -> TerminalResponseMetadata {
    TerminalResponseMetadata {
        cache_control: "no-store",
        cdn_cache_control: "no-store",
        content_type: "application/json; charset=utf-8",
        status,
        surrogate_control: "no-store",
        x_robots_tag,
    }
}
