//! Emit an already selected nested router's automatic OPTIONS response.

use super::{
    buffered_response_writer::{
        BufferedHeaderName as Name, BufferedHeaderValue as Value, BufferedResponseSink,
    },
    framed_request_body::{BodyErrorOutput, BodyOutputReadiness},
    ingress_dispatch::BoundIngress,
    rate_limit::Draft8Headers,
};

/// store only the fixed method sets offered by the selected nested routers
#[derive(Clone, Copy)]
pub(crate) enum RouterOptionsMethods {
    Delete,
    DeleteGetHead,
    DeleteGetHeadPost,
    DeleteGetHeadPut,
    DeletePut,
    GetHead,
    GetHeadPost,
    GetHeadPut,
    Post,
    Put,
}

impl RouterOptionsMethods {
    /// mirror the installed router's sorted distinct methods
    const fn allow(self) -> &'static str {
        match self {
            Self::Delete => "DELETE",
            Self::DeleteGetHead => "DELETE, GET, HEAD",
            Self::DeleteGetHeadPost => "DELETE, GET, HEAD, POST",
            Self::DeleteGetHeadPut => "GET, HEAD, PUT, DELETE",
            Self::DeletePut => "PUT, DELETE",
            Self::GetHead => "GET, HEAD",
            Self::GetHeadPost => "GET, HEAD, POST",
            Self::GetHeadPut => "GET, HEAD, PUT",
            Self::Post => "POST",
            Self::Put => "PUT",
        }
    }
}

/// Preserve only the cache and robots fields installed by prior middleware.
#[derive(Clone, Copy)]
pub(crate) enum RouterOptionsPrivacy {
    Inherit,
    NoStore,
    NoArchive,
    NoFollow,
}

impl RouterOptionsPrivacy {
    /// Return the exact robots field installed before an automatic response.
    const fn robots(self) -> Option<&'static str> {
        match self {
            Self::Inherit | Self::NoStore => None,
            Self::NoArchive => Some("noindex, noarchive"),
            Self::NoFollow => Some("noindex, noarchive, nofollow"),
        }
    }
}

/// retain a response only for an actual selected body-free options registration
pub struct BoundRouterOptions<'request> {
    ingress: BoundIngress<'request>,
    methods: RouterOptionsMethods,
}

impl<'request> BoundRouterOptions<'request> {
    /// bind the method set only inside the owning route selection
    pub(super) const fn selected(
        ingress: BoundIngress<'request>,
        methods: RouterOptionsMethods,
    ) -> Self {
        Self { ingress, methods }
    }

    /// observe the original head without giving up the selected response
    pub const fn ingress(&self) -> &BoundIngress<'request> {
        &self.ingress
    }

    /// finish directly like the router without parser, cors, quota or validators
    pub fn settle<S: BufferedResponseSink>(
        self,
        readiness: BodyOutputReadiness,
        sink: &mut S,
    ) -> Result<BodyErrorOutput<Self>, S::Error> {
        // permit direct output only if transport owns the response and unread input
        match readiness {
            BodyOutputReadiness::TransportUnowned => return Ok(BodyErrorOutput::TransportUnowned),
            BodyOutputReadiness::DrainRequired => return Ok(BodyErrorOutput::AwaitDrain(self)),
            BodyOutputReadiness::Drained | BodyOutputReadiness::WritableBeforeDrain => {}
        }
        write_router_options(
            &self.ingress,
            self.methods,
            None,
            RouterOptionsPrivacy::Inherit,
            sink,
        )?;
        Ok(BodyErrorOutput::Written)
    }
}

/// Write the selected router's direct response after its applicable earlier middleware.
pub(crate) fn write_router_options<S: BufferedResponseSink>(
    ingress: &BoundIngress<'_>,
    methods: RouterOptionsMethods,
    admitted_rate: Option<&Draft8Headers>,
    privacy: RouterOptionsPrivacy,
    sink: &mut S,
) -> Result<(), S::Error> {
    write_router_options_with_rates(ingress, methods, admitted_rate, &[], privacy, sink)
}

/// Retain the outer and each traversed child router's limiter observations.
pub(crate) fn write_router_options_with_rates<S: BufferedResponseSink>(
    ingress: &BoundIngress<'_>,
    methods: RouterOptionsMethods,
    admitted_rate: Option<&Draft8Headers>,
    nested_rates: &[Draft8Headers],
    privacy: RouterOptionsPrivacy,
    sink: &mut S,
) -> Result<(), S::Error> {
    let allow = methods.allow();
    let selection = ingress.selection();
    let cache = selection.cache.headers();
    let browser_cache = if matches!(privacy, RouterOptionsPrivacy::Inherit) {
        cache.cache_control
    } else {
        Some("no-store")
    };
    sink.status(200)?;
    // preserve the earlier policy but never enter middleware on the selected get or post
    for (name, field) in [
        (Name::CacheControl, browser_cache),
        (Name::CdnCacheControl, cache.cdn_cache_control),
        (Name::SurrogateControl, cache.surrogate_control),
        (
            Name::StrictTransportSecurity,
            selection.strict_transport_security,
        ),
        (Name::XRobotsTag, privacy.robots()),
    ] {
        // an absent field leaves the current transport metadata untouched
        if let Some(field) = field {
            sink.set(name, Value::Text(field))?;
        }
    }
    // automatic responses retain successful limiter fields in traversal order
    for rate in admitted_rate.into_iter().chain(nested_rates) {
        sink.append(Name::RateLimit, Value::Text(&rate.rate_limit))?;
        sink.append(Name::RateLimitPolicy, Value::Text(&rate.policy))?;
    }
    sink.set(Name::Allow, Value::Text(allow))?;
    sink.set(Name::ContentLength, Value::Length(allow.len()))?;
    sink.set(Name::ContentType, Value::Text("text/plain"))?;
    sink.set(Name::XContentTypeOptions, Value::Text("nosniff"))?;
    sink.end(Some(allow.as_bytes()))
}
