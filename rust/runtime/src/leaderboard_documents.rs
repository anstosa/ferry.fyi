//! Connect the admitted anonymous leaderboard SSR loader to the real local cache and SQL.

use super::{
    content_sql, feature_sql, public_leaderboard_sql,
    terminal_actor::{Directory, DirectoryEntry, TerminalActor},
};
use ferry_application::{
    api::{
        leaderboards::{PublicLeaderboardKind, PublicLeaderboardReadRequest},
        public_content_read::{PublicContent, read_public_content},
        public_feature_read::read_public_leaderboards_enabled,
        public_leaderboard_read::get_public_leaderboard,
    },
    contract::Leaderboard,
    ssr::{
        document_render::{LoadedPublicSnapshot, SnapshotLoad, SnapshotLoadFailure},
        snapshot_leaderboard_loader::{
            LeaderboardReadRequest, LeaderboardSnapshotServices, LeaderboardSourceUnavailable,
            LeaderboardTerminalsRead, LeaderboardVesselsRead, load_leaderboard_snapshot,
        },
        snapshot_leaderboard_sources::{
            LeaderboardEntityKind, LeaderboardTerminalSummary, LeaderboardVesselSummary,
        },
    },
};
use std::{
    future::Future,
    sync::{Arc, mpsc},
    time::{Duration, Instant},
};

const SOURCE_TIMEOUT: Duration = Duration::from_secs(4);

pub(super) struct Stores {
    pub(super) terminals: Arc<TerminalActor>,
    pub(super) features: Arc<feature_sql::Database>,
    pub(super) content: Arc<content_sql::Database>,
    pub(super) rankings: Arc<public_leaderboard_sql::Database>,
}

impl Stores {
    /// Supply each typed source only as the canonical loader selects it.
    pub(super) fn load(
        &self,
        runtime: &tokio::runtime::Handle,
        request: SnapshotLoad<'_>,
    ) -> Result<LoadedPublicSnapshot, SnapshotLoadFailure> {
        load_leaderboard_snapshot(
            request,
            &Sources {
                stores: self,
                runtime,
                deadline: Instant::now() + SOURCE_TIMEOUT,
            },
        )
    }
}

struct Sources<'a> {
    stores: &'a Stores,
    runtime: &'a tokio::runtime::Handle,
    deadline: Instant,
}

impl Sources<'_> {
    /// Give all sequential sources one deadline without starting nested runtimes.
    fn read<T: Send + 'static>(
        &self,
        work: impl Future<Output = Option<T>> + Send + 'static,
    ) -> Result<T, LeaderboardSourceUnavailable> {
        let remaining = self.deadline.saturating_duration_since(Instant::now());
        // a timed-out snapshot cannot admit another source
        if remaining.is_zero() {
            return Err(LeaderboardSourceUnavailable);
        }
        let (send, receive) = mpsc::sync_channel(1);
        let _retained = self.runtime.spawn(async move {
            let result = tokio::time::timeout(remaining, work).await.ok().flatten();
            let _ = send.send(result);
        });
        receive
            .recv_timeout(remaining)
            .ok()
            .flatten()
            .ok_or(LeaderboardSourceUnavailable)
    }
}

struct DirectoryValues(Vec<DirectoryEntry>);

impl LeaderboardTerminalsRead for DirectoryValues {
    /// Lend terminal rows in the cache's canonical property order.
    fn with_public_values<T>(
        &self,
        use_values: impl FnOnce(&[LeaderboardTerminalSummary<'_>]) -> T,
    ) -> T {
        let rows = self
            .0
            .iter()
            .map(|entry| LeaderboardTerminalSummary {
                id: &entry.id,
                name: &entry.name,
                source_key: &entry.key,
            })
            .collect::<Vec<_>>();
        use_values(&rows)
    }
}

impl LeaderboardVesselsRead for DirectoryValues {
    /// Lend vessel rows in the cache's canonical property order.
    fn with_public_values<T>(
        &self,
        use_values: impl FnOnce(&[LeaderboardVesselSummary<'_>]) -> T,
    ) -> T {
        let rows = self
            .0
            .iter()
            .map(|entry| LeaderboardVesselSummary {
                id: &entry.id,
                name: &entry.name,
                source_key: &entry.key,
            })
            .collect::<Vec<_>>();
        use_values(&rows)
    }
}

impl LeaderboardSnapshotServices for Sources<'_> {
    type Content = PublicContent;
    type Terminals = DirectoryValues;
    type Vessels = DirectoryValues;
    type Leaderboard = Leaderboard;

    /// Start only the anonymous feature read, never a subject-specific flag.
    fn read_leaderboards_enabled(&self) -> Result<bool, LeaderboardSourceUnavailable> {
        let db = Arc::clone(&self.stores.features);
        self.read(async move {
            read_public_leaderboards_enabled(&mut db.effects())
                .await
                .ok()
        })
    }

    /// Read the actual public indexing policy and notices after feature admission.
    fn read_content(&self) -> Result<PublicContent, LeaderboardSourceUnavailable> {
        let db = Arc::clone(&self.stores.content);
        self.read(async move { read_public_content(&mut db.effects()).await.ok() })
    }

    /// Read labels from the retained terminal actor without scanning docks.
    fn read_terminals(&self) -> Result<DirectoryValues, LeaderboardSourceUnavailable> {
        let actor = Arc::clone(&self.stores.terminals);
        self.read(async move {
            actor
                .leaderboard_directory(Directory::Terminals)
                .await
                .map(DirectoryValues)
        })
    }

    /// Read only the current vessel metadata labels.
    fn read_vessels(&self) -> Result<DirectoryValues, LeaderboardSourceUnavailable> {
        let actor = Arc::clone(&self.stores.terminals);
        self.read(async move {
            actor
                .leaderboard_directory(Directory::Vessels)
                .await
                .map(DirectoryValues)
        })
    }

    /// Invoke the same privacy-filtered ranking service as the API route.
    fn read_leaderboard(
        &self,
        request: LeaderboardReadRequest<'_>,
    ) -> Result<Leaderboard, LeaderboardSourceUnavailable> {
        let rankings = Arc::clone(&self.stores.rankings);
        let flags = Arc::clone(&self.stores.features);
        let owned = PublicLeaderboardReadRequest {
            entity_id: request.entity_id.to_owned(),
            kind: match request.kind {
                LeaderboardEntityKind::Terminal => PublicLeaderboardKind::Terminal,
                LeaderboardEntityKind::Vessel => PublicLeaderboardKind::Vessel,
            },
            period: request.period,
        };
        self.read(async move {
            get_public_leaderboard(&mut rankings.effects(&flags), owned)
                .await
                .ok()
        })
    }
}
