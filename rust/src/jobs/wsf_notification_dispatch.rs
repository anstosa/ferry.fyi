//! Serialize typed WSF notification queries through the final shared push-policy boundary.

use std::future::Future;

use super::alert_subscription_rules::AlertRuleCurrentTime;
use super::push_queue_submit::PushSendResult;

/// Name the exact alert-subscription channel selected by each WSF category.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WsfNotificationChannel {
    Cancellations,
    Delays,
    SailingLifecycle,
}

impl WsfNotificationChannel {
    /// Return the exact alert-subscription channel literal consumed by shared matching.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Cancellations => "cancellations",
            Self::Delays => "delays",
            Self::SailingLifecycle => "sailing-updates",
        }
    }
}

/// Preserve the string data placed on every source push message.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct WsfNotificationData {
    pub body: String,
    pub date: String,
    pub terminal_id: String,
    pub title: String,
    pub url: String,
}

/// Carry route and sailing filters without interpreting subscription storage.
#[derive(Clone, Debug, PartialEq)]
pub struct WsfNotificationRoute {
    pub departure_terminal_id: String,
    pub departure_times: Vec<f64>,
    pub terminal_ids: Vec<String>,
}

/// Supply the completed sailing identity removed only after every push policy outcome settles.
#[derive(Clone, Debug, PartialEq)]
pub struct WsfArrivedOneTimeCleanup {
    pub sailing_time: f64,
    pub terminal_id: String,
}

/// Keep category-specific one-time behavior closed over the three installed senders.
#[derive(Clone, Debug, PartialEq)]
pub enum WsfNotificationDispatchRequest {
    Cancellation {
        data: WsfNotificationData,
        route: WsfNotificationRoute,
    },
    Delay {
        data: WsfNotificationData,
        route: WsfNotificationRoute,
    },
    Lifecycle {
        arrived_cleanup: Option<WsfArrivedOneTimeCleanup>,
        data: WsfNotificationData,
        route: WsfNotificationRoute,
    },
}

/// Borrow the exact subscription query assembled for one event.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WsfNotificationRecipientQuery<'a> {
    pub channel: WsfNotificationChannel,
    pub current_time: AlertRuleCurrentTime<'a>,
    pub data: &'a WsfNotificationData,
    pub departure_terminal_id: &'a str,
    pub departure_times: &'a [f64],
    pub one_time_only: bool,
    pub terminal_ids: &'a [String],
}

/// Own the one-time cleanup values in their source call order.
#[derive(Clone, Debug, PartialEq)]
pub struct WsfCompletedOneTimeSailing {
    pub route_key: String,
    pub sailing_time: f64,
    pub terminal_id: String,
}

impl WsfNotificationDispatchRequest {
    /// Borrow the exact query passed to the subscription boundary.
    pub fn recipient_query(&self) -> WsfNotificationRecipientQuery<'_> {
        match self {
            Self::Cancellation { data, route } => {
                recipient_query(WsfNotificationChannel::Cancellations, data, route, false)
            }
            Self::Delay { data, route } => {
                recipient_query(WsfNotificationChannel::Delays, data, route, false)
            }
            Self::Lifecycle { data, route, .. } => {
                recipient_query(WsfNotificationChannel::SailingLifecycle, data, route, true)
            }
        }
    }

    /// Derive arrived cleanup only for the lifecycle category.
    pub fn completed_one_time_sailing(&self) -> Option<WsfCompletedOneTimeSailing> {
        let Self::Lifecycle {
            arrived_cleanup: Some(cleanup),
            route,
            ..
        } = self
        else {
            return None;
        };
        let mut route_ids = route.terminal_ids.clone();
        // the source route subscription key sorts a copied terminal list
        route_ids.sort();
        Some(WsfCompletedOneTimeSailing {
            route_key: route_ids.join(":"),
            sailing_time: cleanup.sailing_time,
            terminal_id: cleanup.terminal_id.clone(),
        })
    }
}

/// Supply recipient lookup, final push policy, and persisted one-time cleanup effects.
pub trait WsfNotificationDispatchPort {
    type Error;
    type Message;

    /// Await the source-ordered recipient query and message construction.
    fn query_recipients(
        &mut self,
        query: WsfNotificationRecipientQuery<'_>,
    ) -> impl Future<Output = Result<Vec<Self::Message>, Self::Error>> + '_;

    /// Await the mandatory shared push-queue policy for one message.
    fn submit_push(
        &mut self,
        message: Self::Message,
    ) -> impl Future<Output = Result<PushSendResult, Self::Error>> + '_;

    /// Remove one completed one-time sailing rule after all policy outcomes settle.
    fn remove_completed_one_time_sailing(
        &mut self,
        completed: &WsfCompletedOneTimeSailing,
    ) -> impl Future<Output = Result<(), Self::Error>> + '_;
}

/// Identify which awaited dispatch boundary rejected without string inspection.
#[derive(Debug, PartialEq)]
pub enum WsfNotificationDispatchError<E> {
    Recipients(E),
    Push { message_index: usize, source: E },
    Cleanup(E),
}

/// Report only completed serial effects, not recipient identities or tokens.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct WsfNotificationDispatchReport {
    pub cleanup_completed: bool,
    pub messages_awaited: usize,
}

/// Query once, await every queued push serially, then perform optional arrived cleanup.
pub async fn dispatch_wsf_notification<P: WsfNotificationDispatchPort>(
    request: &WsfNotificationDispatchRequest,
    port: &mut P,
) -> Result<WsfNotificationDispatchReport, WsfNotificationDispatchError<P::Error>> {
    let messages = port
        .query_recipients(request.recipient_query())
        .await
        .map_err(WsfNotificationDispatchError::Recipients)?;
    let message_count = messages.len();
    // preserve source order and ignore accepted-or-paused outcomes like installed callers
    for (message_index, message) in messages.into_iter().enumerate() {
        let _outcome = port.submit_push(message).await.map_err(|source| {
            WsfNotificationDispatchError::Push {
                message_index,
                source,
            }
        })?;
    }
    let cleanup = request.completed_one_time_sailing();
    // arrived cleanup follows every awaited accepted-or-not-submitted policy outcome
    if let Some(cleanup) = cleanup.as_ref() {
        port.remove_completed_one_time_sailing(cleanup)
            .await
            .map_err(WsfNotificationDispatchError::Cleanup)?;
    }
    Ok(WsfNotificationDispatchReport {
        cleanup_completed: cleanup.is_some(),
        messages_awaited: message_count,
    })
}

/// Borrow one category query without copying route filters or message data.
fn recipient_query<'a>(
    channel: WsfNotificationChannel,
    data: &'a WsfNotificationData,
    route: &'a WsfNotificationRoute,
    one_time_only: bool,
) -> WsfNotificationRecipientQuery<'a> {
    WsfNotificationRecipientQuery {
        channel,
        current_time: AlertRuleCurrentTime::Omitted,
        data,
        departure_terminal_id: &route.departure_terminal_id,
        departure_times: &route.departure_times,
        one_time_only,
        terminal_ids: &route.terminal_ids,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::jobs::push_queue_submit::PushNotSubmittedReason;
    use std::{
        future::ready,
        task::{Context, Poll, Waker},
    };

    /// Record typed query, serial queue outcomes, and cleanup order.
    struct Port {
        calls: Vec<String>,
        fail_message: Option<usize>,
        submitted: usize,
    }

    impl WsfNotificationDispatchPort for Port {
        type Error = &'static str;
        type Message = u8;

        /// Return two source-ordered synthetic recipient messages.
        fn query_recipients(
            &mut self,
            query: WsfNotificationRecipientQuery<'_>,
        ) -> impl Future<Output = Result<Vec<Self::Message>, Self::Error>> + '_ {
            self.calls.push(format!(
                "query:{:?}:{}:{}",
                query.channel,
                query.one_time_only,
                query.departure_times.len(),
            ));
            ready(Ok(vec![1, 2]))
        }

        /// Return accepted then paused policy outcomes unless the selected index rejects.
        fn submit_push(
            &mut self,
            message: Self::Message,
        ) -> impl Future<Output = Result<PushSendResult, Self::Error>> + '_ {
            let index = self.submitted;
            self.submitted += 1;
            self.calls.push(format!("push:{message}"));
            let result = if self.fail_message == Some(index) {
                Err("push failure")
            } else if index == 0 {
                Ok(PushSendResult::AcceptedByProvider)
            } else {
                Ok(PushSendResult::NotSubmitted(PushNotSubmittedReason::Paused))
            };
            ready(result)
        }

        /// Record arrived cleanup after all policy outcomes settle.
        fn remove_completed_one_time_sailing(
            &mut self,
            completed: &WsfCompletedOneTimeSailing,
        ) -> impl Future<Output = Result<(), Self::Error>> + '_ {
            self.calls.push(format!(
                "cleanup:{}:{}:{}",
                completed.route_key, completed.sailing_time, completed.terminal_id,
            ));
            ready(Ok(()))
        }
    }

    /// Poll one immediately ready synthetic dispatch without an executor dependency.
    fn block_on_ready<F: Future>(future: F) -> F::Output {
        let mut context = Context::from_waker(Waker::noop());
        let mut future = std::pin::pin!(future);
        // synthetic ports must never retain pending custody
        match future.as_mut().poll(&mut context) {
            Poll::Ready(output) => output,
            Poll::Pending => panic!("synthetic notification dispatch unexpectedly pending"),
        }
    }

    /// Build one lifecycle request with arrived cleanup and unsorted route IDs.
    fn lifecycle_request() -> WsfNotificationDispatchRequest {
        WsfNotificationDispatchRequest::Lifecycle {
            arrived_cleanup: Some(WsfArrivedOneTimeCleanup {
                sailing_time: 100.0,
                terminal_id: "7".to_owned(),
            }),
            data: WsfNotificationData {
                body: "body".to_owned(),
                date: "100".to_owned(),
                terminal_id: "7".to_owned(),
                title: "title".to_owned(),
                url: "url".to_owned(),
            },
            route: WsfNotificationRoute {
                departure_terminal_id: "7".to_owned(),
                departure_times: vec![100.0],
                terminal_ids: vec!["8".to_owned(), "7".to_owned()],
            },
        }
    }

    /// Await accepted and paused outcomes serially before arrived cleanup.
    #[test]
    fn lifecycle_dispatch_awaits_policy_outcomes_then_cleans_up() {
        let mut port = Port {
            calls: Vec::new(),
            fail_message: None,
            submitted: 0,
        };
        let report =
            block_on_ready(dispatch_wsf_notification(&lifecycle_request(), &mut port)).unwrap();
        assert_eq!(report.messages_awaited, 2);
        assert!(report.cleanup_completed);
        assert_eq!(
            port.calls,
            vec![
                "query:SailingLifecycle:true:1",
                "push:1",
                "push:2",
                "cleanup:7:8:100:7",
            ],
        );
    }

    /// Stop at the first rejected queue effect without claiming arrived cleanup.
    #[test]
    fn dispatch_rejection_preserves_message_index_and_skips_cleanup() {
        let mut port = Port {
            calls: Vec::new(),
            fail_message: Some(1),
            submitted: 0,
        };
        assert_eq!(
            block_on_ready(dispatch_wsf_notification(&lifecycle_request(), &mut port,)),
            Err(WsfNotificationDispatchError::Push {
                message_index: 1,
                source: "push failure",
            }),
        );
        assert_eq!(
            port.calls,
            vec!["query:SailingLifecycle:true:1", "push:1", "push:2"],
        );
    }

    /// Freeze category names at the actual subscription literals, not Rust variant names.
    #[test]
    fn channels_expose_exact_source_literals() {
        assert_eq!(
            WsfNotificationChannel::Cancellations.as_str(),
            "cancellations"
        );
        assert_eq!(WsfNotificationChannel::Delays.as_str(), "delays");
        assert_eq!(
            WsfNotificationChannel::SailingLifecycle.as_str(),
            "sailing-updates",
        );
    }
}
