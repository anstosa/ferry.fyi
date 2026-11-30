//! Race the complete isolated SSR operation against the browser response budget.

use std::future::Future;

use crate::ssr::{
    canonical_resolver::CanonicalTerminalStore,
    document_admission::admit_browser_document,
    route_match::{ParsedPublicUrl, get_public_ssr_host_profile},
};

use super::{
    browser_document_runtime::{
        BrowserDocumentLoadResult, BrowserDocumentRuntime, BrowserDocumentSources,
    },
    browser_navigation_wait::{
        BrowserNavigationSignals, NavigationResult, browser_navigation_wait,
    },
    browser_ssr_admission::{
        BrowserDocumentSelection, BrowserImmediateReply, select_browser_document,
    },
    browser_ssr_response::{
        BrowserRuntimeReply, BrowserSsrOutcome, BrowserSsrRequest, DOCUMENT_RESPONSE_TIMEOUT_MS,
        PreparedSsrMarkers, plan_browser_document,
    },
};

/// Transfer only an owned disposition from document work to the waiting HTTP response.
#[derive(Debug)]
pub enum BrowserNavigationDocument {
    Immediate(BrowserImmediateReply),
    Redirect(String),
    Loaded(BrowserDocumentLoadResult),
}

impl BrowserNavigationDocument {
    /// Borrow the accepted body or canonical target without duplicating retained HTML.
    fn reply(&self) -> BrowserRuntimeReply<'_> {
        match self {
            Self::Immediate(kind) => kind.reply(),
            Self::Redirect(target) => BrowserRuntimeReply::CanonicalRedirect(target),
            Self::Loaded(loaded) => loaded.reply(),
        }
    }
}

/// Keep raw task or timer adapter errors outside HTTP and renderer inputs.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct BrowserNavigationError;

/// The trusted transport's normalized origin and parsed request fields.
#[derive(Clone, Copy, Debug)]
pub struct BrowserNavigationInput<'a> {
    pub url: ParsedPublicUrl<'a>,
    pub effective_origin: &'a str,
    pub ssr_enabled: bool,
}

/// Transfer document work to a request-independent execution scope.
pub trait BrowserNavigationTasks<'work> {
    /// Schedule promptly without waiting for I/O or the synchronous cache fill.
    ///
    /// An accepted task is retained even after the caller drops its waiter.
    fn start(
        &self,
        work: impl Future<Output = ()> + Send + 'work,
    ) -> Result<(), BrowserNavigationError>;
}

/// Only the deadline port can publish expiration.
pub struct BrowserDeadlineSignal(BrowserNavigationSignals<BrowserNavigationDocument>);

impl BrowserDeadlineSignal {
    /// Record timer expiry only if no completion or rejection was already observed.
    pub fn fire(self) -> bool {
        self.0.settle(NavigationResult::Deadline)
    }
}

/// Own a single navigation timer with no authority over the document task.
pub trait BrowserNavigationTimer {
    type Registration;

    /// Arm one relative deadline without keeping the runtime alive on its own.
    fn arm_unreferenced(
        &self,
        after_millis: u64,
        deadline: BrowserDeadlineSignal,
    ) -> Result<Self::Registration, BrowserNavigationError>;

    /// Clear the exact armed registration; safe even after it has fired.
    fn clear(&self, registration: Self::Registration);
}

struct ArmedDeadline<'a, T: BrowserNavigationTimer> {
    registration: Option<T::Registration>,
    timer: &'a T,
}

impl<T: BrowserNavigationTimer> Drop for ArmedDeadline<'_, T> {
    /// Clear an armed timer once on settlement or on a disconnected waiter.
    fn drop(&mut self) {
        // a failed arm returns no registration and leaves nothing to clear
        if let Some(registration) = self.registration.take() {
            self.timer.clear(registration);
        }
    }
}

struct DocumentPublication(Option<BrowserNavigationSignals<BrowserNavigationDocument>>);

impl DocumentPublication {
    /// Release task custody after its one completion is observed.
    fn publish(mut self, result: NavigationResult<BrowserNavigationDocument>) {
        self.0
            .take()
            .expect("task owns one publisher")
            .settle(result);
    }
}

impl Drop for DocumentPublication {
    /// Forward a discarded or unwinding task rather than treating it as a timeout.
    fn drop(&mut self) {
        // the HTTP waiter may already have disconnected or expired
        if let Some(signals) = self.0.take() {
            signals.settle(NavigationResult::Rejected);
        }
    }
}

/// Execute real canonical admission and all eligible document effects as one contender.
pub async fn run_browser_document<S: BrowserDocumentSources, C: CanonicalTerminalStore + Send>(
    input: BrowserNavigationInput<'_>,
    terminals: &mut C,
    runtime: &BrowserDocumentRuntime<'_, S>,
) -> BrowserNavigationDocument {
    // unrecognized hosts still reach only the existing input-neutral marker
    if !runtime.accepts_origin(input.effective_origin, input.url.hostname)
        && get_public_ssr_host_profile(Some(input.url.hostname)).is_some()
    {
        return BrowserNavigationDocument::Immediate(BrowserImmediateReply::Unavailable);
    }
    let admission = admit_browser_document(input.url, input.ssr_enabled, terminals).await;
    match select_browser_document(&admission) {
        BrowserDocumentSelection::Immediate(kind) => BrowserNavigationDocument::Immediate(kind),
        BrowserDocumentSelection::Redirect(target) => {
            BrowserNavigationDocument::Redirect(target.to_owned())
        }
        BrowserDocumentSelection::Load(selected) => {
            BrowserNavigationDocument::Loaded(runtime.load(selected))
        }
    }
}

/// Drive canonical admission and SSR through the independent task and timer ports.
pub async fn dispatch_browser_document<'work, P, T, S, C>(
    tasks: &P,
    timer: &T,
    input: BrowserNavigationInput<'work>,
    terminals: &'work mut C,
    runtime: &'work BrowserDocumentRuntime<'work, S>,
) -> NavigationResult<BrowserNavigationDocument>
where
    P: BrowserNavigationTasks<'work>,
    T: BrowserNavigationTimer,
    S: BrowserDocumentSources,
    C: CanonicalTerminalStore + Send,
{
    wait_for_browser_document(tasks, timer, async move {
        Ok(run_browser_document(input, terminals, runtime).await)
    })
    .await
}

/// Start the complete document task first, then arm the existing 15-second response deadline.
pub async fn wait_for_browser_document<'work, P, T>(
    tasks: &P,
    timer: &T,
    work: impl Future<Output = Result<BrowserNavigationDocument, BrowserNavigationError>> + Send + 'work,
) -> NavigationResult<BrowserNavigationDocument>
where
    P: BrowserNavigationTasks<'work>,
    T: BrowserNavigationTimer,
{
    let (wait, signals) = browser_navigation_wait();
    let publication = DocumentPublication(Some(signals.clone()));
    let submission = tasks.start(async move {
        let result = match work.await {
            Ok(document) => NavigationResult::Ready(document),
            Err(BrowserNavigationError) => NavigationResult::Rejected,
        };
        publication.publish(result);
    });
    // a scheduler rejection occurs before any timer registration
    if submission.is_err() {
        signals.settle(NavigationResult::Rejected);
        return wait.await;
    }
    let registration = match timer.arm_unreferenced(
        DOCUMENT_RESPONSE_TIMEOUT_MS,
        BrowserDeadlineSignal(signals.clone()),
    ) {
        Ok(registration) => Some(registration),
        Err(BrowserNavigationError) => {
            // an already observed task completion remains authoritative
            signals.settle(NavigationResult::Rejected);
            None
        }
    };
    let _deadline = ArmedDeadline {
        registration,
        timer,
    };
    wait.await
}

/// Apply HTTP policy only after a winner settles, with no late result substitution.
pub fn plan_browser_navigation<'a>(
    request: BrowserSsrRequest<'_>,
    settled: &'a NavigationResult<BrowserNavigationDocument>,
    markers: &'a PreparedSsrMarkers<'a>,
) -> BrowserSsrOutcome<'a> {
    let disposition = match settled {
        NavigationResult::Ready(document) => NavigationResult::Ready(document.reply()),
        NavigationResult::Deadline => NavigationResult::Deadline,
        NavigationResult::Rejected => NavigationResult::Rejected,
    };
    plan_browser_document(request, disposition, markers)
}
