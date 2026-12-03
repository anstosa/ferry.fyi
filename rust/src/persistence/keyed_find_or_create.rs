//! Shared transaction ordering for the installed keyed find-or-create behavior.

use std::future::Future;

/// The source conflict reread uses a separate scope from the internal transaction.
pub enum KeyedReadScope<'a, T> {
    Inside(&'a mut T),
    Outside,
}

/// Preserve each failed source phase instead of substituting a missing or default row.
#[derive(Debug, Eq, PartialEq)]
pub enum KeyedFindOrCreateError<E> {
    Begin(E),
    Read(E),
    Create(E),
    ConflictMissing,
    Commit(E),
}

/// Domain-specific prepared query ports share only transaction sequencing.
pub trait KeyedFindOrCreatePort: Send {
    type Request: Copy + Send;
    type Row: Send;
    type Error: Send;
    type Transaction: Send;

    /// Acquire the internal transaction independently of the caller.
    fn begin(&mut self) -> impl Future<Output = Result<Self::Transaction, Self::Error>> + Send;

    /// Select the exact domain key in the requested source scope.
    fn select<'a>(
        &'a mut self,
        scope: KeyedReadScope<'a, Self::Transaction>,
        request: Self::Request,
    ) -> impl Future<Output = Result<Option<Self::Row>, Self::Error>> + Send + 'a;

    /// Use the key-conflict branch only when the exact unique key already exists.
    fn create<'a>(
        &'a mut self,
        transaction: &'a mut Self::Transaction,
        request: Self::Request,
    ) -> impl Future<Output = Result<Option<Self::Row>, Self::Error>> + Send + 'a;

    /// Observe the internal transaction commit even after a failed body operation.
    fn commit(
        &mut self,
        transaction: Self::Transaction,
    ) -> impl Future<Output = Result<(), Self::Error>> + Send;
}

/// Execute one already validated domain request with the source finally precedence.
pub async fn keyed_find_or_create<P: KeyedFindOrCreatePort>(
    port: &mut P,
    request: P::Request,
) -> Result<P::Row, KeyedFindOrCreateError<P::Error>> {
    let mut transaction = port.begin().await.map_err(KeyedFindOrCreateError::Begin)?;
    let outcome = find_or_create_body(port, &mut transaction, request).await;
    // the installed internal findOrCreate finally commits and a commit failure wins
    port.commit(transaction)
        .await
        .map_err(KeyedFindOrCreateError::Commit)?;
    outcome
}

/// Preserve the initial read, absent-row creation and outside conflict reread.
async fn find_or_create_body<P: KeyedFindOrCreatePort>(
    port: &mut P,
    transaction: &mut P::Transaction,
    request: P::Request,
) -> Result<P::Row, KeyedFindOrCreateError<P::Error>> {
    let existing = port
        .select(KeyedReadScope::Inside(transaction), request)
        .await
        .map_err(KeyedFindOrCreateError::Read)?;
    // an existing primary-key row never enters the insert branch
    if let Some(row) = existing {
        return Ok(row);
    }
    let created = port
        .create(transaction, request)
        .await
        .map_err(KeyedFindOrCreateError::Create)?;
    // preserve the actual returned row rather than manufacturing defaults
    if let Some(row) = created {
        return Ok(row);
    }
    port.select(KeyedReadScope::Outside, request)
        .await
        .map_err(KeyedFindOrCreateError::Read)?
        .ok_or(KeyedFindOrCreateError::ConflictMissing)
}
