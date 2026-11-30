//! Retain owned public-fare enrichment tasks independently from response observers.

use std::{
    collections::HashMap,
    future::Future,
    hash::Hash,
    pin::Pin,
    sync::{Arc, Mutex},
    task::{Context, Poll, Waker},
};

/// Runtime authority for one already-owned detached public-fare task.
pub trait PublicFareTaskSpawner: Send + Sync {
    /// Start polling the owned task independently from every result observer.
    fn spawn_public_fare_task(&self, task: Pin<Box<dyn Future<Output = ()> + Send + 'static>>);
}

/// One observer of a retained task result shared without copying the result value.
pub struct PublicFareTaskObserver<V> {
    state: Arc<PublicFareTaskState<V>>,
}

impl<V> Future for PublicFareTaskObserver<V> {
    type Output = Arc<V>;

    /// Observe completion while leaving task custody with its runtime owner.
    fn poll(self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<Self::Output> {
        let mut completion = self
            .state
            .completion
            .lock()
            .expect("public fare task state");
        // return only values published after the active-task entry was removed.
        if let Some(value) = &completion.value {
            return Poll::Ready(Arc::clone(value));
        }
        // retain one equivalent wakeup per waiting executor.
        if !completion
            .wakers
            .iter()
            .any(|waker| waker.will_wake(context.waker()))
        {
            completion.wakers.push(context.waker().clone());
        }
        Poll::Pending
    }
}

/// Active owned task registry with exact-key coalescing and settlement cleanup.
pub struct PublicFareTaskOwner<K, V> {
    active: Mutex<HashMap<K, Arc<PublicFareTaskState<V>>>>,
}

impl<K, V> Default for PublicFareTaskOwner<K, V> {
    /// Construct one empty retained-task registry.
    fn default() -> Self {
        Self {
            active: Mutex::new(HashMap::new()),
        }
    }
}

impl<K, V> PublicFareTaskOwner<K, V>
where
    K: Clone + Eq + Hash + Send + 'static,
    V: Send + Sync + 'static,
{
    /// Join exact active work or issue one owned task before returning its observer.
    pub fn join_or_issue<S, F>(
        self: &Arc<Self>,
        spawner: &S,
        key: K,
        operation: F,
    ) -> PublicFareTaskObserver<V>
    where
        S: PublicFareTaskSpawner + ?Sized,
        F: Future<Output = V> + Send + 'static,
    {
        let (state, issued) = {
            let mut active = self.active.lock().expect("public fare active tasks");
            // exact simultaneous callers share the retained state already in custody.
            if let Some(state) = active.get(&key) {
                (Arc::clone(state), false)
            } else {
                let state = Arc::new(PublicFareTaskState::default());
                active.insert(key.clone(), Arc::clone(&state));
                (state, true)
            }
        };
        // only the registry winner transfers the owned future to runtime custody.
        if issued {
            let owner = Arc::clone(self);
            let task_state = Arc::clone(&state);
            spawner.spawn_public_fare_task(Box::pin(async move {
                let value = Arc::new(operation.await);
                owner.finish(&key, &task_state, value);
            }));
        }
        PublicFareTaskObserver { state }
    }

    /// Remove only this generation before making its completed value observable.
    fn finish(&self, key: &K, state: &Arc<PublicFareTaskState<V>>, value: Arc<V>) {
        {
            let mut active = self.active.lock().expect("public fare active tasks");
            // a settled predecessor must never remove a newer same-key generation.
            if active
                .get(key)
                .is_some_and(|candidate| Arc::ptr_eq(candidate, state))
            {
                active.remove(key);
            }
        }
        let wakers = {
            let mut completion = state.completion.lock().expect("public fare task state");
            completion.value = Some(value);
            std::mem::take(&mut completion.wakers)
        };
        // wake every distinct observer only after cleanup and publication complete.
        for waker in wakers {
            waker.wake();
        }
    }
}

/// Completion state retained by the registry, worker, and any observers.
struct PublicFareTaskState<V> {
    completion: Mutex<PublicFareTaskCompletion<V>>,
}

impl<V> Default for PublicFareTaskState<V> {
    /// Construct one pending task state without registered observers.
    fn default() -> Self {
        Self {
            completion: Mutex::new(PublicFareTaskCompletion::default()),
        }
    }
}

/// Settled shared result plus the observers waiting for its publication.
struct PublicFareTaskCompletion<V> {
    value: Option<Arc<V>>,
    wakers: Vec<Waker>,
}

impl<V> Default for PublicFareTaskCompletion<V> {
    /// Construct one incomplete shared result.
    fn default() -> Self {
        Self {
            value: None,
            wakers: Vec::new(),
        }
    }
}
