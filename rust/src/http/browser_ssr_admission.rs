//! Connect the SSR admission result to the early HTTP or rendering boundary.

use crate::ssr::{
    document_admission::BrowserDocumentAdmission,
    document_render::{DocumentLoad, SelectedDocumentRender},
    snapshot_json::{RenderOutputError, decode_render_output},
    supervisor::RenderReply,
};

use super::browser_ssr_response::{
    BrowserDocumentRace, BrowserRuntimeReply, BrowserSsrOutcome, BrowserSsrRequest,
    PreparedSsrHtml, PreparedSsrMarkers, plan_browser_document,
};

/// Only these two typed branches can enter snapshot loading or Node rendering.
#[derive(Debug, Eq, PartialEq)]
pub enum AdmittedBrowserHttp<'a> {
    Respond(BrowserSsrOutcome<'a>),
    Load(DocumentLoad<'a>),
}

/// Select only an immediate response or one of the two document loads.
pub enum BrowserDocumentSelection<'a> {
    Immediate(BrowserImmediateReply),
    Redirect(&'a str),
    Load(DocumentLoad<'a>),
}

/// Hold an immediate disposition independently of the request or timed waiter.
#[derive(Debug)]
pub enum BrowserImmediateReply {
    Unknown,
    Callback,
    Private,
    Disabled,
    Unavailable,
}

impl BrowserImmediateReply {
    /// Borrow the already selected response.
    pub fn reply(&self) -> BrowserRuntimeReply<'static> {
        match self {
            Self::Unknown => BrowserRuntimeReply::UnknownRoute,
            Self::Callback => BrowserRuntimeReply::Callback,
            Self::Private => BrowserRuntimeReply::Private,
            Self::Disabled => BrowserRuntimeReply::Disabled,
            Self::Unavailable => BrowserRuntimeReply::Unavailable,
        }
    }
}

/// Retain prepared immutable HTML only after admitting the exact renderer reply.
#[derive(Debug, Eq, PartialEq)]
pub enum PreparedBrowserRender<'a> {
    Public(PreparedSsrHtml<'a>),
    NotFound(PreparedSsrHtml<'a>),
    Unavailable,
}

impl<'a> PreparedBrowserRender<'a> {
    /// Parse either response class or handle the sole sanitized child failure.
    pub fn from_render(render: &'a SelectedDocumentRender) -> Result<Self, RenderOutputError> {
        let (reply, not_found) = match render {
            SelectedDocumentRender::NotFound(reply) => (reply, true),
            SelectedDocumentRender::Public(reply) => (reply, false),
        };
        let RenderReply::ResultJson(result) = reply else {
            return Ok(Self::Unavailable);
        };
        let decoded = decode_render_output(result)?;
        let prepared = PreparedSsrHtml::prepare(decoded);
        Ok(if not_found {
            Self::NotFound(prepared)
        } else {
            Self::Public(prepared)
        })
    }

    /// Only verified HTML can reach the normal 200 or neutral 404 response sender.
    pub fn reply(&self) -> BrowserRuntimeReply<'_> {
        match self {
            Self::NotFound(html) => BrowserRuntimeReply::NotFoundSnapshot(html),
            Self::Public(html) => BrowserRuntimeReply::Snapshot(html),
            Self::Unavailable => BrowserRuntimeReply::Unavailable,
        }
    }
}

/// Prepare the immediate no-store response without creating a renderer request.
pub fn plan_admitted_browser_http<'a>(
    request: BrowserSsrRequest<'_>,
    admission: &'a BrowserDocumentAdmission,
    markers: &'a PreparedSsrMarkers<'a>,
) -> AdmittedBrowserHttp<'a> {
    let reply = match select_browser_document(admission) {
        BrowserDocumentSelection::Load(load) => return AdmittedBrowserHttp::Load(load),
        BrowserDocumentSelection::Immediate(reply) => reply.reply(),
        BrowserDocumentSelection::Redirect(target) => {
            BrowserRuntimeReply::CanonicalRedirect(target)
        }
    };
    AdmittedBrowserHttp::Respond(plan_browser_document(
        request,
        BrowserDocumentRace::Ready(reply),
        markers,
    ))
}

/// Classify admission once for direct and delayed browser dispatch.
pub fn select_browser_document(
    admission: &BrowserDocumentAdmission,
) -> BrowserDocumentSelection<'_> {
    let reply = match admission {
        BrowserDocumentAdmission::Unknown => BrowserImmediateReply::Unknown,
        BrowserDocumentAdmission::LoaderUnavailable => BrowserImmediateReply::Unavailable,
        BrowserDocumentAdmission::Callback(_) => BrowserImmediateReply::Callback,
        BrowserDocumentAdmission::Private(_) => BrowserImmediateReply::Private,
        BrowserDocumentAdmission::Disabled(_) => BrowserImmediateReply::Disabled,
        BrowserDocumentAdmission::Redirect { target, .. } => {
            return BrowserDocumentSelection::Redirect(target);
        }
        BrowserDocumentAdmission::NotFound(plan) => {
            return BrowserDocumentSelection::Load(DocumentLoad::NotFound(plan));
        }
        BrowserDocumentAdmission::Public(plan) => {
            return BrowserDocumentSelection::Load(DocumentLoad::Public(plan));
        }
    };
    BrowserDocumentSelection::Immediate(reply)
}
