//! Keep started native config effects owned independently of the HTTP waiter.

use std::{
    future::Future,
    pin::Pin,
    sync::{Arc, Mutex},
    task::{Context, Poll, Waker},
};

/// The execution owner receives the operation, not a future stored in the receipt.
pub type NativeConfigOwnedTask = Box<dyn FnOnce() + Send + 'static>;

/// The runtime owner must settle or discard owned work through its lifecycle.
pub trait NativeConfigTaskOwner {
    type Error;

    /// Return success only after transferring task custody to this executor.
    fn issue_native_config_task(&self, task: NativeConfigOwnedTask) -> Result<(), Self::Error>;
}

/// Keep result failure and an executor-lost completion terminal but opaque to HTTP.
#[derive(Debug, Eq, PartialEq)]
pub enum NativeConfigReceiptFailure<E> {
    Effect(E),
    OwnerLost,
}

type ReceiptValue<T, E> = Result<T, NativeConfigReceiptFailure<E>>;

struct ReceiptState<T, E> {
    result: Option<ReceiptValue<T, E>>,
    waker: Option<Waker>,
    waiting: bool,
}

/// A sealed receipt has no cancellation handle and owns no operation.
pub struct StartedNativeConfigReceipt<T, E> {
    shared: Arc<Mutex<ReceiptState<T, E>>>,
}

impl<T, E> Future for StartedNativeConfigReceipt<T, E> {
    type Output = ReceiptValue<T, E>;

    /// Observe only an executor-published result.
    fn poll(self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<Self::Output> {
        let mut state = self
            .shared
            .lock()
            .expect("config receipt state does not run effects");
        // release one completed value and prohibit duplicate ownership
        if let Some(result) = state.result.take() {
            state.waiting = false;
            return Poll::Ready(result);
        }
        // register the current waiter without storing its operation
        if state
            .waker
            .as_ref()
            .is_none_or(|old| !old.will_wake(context.waker()))
        {
            state.waker = Some(context.waker().clone());
        }
        Poll::Pending
    }
}

impl<T, E> Drop for StartedNativeConfigReceipt<T, E> {
    /// Release request memory without interrupting the independently owned effect.
    fn drop(&mut self) {
        let released = {
            let mut state = self
                .shared
                .lock()
                .expect("config receipt state does not run effects");
            state.waiting = false;
            (state.waker.take(), state.result.take())
        };
        drop(released);
    }
}

/// Own completion separately from the receiver and detect a discarded owner.
struct ConfigTaskCompletion<T, E>(Option<Arc<Mutex<ReceiptState<T, E>>>>);

impl<T, E> ConfigTaskCompletion<T, E> {
    /// Publish once without holding the state lock while invoking the waker.
    fn finish(mut self, value: Result<T, E>) {
        // only the task owns this guard and finishes it once
        if let Some(shared) = self.0.take() {
            publish(&shared, value.map_err(NativeConfigReceiptFailure::Effect));
        }
    }
}

impl<T, E> Drop for ConfigTaskCompletion<T, E> {
    /// Surface discarded work rather than leaving a live waiter stuck.
    fn drop(&mut self) {
        // a finished operation has already removed the completion state
        if let Some(shared) = self.0.take() {
            publish(&shared, Err(NativeConfigReceiptFailure::OwnerLost));
        }
    }
}

/// Discard a result if its waiter already returned, without canceling the operation.
fn publish<T, E>(shared: &Mutex<ReceiptState<T, E>>, value: ReceiptValue<T, E>) {
    let waker = {
        let mut state = shared
            .lock()
            .expect("config receipt state does not run effects");
        // a dropped receipt no longer owns any result or wakeup
        if !state.waiting {
            return;
        }
        state.result = Some(value);
        state.waker.take()
    };
    // wake outside the state mutex to avoid reentrant polling
    if let Some(waker) = waker {
        waker.wake();
    }
}

/// Transfer the operation to its lifecycle owner before returning a receipt.
pub fn issue_native_config_read<O, T, E>(
    owner: &O,
    operation: impl FnOnce() -> Result<T, E> + Send + 'static,
) -> Result<StartedNativeConfigReceipt<T, E>, O::Error>
where
    O: NativeConfigTaskOwner,
    T: Send + 'static,
    E: Send + 'static,
{
    let shared = Arc::new(Mutex::new(ReceiptState {
        result: None,
        waker: None,
        waiting: true,
    }));
    let completion = ConfigTaskCompletion(Some(Arc::clone(&shared)));
    let task = Box::new(move || completion.finish(operation()));
    owner.issue_native_config_task(task)?;
    Ok(StartedNativeConfigReceipt { shared })
}
