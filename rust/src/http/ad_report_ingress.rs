//! bind sealed report ingress to the existing private report application and wire owners.

use crate::api::{
    ad_report_application::{
        AdReportApplicationEffects, AdReportRateLimitOwner, AdReportTaskOwner,
    },
    ad_report_route_wire::{
        AdReportWireDispatch, dispatch_ad_report_post_wire, dispatch_ad_report_static_wire,
        dispatch_legacy_ad_report_wire,
    },
    ad_report_service::{AdReportServiceEffects, AdReportServiceError},
    ad_report_surface::{
        AdReportJsonParserFailure, AdReportJsonStage, AdReportParsedJsonBody, AdReportRequest,
        AdReportTokenInput,
    },
    public_schedule_json::ScheduleWireError,
};

use super::{
    body_decode_stream::{BodyDecoder, DecodeFailure},
    body_policy::{BodyMeta, BodyProfile, ContentCoding},
    bounded_body_buffer::AcceptedBodyRepresentation,
    buffered_response_writer::BufferedResponseSink,
    framed_request_body::{
        BodyErrorOutput, BodyOutputReadiness, FramedRequestBody, RequestBodyFailure,
        RequestBodyFrame,
    },
    ingress_body_error::{EarlyBodyError, plan_early_body_error, plan_early_body_refusal},
    ingress_body_handoff::{
        BodyErrorBoundary, BodyParserOwner, IngressBodyAdmission, IngressBodyPlan,
        IngressBodyRefusal, prepare_body,
    },
    ingress_dispatch::{
        ApiErrorBoundary, BoundIngress, IngressBody, IngressMount, mounted_path, route_path_eq,
    },
    router_options::{BoundRouterOptions, RouterOptionsMethods},
    web_body_error_application::select_report_default_error,
};

/// the report registration retained by one sealed top-level selection.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AdReportIngressRouteKind {
    Static,
    ReportData,
    ReportExport,
}

/// a body-free legacy registration ready for the existing wire owner.
pub struct LegacyAdReportIngressRoute<'head, 'request> {
    ingress: &'head BoundIngress<'request>,
    path: &'static str,
}

impl LegacyAdReportIngressRoute<'_, '_> {
    /// execute only the source legacy router selected by this sealed ingress.
    pub fn execute(
        self,
    ) -> Result<AdReportWireDispatch<core::convert::Infallible>, ScheduleWireError> {
        dispatch_legacy_ad_report_wire(legacy_report_request(self.ingress, self.path))
    }
}

/// a body-free modern asset registration ready for the existing wire owner.
pub struct StaticAdReportIngressRoute<'head, 'request> {
    ingress: &'head BoundIngress<'request>,
    path: &'static str,
}

impl StaticAdReportIngressRoute<'_, '_> {
    /// execute only the source modern static router selected by this sealed ingress.
    pub fn execute(
        self,
    ) -> Result<AdReportWireDispatch<core::convert::Infallible>, ScheduleWireError> {
        dispatch_ad_report_static_wire(modern_report_request(self.ingress, self.path))
    }
}

/// an automatic OPTIONS terminal still owned by the installed router runtime.
pub struct AdReportAutomaticOptions<'head, 'request> {
    ingress: &'head BoundIngress<'request>,
    methods: RouterOptionsMethods,
}

impl<'head, 'request> AdReportAutomaticOptions<'head, 'request> {
    /// return the exact sealed head without synthesizing an OPTIONS response.
    pub const fn ingress(&self) -> &'head BoundIngress<'request> {
        self.ingress
    }
}

/// one exact report POST registration awaiting its selected JSON parser result.
pub struct AdReportPostIngressRoute<'head, 'request> {
    ingress: &'head BoundIngress<'request>,
    kind: AdReportIngressRouteKind,
    path: &'static str,
}

impl<'head, 'request> AdReportPostIngressRoute<'head, 'request> {
    /// identify the selected data or export registration.
    pub const fn kind(&self) -> AdReportIngressRouteKind {
        self.kind
    }

    /// return the sealed ingress used for body admission and framing.
    pub const fn ingress(&self) -> &'head BoundIngress<'request> {
        self.ingress
    }

    /// start framing only within this exact report route's parser owner.
    pub fn prepare_body<D: BodyDecoder>(
        self,
        meta: BodyMeta<'request>,
        make_decoder: impl FnOnce(ContentCoding) -> Result<D, DecodeFailure>,
    ) -> Result<
        AdReportPostPreparation<'head, 'request, D>,
        BoundAdReportPostFailure<'head, 'request>,
    > {
        let IngressBodyPlan::Immediate(capability) = prepare_body(self.ingress.selection()) else {
            return Err(self.fail(AdReportIngressBodyBindError::InconsistentSelection));
        };
        // prove the selected nested parser before any body bytes can be consumed
        if capability.profile() != BodyProfile::AdReportJson
            || capability.parser_owner() != BodyParserOwner::AdReportRoute
            || capability.error_boundary() != BodyErrorBoundary::OuterDefault
        {
            return Err(self.fail(AdReportIngressBodyBindError::InconsistentSelection));
        }
        match capability.admit(meta) {
            IngressBodyAdmission::Unselected {
                profile: BodyProfile::AdReportJson,
                parser_owner: BodyParserOwner::AdReportRoute,
                error_boundary: BodyErrorBoundary::OuterDefault,
            } => Ok(AdReportPostPreparation::Complete(BoundAdReportPost {
                route: self,
                representation: None,
                charset: None,
            })),
            IngressBodyAdmission::Unselected { .. } => {
                Err(self.fail(AdReportIngressBodyBindError::InconsistentSelection))
            }
            IngressBodyAdmission::Read(budget) => {
                // retain the original route even when codec initialization fails
                let reader = match FramedRequestBody::new(budget, make_decoder) {
                    Ok(reader) => reader,
                    Err(failure) => {
                        return Err(self.fail(AdReportIngressBodyBindError::Read(failure)));
                    }
                };
                Ok(AdReportPostPreparation::Read(BoundAdReportPostReader {
                    route: self,
                    reader,
                    charset: meta.charset,
                }))
            }
            IngressBodyAdmission::Refused(refusal) => {
                Err(self.fail(AdReportIngressBodyBindError::Refused(refusal)))
            }
        }
    }

    /// Keep the exact selected route with its original body failure.
    fn fail(
        self,
        error: AdReportIngressBodyBindError,
    ) -> BoundAdReportPostFailure<'head, 'request> {
        BoundAdReportPostFailure { route: self, error }
    }
}

/// keep one selected POST route with its exact reader or completed representation.
pub enum AdReportPostPreparation<'head, 'request, D> {
    Read(BoundAdReportPostReader<'head, 'request, D>),
    Complete(BoundAdReportPost<'head, 'request>),
}

/// the exact selected report ingress owns every frame until transport completion.
pub struct BoundAdReportPostReader<'head, 'request, D> {
    route: AdReportPostIngressRoute<'head, 'request>,
    reader: FramedRequestBody<D>,
    charset: Option<&'request str>,
}

impl<'head, 'request, D: BodyDecoder> BoundAdReportPostReader<'head, 'request, D> {
    /// consume the report reader on its first rejected frame
    pub fn frame(
        mut self,
        frame: RequestBodyFrame<'_>,
    ) -> Result<Self, BoundAdReportPostFailure<'head, 'request>> {
        // the underlying reader keeps the exact failure without retaining partial bytes
        if self.reader.frame(frame).is_err() {
            return Err(self.interrupted());
        }
        Ok(self)
    }

    /// complete framing before granting the exact route access to the representation.
    pub fn end(
        self,
    ) -> Result<BoundAdReportPost<'head, 'request>, BoundAdReportPostFailure<'head, 'request>> {
        let Self {
            route,
            reader,
            charset,
        } = self;
        // retain the selected owner when transport or codec completion fails
        let representation = match reader.end() {
            Ok(representation) => representation,
            Err(failure) => return Err(route.fail(AdReportIngressBodyBindError::Read(failure))),
        };
        let accepted = representation.accepted();
        // retain the nested parser's exact owner and verified representation length
        if accepted.profile != BodyProfile::AdReportJson
            || accepted.parser_owner != BodyParserOwner::AdReportRoute
            || accepted.error_boundary != BodyErrorBoundary::OuterDefault
            || accepted.bytes != representation.bytes().len()
        {
            return Err(route.fail(AdReportIngressBodyBindError::InconsistentSelection));
        }
        Ok(BoundAdReportPost {
            route,
            representation: Some(representation),
            charset,
        })
    }

    /// preserve the original framing failure without parsing or calling the report owner.
    pub fn interrupted(self) -> BoundAdReportPostFailure<'head, 'request> {
        self.route.fail(AdReportIngressBodyBindError::Read(
            self.reader.interrupted(),
        ))
    }
}

/// A refused or interrupted report body retains its original ingress for the outer error owner.
pub struct BoundAdReportPostFailure<'head, 'request> {
    route: AdReportPostIngressRoute<'head, 'request>,
    error: AdReportIngressBodyBindError,
}

impl BoundAdReportPostFailure<'_, '_> {
    /// Observe the retained ingress without reopening report dispatch.
    pub const fn ingress(&self) -> &BoundIngress<'_> {
        self.route.ingress()
    }

    /// expose the diagnostic without permitting response reclassification
    pub const fn error(&self) -> AdReportIngressBodyBindError {
        self.error
    }

    /// write production nested parser refusals only after writable drain
    pub fn settle<S: BufferedResponseSink>(
        self,
        readiness: BodyOutputReadiness,
        sink: &mut S,
    ) -> Result<BodyErrorOutput<Self>, S::Error> {
        // lost output cannot retain a response token
        if readiness == BodyOutputReadiness::TransportUnowned {
            return Ok(BodyErrorOutput::TransportUnowned);
        }
        let ingress = self.route.ingress;
        let head = ingress.request();
        let error = match self.error {
            AdReportIngressBodyBindError::Refused(refusal) => {
                plan_early_body_refusal(head.method, head.target, refusal)
            }
            AdReportIngressBodyBindError::Read(RequestBodyFailure::Decode(failure)) => {
                plan_early_body_error(head.method, head.target, failure)
            }
            _ => return Ok(BodyErrorOutput::Handoff(self)),
        };
        let EarlyBodyError::OuterDefault { status } = error else {
            return Ok(BodyErrorOutput::Handoff(self));
        };
        let Some(response) = select_report_default_error(ingress, status) else {
            return Ok(BodyErrorOutput::Handoff(self));
        };
        let Some(drained) = readiness.drained() else {
            return Ok(BodyErrorOutput::AwaitDrain(self));
        };
        response.write(drained, None, sink)?;
        Ok(BodyErrorOutput::Written)
    }
}

impl std::fmt::Debug for BoundAdReportPostFailure<'_, '_> {
    /// Report only the detail-free failure and never the original request fields.
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("BoundAdReportPostFailure")
            .field("error", &self.error)
            .finish_non_exhaustive()
    }
}

/// one complete report request with no separately supplied route or body proof.
pub struct BoundAdReportPost<'head, 'request> {
    route: AdReportPostIngressRoute<'head, 'request>,
    representation: Option<AcceptedBodyRepresentation>,
    charset: Option<&'request str>,
}

impl<'head, 'request> BoundAdReportPost<'head, 'request> {
    /// lend the original selected ingress for response metadata.
    pub const fn ingress(&self) -> &'head BoundIngress<'request> {
        self.route.ingress
    }

    /// decode once, then execute the retained application, limiter, and wire policy.
    pub(super) async fn execute<O, L, P>(
        self,
        parser: &mut P,
        effects: &mut AdReportApplicationEffects<O, L>,
    ) -> Result<
        AdReportWireDispatch<AdReportServiceError<<O::Source as AdReportServiceEffects>::Error>>,
        AdReportPostIngressError,
    >
    where
        O: AdReportTaskOwner,
        L: AdReportRateLimitOwner,
        P: AdReportIngressJsonParser,
    {
        let request = modern_report_request(self.route.ingress, self.route.path);
        match self.representation {
            None => {
                dispatch_post_stage(
                    request,
                    AdReportJsonStage::Parsed(AdReportParsedJsonBody::Other),
                    effects,
                )
                .await
            }
            Some(body) => {
                let (_accepted, bytes) = body.into_parts();
                let charset = self
                    .charset
                    .filter(|label| !label.is_empty())
                    .unwrap_or("utf-8");
                // express turns admitted empty utf-8 into an object with no report token
                if bytes.is_empty() && charset.eq_ignore_ascii_case("utf-8") {
                    return dispatch_post_stage(
                        request,
                        AdReportJsonStage::Parsed(AdReportParsedJsonBody::ObjectLike {
                            token: AdReportTokenInput::Other,
                        }),
                        effects,
                    )
                    .await;
                }
                // the installed parser owns the only JSON syntax pass over complete bytes
                match parser.decode(AdReportJsonInput {
                    bytes: &bytes,
                    charset,
                }) {
                    Ok(decoded) => {
                        dispatch_post_stage(
                            request,
                            AdReportJsonStage::Parsed(decoded.parsed_body()),
                            effects,
                        )
                        .await
                    }
                    Err(failure) => {
                        dispatch_post_stage(request, AdReportJsonStage::Rejected(failure), effects)
                            .await
                    }
                }
            }
        }
    }
}

/// one top-level report resolution without handler or limiter effects.
pub enum AdReportIngressResolution<'head, 'request> {
    NotSelected,
    InconsistentSelection,
    AutomaticOptions(AdReportAutomaticOptions<'head, 'request>),
    Legacy(LegacyAdReportIngressRoute<'head, 'request>),
    Static(StaticAdReportIngressRoute<'head, 'request>),
    Post(AdReportPostIngressRoute<'head, 'request>),
}

/// refuse body state that is absent, belongs elsewhere, or still needs reading.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AdReportIngressBodyBindError {
    InconsistentSelection,
    Refused(IngressBodyRefusal),
    Read(RequestBodyFailure),
}

/// a parser-owned view of one already decoded report JSON representation.
pub trait AdReportIngressDecodedJson {
    /// project only the top-level object and token shape used by the source handlers.
    fn parsed_body(&self) -> AdReportParsedJsonBody<'_>;
}

/// present only the complete representation and its effective parser label
pub struct AdReportJsonInput<'body> {
    pub bytes: &'body [u8],
    pub charset: &'body str,
}

/// the installed physical JSON parser for complete admitted report bytes.
pub trait AdReportIngressJsonParser {
    type Decoded<'body>: AdReportIngressDecodedJson
    where
        Self: 'body;

    /// decode strict json with the original case-insensitive charset
    ///
    /// treat decoded empty text as an empty object and do not retain its raw token
    fn decode<'body>(
        &'body mut self,
        input: AdReportJsonInput<'body>,
    ) -> Result<Self::Decoded<'body>, AdReportJsonParserFailure>;
}

/// fail closed before parser effects or retain the existing wire serialization failure.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AdReportPostIngressError {
    Wire(ScheduleWireError),
}

/// resolve only the two sealed top-level report mounts.
pub fn resolve_ad_report_ingress<'head, 'request>(
    ingress: &'head BoundIngress<'request>,
) -> AdReportIngressResolution<'head, 'request> {
    let selection = ingress.selection();
    let request = ingress.request();
    match selection.mount {
        IngressMount::LegacyAdReport => {
            // reject any body or error policy not produced for the legacy mount
            if selection.body != IngressBody::None
                || selection.api_error_boundary != ApiErrorBoundary::None
            {
                return AdReportIngressResolution::InconsistentSelection;
            }
            let Some(path) = legacy_path(request.target) else {
                return AdReportIngressResolution::InconsistentSelection;
            };
            // keep automatic options outside the get handler and its private headers
            if request.method == "OPTIONS" {
                return AdReportIngressResolution::AutomaticOptions(AdReportAutomaticOptions {
                    ingress,
                    methods: RouterOptionsMethods::GetHead,
                });
            }
            // the pure selector admits only GET and implicit HEAD here
            if !matches!(request.method, "GET" | "HEAD") || request.hostname.is_none() {
                return AdReportIngressResolution::InconsistentSelection;
            }
            AdReportIngressResolution::Legacy(LegacyAdReportIngressRoute { ingress, path })
        }
        IngressMount::AdReport => {
            // every report route sits outside the ordinary API error boundary
            if selection.api_error_boundary != ApiErrorBoundary::None {
                return AdReportIngressResolution::InconsistentSelection;
            }
            let Some((kind, path)) = modern_path(request.target) else {
                return AdReportIngressResolution::InconsistentSelection;
            };
            // preserve automatic OPTIONS without calling a GET or POST handler
            if request.method == "OPTIONS" && selection.body == IngressBody::None {
                let methods = match kind {
                    AdReportIngressRouteKind::Static => RouterOptionsMethods::GetHead,
                    AdReportIngressRouteKind::ReportData
                    | AdReportIngressRouteKind::ReportExport => RouterOptionsMethods::Post,
                };
                return AdReportIngressResolution::AutomaticOptions(AdReportAutomaticOptions {
                    ingress,
                    methods,
                });
            }
            match kind {
                AdReportIngressRouteKind::Static
                    if matches!(request.method, "GET" | "HEAD")
                        && selection.body == IngressBody::None =>
                {
                    AdReportIngressResolution::Static(StaticAdReportIngressRoute { ingress, path })
                }
                AdReportIngressRouteKind::ReportData | AdReportIngressRouteKind::ReportExport
                    if request.method == "POST" && selection.body == IngressBody::AdReportJson =>
                {
                    AdReportIngressResolution::Post(AdReportPostIngressRoute {
                        ingress,
                        kind,
                        path,
                    })
                }
                AdReportIngressRouteKind::Static
                | AdReportIngressRouteKind::ReportData
                | AdReportIngressRouteKind::ReportExport => {
                    AdReportIngressResolution::InconsistentSelection
                }
            }
        }
        _ => AdReportIngressResolution::NotSelected,
    }
}

/// An owned legacy or modern static route can execute only its selected source handler.
pub struct OwnedAdReportStatic<'request> {
    ingress: BoundIngress<'request>,
    path: &'static str,
    legacy: bool,
}

impl<'request> OwnedAdReportStatic<'request> {
    /// Preserve the original head while executing the exact body-free owner.
    pub fn execute(
        self,
    ) -> (
        BoundIngress<'request>,
        Result<AdReportWireDispatch<core::convert::Infallible>, ScheduleWireError>,
    ) {
        let dispatch = if self.legacy {
            dispatch_legacy_ad_report_wire(legacy_report_request(&self.ingress, self.path))
        } else {
            dispatch_ad_report_static_wire(modern_report_request(&self.ingress, self.path))
        };
        (self.ingress, dispatch)
    }
}

/// use the sealed writer without opening the selected get or post handler
pub type OwnedAdReportAutomaticOptions<'request> = BoundRouterOptions<'request>;

/// An owned POST selection holds the exact route descriptor until its one reader is created.
pub struct OwnedAdReportPostRoute<'request> {
    ingress: BoundIngress<'request>,
    descriptor: Option<(AdReportIngressRouteKind, &'static str)>,
}

impl<'request> OwnedAdReportPostRoute<'request> {
    /// Inspect the retained registration without claiming its body a second time.
    pub const fn kind(&self) -> Option<AdReportIngressRouteKind> {
        match self.descriptor {
            Some((kind, _)) => Some(kind),
            None => None,
        }
    }

    /// Inspect the exact original head retained by this selection.
    pub const fn ingress(&self) -> &BoundIngress<'request> {
        &self.ingress
    }

    /// Open the one previously selected POST reader without re-running route selection.
    pub fn prepare_body<D: BodyDecoder>(
        &mut self,
        meta: BodyMeta<'request>,
        make_decoder: impl FnOnce(ContentCoding) -> Result<D, DecodeFailure>,
    ) -> Option<
        Result<AdReportPostPreparation<'_, 'request, D>, BoundAdReportPostFailure<'_, 'request>>,
    > {
        // take the private descriptor before the reader can observe any frame
        let (kind, path) = self.descriptor.take()?;
        Some(
            AdReportPostIngressRoute {
                ingress: &self.ingress,
                kind,
                path,
            }
            .prepare_body(meta, make_decoder),
        )
    }
}

/// Root-owned ingress selection retains every exact application owner without redispatch.
pub enum OwnedAdReportIngressResolution<'request> {
    NotSelected(BoundIngress<'request>),
    InconsistentSelection(BoundIngress<'request>),
    AutomaticOptions(OwnedAdReportAutomaticOptions<'request>),
    Static(OwnedAdReportStatic<'request>),
    Post(OwnedAdReportPostRoute<'request>),
}

/// Consume one sealed ingress and preserve the exact descriptor produced by canonical selection.
pub fn resolve_owned_ad_report_ingress<'request>(
    ingress: BoundIngress<'request>,
) -> OwnedAdReportIngressResolution<'request> {
    use OwnedAdReportIngressResolution as Owned;
    // inspect the exact selected route once, then move its sealed ingress with that descriptor
    match resolve_ad_report_ingress(&ingress) {
        AdReportIngressResolution::NotSelected => Owned::NotSelected(ingress),
        AdReportIngressResolution::InconsistentSelection => Owned::InconsistentSelection(ingress),
        AdReportIngressResolution::AutomaticOptions(options) => {
            let methods = options.methods;
            Owned::AutomaticOptions(BoundRouterOptions::selected(ingress, methods))
        }
        AdReportIngressResolution::Legacy(route) => {
            let path = route.path;
            Owned::Static(OwnedAdReportStatic {
                ingress,
                path,
                legacy: true,
            })
        }
        AdReportIngressResolution::Static(route) => {
            let path = route.path;
            Owned::Static(OwnedAdReportStatic {
                ingress,
                path,
                legacy: false,
            })
        }
        AdReportIngressResolution::Post(route) => {
            let descriptor = Some((route.kind, route.path));
            Owned::Post(OwnedAdReportPostRoute {
                ingress,
                descriptor,
            })
        }
    }
}

/// call the exact existing POST wire owner and retain its nonterminal variants.
async fn dispatch_post_stage<O, L>(
    request: AdReportRequest<'_>,
    stage: AdReportJsonStage<'_>,
    effects: &mut AdReportApplicationEffects<O, L>,
) -> Result<
    AdReportWireDispatch<AdReportServiceError<<O::Source as AdReportServiceEffects>::Error>>,
    AdReportPostIngressError,
>
where
    O: AdReportTaskOwner,
    L: AdReportRateLimitOwner,
{
    dispatch_ad_report_post_wire(request, stage, effects)
        .await
        .map_err(AdReportPostIngressError::Wire)
}

/// build one legacy request after the sealed hostname gate has succeeded.
fn legacy_report_request<'request>(
    ingress: &BoundIngress<'request>,
    path: &'static str,
) -> AdReportRequest<'request> {
    let request = ingress.request();
    AdReportRequest {
        hostname: request
            .hostname
            .expect("sealed legacy report ingress retains hostname"),
        method: request.method,
        path,
    }
}

/// build one modern request whose existing route owner never inspects hostname.
fn modern_report_request<'request>(
    ingress: &BoundIngress<'request>,
    path: &'static str,
) -> AdReportRequest<'request> {
    let request = ingress.request();
    AdReportRequest {
        // the modern source handlers consume only method and mounted local path
        hostname: "",
        method: request.method,
        path,
    }
}

/// map a case-insensitive legacy alias to the exact existing wire path.
fn legacy_path(target: &str) -> Option<&'static str> {
    let pathname = report_pathname(target);
    // canonicalize only the two routes already selected by the legacy mount
    if route_path_eq(pathname, "/") {
        Some("/")
    // preserve the one declared script alias
    } else if route_path_eq(pathname, "/legacy-ad-report-redirect.js") {
        Some("/legacy-ad-report-redirect.js")
    } else {
        None
    }
}

/// map a mounted modern alias to the exact existing wire path and handler family.
fn modern_path(target: &str) -> Option<(AdReportIngressRouteKind, &'static str)> {
    // match the trimmed local url like the dispatcher and the nested express router
    let local_pathname = mounted_path(report_pathname(target), "/ad-reports")?;
    // inspect only the five source-declared modern registrations
    for (kind, local) in [
        (AdReportIngressRouteKind::Static, "/"),
        (AdReportIngressRouteKind::Static, "/report.css"),
        (AdReportIngressRouteKind::Static, "/report.js"),
        (AdReportIngressRouteKind::ReportData, "/report-data"),
        (AdReportIngressRouteKind::ReportExport, "/report-export"),
    ] {
        // preserve Express case and optional trailing-slash aliases
        if route_path_eq(local_pathname, local) {
            return Some((kind, local));
        }
    }
    None
}

/// compare only the path and never treat query text as part of a registration
fn report_pathname(target: &str) -> &str {
    target.split_once('?').map_or(target, |(path, _query)| path)
}

#[cfg(test)]
#[path = "ad_report_ingress_tests.rs"]
mod tests;
