//! Retained task bridge from exposure issuance to the actual serving SQL owners.

use super::ad_exposure_issue::{
    AdExposureCampaign, AdExposureCampaignRead, AdExposureInsertBind, AdExposureInsertStarted,
    AdExposureIssueError, AdExposureIssueOwner, AdExposureIssuePhase, AdExposurePacificBucket,
    AdExposurePlacement, AdExposurePlacementRead, AdExposureSettled, AdExposureSiteControl,
    AdExposureSiteControlRead, AdExposureStarted,
};
use super::ad_serving_sql::{
    AdServingSqlError, AdServingSqlTransport, load_ad_campaign, load_ad_placement,
    load_ad_site_control,
};
use crate::contract::generated_ads::ParsedAdPlacementKey;
use std::future::{Future, poll_fn};
use std::sync::{Arc, Mutex};
use std::task::{Poll, Waker};

/// Distinguish delegated runtime failures from the composed SQL owners.
#[derive(Debug, PartialEq)]
pub enum AdServingTaskBridgeError<E> {
    Runtime(E),
    ServingSql(AdServingSqlError<E>),
    ExposureInsert(E),
}

/// Execute the actual exposure insert through one independently retained driver.
pub trait AdExposureInsertTransport: Send {
    type Error: Send;

    /// Insert the complete source row and settle only after the driver is terminal.
    fn insert(
        &mut self,
        sql: &'static str,
        bind: AdExposureInsertBind,
    ) -> impl Future<Output = Result<(), Self::Error>> + Send;
}

/// Supply unopened branch drivers, source ports, and retained task custody.
pub trait AdServingTaskRuntime {
    type Error: Send + 'static;
    type Placement: AdServingSqlTransport<Error = Self::Error> + Send + 'static;
    type SiteControl: AdServingSqlTransport<Error = Self::Error> + Send + 'static;
    type Campaign: AdServingSqlTransport<Error = Self::Error> + Send + 'static;
    type Insert: AdExposureInsertTransport<Error = Self::Error> + Send + 'static;

    /// Sample the source default-argument clock.
    fn sample_default_now_millis(&mut self) -> i64;
    /// Read the source environment value without normalizing it.
    fn measurement_enabled_value(&mut self) -> Option<String>;
    /// Parse only through the shared TypeScript-derived authority.
    fn parse_placement_key(&mut self, value: &str) -> Option<ParsedAdPlacementKey>;
    /// Create one unopened placement driver after branch admission.
    fn placement_transport(&mut self) -> Self::Placement;
    /// Create one unopened singleton driver after branch admission.
    fn site_control_transport(&mut self) -> Self::SiteControl;
    /// Create one unopened scheduled-campaign driver after branch admission.
    fn campaign_transport(&mut self) -> Self::Campaign;
    /// Generate the exact native random payload.
    fn random_bytes_32(&mut self) -> Result<[u8; 32], Self::Error>;
    /// Hash the complete prefixed token.
    fn sha256(&mut self, value: &str) -> Result<[u8; 32], Self::Error>;
    /// Resolve the reporting date and hour through the Pacific time authority.
    fn pacific_bucket(
        &mut self,
        now_millis: i64,
    ) -> Result<Option<AdExposurePacificBucket>, Self::Error>;
    /// Sample the installed model timestamp immediately before insertion.
    fn sample_model_timestamp_millis(&mut self) -> i64;
    /// Create one unopened exposure-insert driver after branch admission.
    fn insert_transport(&mut self) -> Self::Insert;
    /// Retain an admitted task independently from every observation receipt.
    fn spawn(&mut self, task: impl Future<Output = ()> + Send + 'static);
}

struct ReadPublication {
    next_sequence: u64,
}

struct ReadCompletion<T, E> {
    value: Option<AdExposureSettled<T, E>>,
    waker: Option<Waker>,
}

impl<T, E> Default for ReadCompletion<T, E> {
    /// Start unpublished with no observer installed.
    fn default() -> Self {
        Self {
            value: None,
            waker: None,
        }
    }
}

struct InsertCompletion<E> {
    value: Option<Result<(), E>>,
    waker: Option<Waker>,
}

impl<E> Default for InsertCompletion<E> {
    /// Start unpublished with no observer installed.
    fn default() -> Self {
        Self {
            value: None,
            waker: None,
        }
    }
}

/// One observer over a read task retained by the runtime owner.
pub struct AdServingReadReceipt<T, E> {
    completion: Arc<Mutex<ReadCompletion<T, E>>>,
}

impl<T: Send + 'static, E: Send + 'static> AdExposureStarted<T, E> for AdServingReadReceipt<T, E> {
    /// Observe only the atomically published value, never task custody.
    fn settle(self) -> impl Future<Output = AdExposureSettled<T, E>> + Send {
        poll_fn(move |context| {
            let mut completion = self.completion.lock().expect("read completion poisoned");
            // consume the single published result
            if let Some(value) = completion.value.take() {
                return Poll::Ready(value);
            }
            completion.waker = Some(context.waker().clone());
            Poll::Pending
        })
    }
}

/// One observer over an insert task retained by the runtime owner.
pub struct AdServingInsertReceipt<E> {
    completion: Arc<Mutex<InsertCompletion<E>>>,
}

impl<E: Send + 'static> AdExposureInsertStarted<E> for AdServingInsertReceipt<E> {
    /// Observe only the retained insert terminal.
    fn settle(self) -> impl Future<Output = Result<(), E>> + Send {
        poll_fn(move |context| {
            let mut completion = self.completion.lock().expect("insert completion poisoned");
            // consume the single published terminal
            if let Some(value) = completion.value.take() {
                return Poll::Ready(value);
            }
            completion.waker = Some(context.waker().clone());
            Poll::Pending
        })
    }
}

/// Adapt one runtime owner to the source-equivalent issuance contract.
pub struct AdServingTaskBridge<R> {
    runtime: R,
    publication: Arc<Mutex<ReadPublication>>,
}

impl<R> AdServingTaskBridge<R> {
    /// Construct without opening drivers, starting tasks, or sampling ports.
    pub fn new(runtime: R) -> Self {
        Self {
            runtime,
            publication: Arc::new(Mutex::new(ReadPublication { next_sequence: 0 })),
        }
    }

    /// Return the runtime owner after all callers have retired the bridge.
    pub fn into_inner(self) -> R {
        self.runtime
    }
}

impl<R: AdServingTaskRuntime> AdServingTaskBridge<R> {
    /// Retain one asynchronous read and return only its observer.
    fn start_read<T: Send + 'static>(
        &mut self,
        operation: impl Future<
            Output = Result<T, AdExposureIssueError<AdServingTaskBridgeError<R::Error>>>,
        > + Send
        + 'static,
    ) -> AdServingReadReceipt<T, AdServingTaskBridgeError<R::Error>> {
        let completion = Arc::new(Mutex::new(ReadCompletion::default()));
        let published = Arc::clone(&completion);
        let publication = Arc::clone(&self.publication);
        self.runtime.spawn(async move {
            let output = operation.await;
            publish_read(&publication, &published, output);
        });
        AdServingReadReceipt { completion }
    }

    /// Publish one local rejection before any later source branch starts.
    fn rejected_read<T: Send + 'static>(
        &mut self,
        error: AdExposureIssueError<AdServingTaskBridgeError<R::Error>>,
    ) -> AdServingReadReceipt<T, AdServingTaskBridgeError<R::Error>> {
        let completion = Arc::new(Mutex::new(ReadCompletion::default()));
        publish_read(&self.publication, &completion, Err(error));
        AdServingReadReceipt { completion }
    }
}

/// Assign the next sequence and publish its ready value under one shared lock.
fn publish_read<T, E>(
    publication: &Arc<Mutex<ReadPublication>>,
    completion: &Arc<Mutex<ReadCompletion<T, E>>>,
    output: Result<T, AdExposureIssueError<E>>,
) {
    let waker = {
        let mut publication = publication.lock().expect("read publication poisoned");
        publication.next_sequence = publication
            .next_sequence
            .checked_add(1)
            .expect("read completion sequence exhausted");
        let mut completion = completion.lock().expect("read completion poisoned");
        // one retained task publishes exactly one value
        assert!(
            completion.value.is_none(),
            "read completion published twice"
        );
        completion.value = Some(AdExposureSettled {
            completion_sequence: publication.next_sequence,
            output,
        });
        completion.waker.take()
    };
    // wake only after the sequence and value are jointly visible
    if let Some(waker) = waker {
        waker.wake();
    }
}

/// Publish one insert terminal without transferring task ownership.
fn publish_insert<E>(completion: &Arc<Mutex<InsertCompletion<E>>>, output: Result<(), E>) {
    let waker = {
        let mut completion = completion.lock().expect("insert completion poisoned");
        // one retained insert publishes exactly one terminal
        assert!(
            completion.value.is_none(),
            "insert completion published twice"
        );
        completion.value = Some(output);
        completion.waker.take()
    };
    // wake only after the terminal is visible
    if let Some(waker) = waker {
        waker.wake();
    }
}

impl<R: AdServingTaskRuntime> AdExposureIssueOwner for AdServingTaskBridge<R> {
    type Error = AdServingTaskBridgeError<R::Error>;
    type Read<T: Send + 'static> = AdServingReadReceipt<T, Self::Error>;
    type Insert = AdServingInsertReceipt<Self::Error>;

    /// Delegate the default clock only when issuance enters the source body.
    fn sample_default_now_millis(&mut self) -> i64 {
        self.runtime.sample_default_now_millis()
    }

    /// Preserve the exact raw environment value.
    fn measurement_enabled_value(&mut self) -> Option<String> {
        self.runtime.measurement_enabled_value()
    }

    /// Preserve the shared parser as the only placement authority.
    fn parse_placement_key(&mut self, value: &str) -> Option<ParsedAdPlacementKey> {
        self.runtime.parse_placement_key(value)
    }

    /// Start the actual placement SQL owner or publish its local parse rejection.
    fn start_placement(
        &mut self,
        request: Result<AdExposurePlacementRead, AdExposureIssueError<Self::Error>>,
    ) -> Self::Read<AdExposurePlacement> {
        // invalid parsing rejects locally before later branches are admitted
        let request = match request {
            Ok(request) => request,
            Err(error) => return self.rejected_read(error),
        };
        let mut transport = self.runtime.placement_transport();
        self.start_read(async move {
            load_ad_placement(&mut transport, &request)
                .await
                .map_err(|source| AdExposureIssueError::Source {
                    phase: AdExposureIssuePhase::Placement,
                    source: AdServingTaskBridgeError::ServingSql(source),
                })
        })
    }

    /// Start the independently owned singleton SQL branch.
    fn start_site_control(
        &mut self,
        request: AdExposureSiteControlRead,
    ) -> Self::Read<AdExposureSiteControl> {
        let mut transport = self.runtime.site_control_transport();
        self.start_read(async move {
            load_ad_site_control(&mut transport, request)
                .await
                .map_err(|source| AdExposureIssueError::Source {
                    phase: AdExposureIssuePhase::SiteControl,
                    source: AdServingTaskBridgeError::ServingSql(source),
                })
        })
    }

    /// Start the independently owned scheduled-campaign SQL branch.
    fn start_campaign(
        &mut self,
        request: AdExposureCampaignRead,
    ) -> Self::Read<Option<AdExposureCampaign>> {
        let mut transport = self.runtime.campaign_transport();
        self.start_read(async move {
            load_ad_campaign(&mut transport, request)
                .await
                .map_err(|source| AdExposureIssueError::Source {
                    phase: AdExposureIssuePhase::Campaign,
                    source: AdServingTaskBridgeError::ServingSql(source),
                })
        })
    }

    /// Delegate the native random source without conflating its phase with SQL.
    fn random_bytes_32(&mut self) -> Result<[u8; 32], Self::Error> {
        self.runtime
            .random_bytes_32()
            .map_err(AdServingTaskBridgeError::Runtime)
    }

    /// Delegate native hashing without conflating its phase with SQL.
    fn sha256(&mut self, value: &str) -> Result<[u8; 32], Self::Error> {
        self.runtime
            .sha256(value)
            .map_err(AdServingTaskBridgeError::Runtime)
    }

    /// Delegate Pacific calendar resolution without normalizing its output.
    fn pacific_bucket(
        &mut self,
        now_millis: i64,
    ) -> Result<Option<AdExposurePacificBucket>, Self::Error> {
        self.runtime
            .pacific_bucket(now_millis)
            .map_err(AdServingTaskBridgeError::Runtime)
    }

    /// Sample managed model time only when issuance reaches the insert.
    fn sample_model_timestamp_millis(&mut self) -> i64 {
        self.runtime.sample_model_timestamp_millis()
    }

    /// Start and retain the actual insert independently from its observer.
    fn start_exposure_insert(
        &mut self,
        sql: &'static str,
        bind: AdExposureInsertBind,
    ) -> Self::Insert {
        let completion = Arc::new(Mutex::new(InsertCompletion::default()));
        let published = Arc::clone(&completion);
        let mut transport = self.runtime.insert_transport();
        self.runtime.spawn(async move {
            let output = transport
                .insert(sql, bind)
                .await
                .map_err(AdServingTaskBridgeError::ExposureInsert);
            publish_insert(&published, output);
        });
        AdServingInsertReceipt { completion }
    }
}

#[cfg(test)]
#[path = "ad_serving_task_bridge_tests.rs"]
mod tests;
