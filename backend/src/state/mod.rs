pub mod disk_cache;
pub mod dll_refs;
pub mod downloads;
pub mod export;
pub mod extra_manifests;
pub mod manifest_cache;
pub mod mount;
pub mod store_index;
pub mod store_model;

use std::sync::{Arc, Mutex, RwLock};
use std::time::Instant;

use anyhow::{Context, Result};
use arc_swap::{ArcSwap, ArcSwapOption};
use steam_depot_vfs::chunk_store::{CdnChunkStore, FsCacheStore};
use steam_depot_vfs::fs::DepotManifestStore;
use steam_depot_vfs::{DepotStore, VfsError};
use tokio::sync::{broadcast, watch};

use self::downloads::ChunkService;
use self::extra_manifests::ExtraManifestsStore;
use self::mount::MountManager;
use self::store_index::StoreIndex;
use self::store_model::StoreModel;
use crate::config::Config;
use crate::history::FileHistoryProgress;
use crate::http::ApiError;
use crate::routes::diff::manifest::DeepDiffProgress;
use crate::steam::access::{ResumeGuard, SteamAccess};
use crate::steam::chunk_store::TrackedChunkStore;
use crate::steam::{AppId, DepotId, ManifestId, SteamClient, auth};

/// Concrete chunk-store stack used inside every opened manifest. Exposed
/// as an alias so per-manifest caches (e.g. the unity `Environment`)
/// can name the resolver type without re-typing the wrapping chain.
pub type SnapChunkStore = FsCacheStore<TrackedChunkStore<CdnChunkStore<SteamAccess>>>;
pub type Snapshot = DepotManifestStore<SnapChunkStore>;

#[derive(Clone)]
pub struct AppState {
    /// Authenticated Steam connection, or `None` until the user logs in
    /// via `/api/auth/login`. Swapped atomically so login/logout take
    /// effect without restarting the server. Read it through
    /// [`AppState::steam`] in request handlers to get a `401` when absent.
    pub steam: Arc<ArcSwapOption<SteamClient>>,
    /// Whether the saved session is still being resumed; Steam access waits for it meanwhile.
    resuming: Arc<watch::Sender<bool>>,
    /// The (at most one) in-progress interactive web login, so the auth
    /// status endpoint can report whether a code is needed.
    pub pending_login: auth::PendingLoginSlot,
    pub store: Arc<DepotStore>,
    /// Latest config. Updated atomically by `PATCH /api/config`; read
    /// via `state.config.load()` to get an `Arc<Config>` snapshot that
    /// the caller can hold across awaits without locking.
    pub config: Arc<ArcSwap<Config>>,
    /// Snapshot of the config as it was when this process started. Used
    /// to surface `restart_required` for fields that aren't live-reloadable
    /// (e.g. `store_root`, which is baked into `DepotStore`).
    pub initial_config: Arc<Config>,
    /// In-memory indexes derived from the on-disk store. Updated when new
    /// manifests are fetched.
    pub store_index: Arc<RwLock<StoreIndex>>,
    /// Derived from the cached manifests; dropped whole when they change.
    store_model: Arc<RwLock<StoreModelSlot>>,
    store_model_build: Arc<Mutex<()>>,
    pub downloads: Arc<ChunkService>,
    pub exports: Arc<export::ExportManager>,
    pub extra_manifests: Arc<ExtraManifestsStore>,
    pub mount: Arc<MountManager>,
    pub manifest_cache: Arc<manifest_cache::ManifestCache>,
    pub deep_diff_progress: broadcast::Sender<DeepDiffProgress>,
    pub file_history_progress: broadcast::Sender<FileHistoryProgress>,
    pub disk_cache: Arc<disk_cache::DiskCache>,
}

impl AppState {
    pub async fn init() -> Result<Self> {
        // The Steam connection is established lazily via `/api/auth/login`
        // (or an optional background env-var login, see `main`), so the
        // server can start without credentials.
        let config = Config::load_or_default()?;
        let store_root = config.store_root.clone();
        std::fs::create_dir_all(&store_root)
            .with_context(|| format!("creating store root {store_root}"))?;
        tracing::info!(root = %store_root, "depot store ready");
        let store = Arc::new(DepotStore::new(store_root.as_std_path().to_path_buf()));

        let index =
            StoreIndex::scan(&store).with_context(|| format!("scanning store {store_root}"))?;
        let store_index = Arc::new(RwLock::new(index));
        let downloads = ChunkService::spawn(store_index.clone());
        let exports = export::ExportManager::new(Arc::clone(&downloads));

        let extra_manifests = Arc::new(
            ExtraManifestsStore::load(&store_root)
                .with_context(|| format!("loading extra manifests from {store_root}"))?,
        );

        let mount = Arc::new(MountManager::new());

        Ok(Self {
            steam: Arc::new(ArcSwapOption::empty()),
            resuming: Arc::new(watch::channel(false).0),
            pending_login: Arc::default(),
            store,
            initial_config: Arc::new(config.clone()),
            config: Arc::new(ArcSwap::from_pointee(config)),
            store_index,
            store_model: Arc::default(),
            store_model_build: Arc::default(),
            downloads,
            exports,
            extra_manifests,
            mount,
            manifest_cache: Arc::new(manifest_cache::ManifestCache::new()),
            deep_diff_progress: broadcast::channel(64).0,
            file_history_progress: broadcast::channel(64).0,
            disk_cache: Arc::new(disk_cache::DiskCache::new(&store_root)),
        })
    }

    /// The current store model (manifest→chunk graph), built on a blocking thread if missing.
    pub async fn store_model(&self) -> Result<Arc<StoreModel>, ApiError> {
        if let Some(model) = self.built_store_model() {
            return Ok(model);
        }

        let state = self.clone();
        let model = tokio::task::spawn_blocking(move || state.build_store_model())
            .await
            .map_err(|e| ApiError::internal(format!("store model task panicked: {e}")))??;
        Ok(model)
    }

    /// Builds outside the slot's lock, so [`built_store_model`](Self::built_store_model) never
    /// waits for a build.
    fn build_store_model(&self) -> Result<Arc<StoreModel>, std::io::Error> {
        let _building = self
            .store_model_build
            .lock()
            .expect("store_model_build poisoned");
        if let Some(model) = self.built_store_model() {
            return Ok(model);
        }

        let generation = self
            .store_model
            .read()
            .expect("store_model poisoned")
            .generation;
        let model = Arc::new(StoreModel::build(&self.store)?);
        let mut slot = self.store_model.write().expect("store_model poisoned");
        // An invalidation during the build means `model` may miss a manifest.
        if slot.generation == generation {
            slot.model = Some(Arc::clone(&model));
        }
        Ok(model)
    }

    /// The store model if it is already built; unlike [`store_model`](Self::store_model) it
    /// never builds one.
    pub fn built_store_model(&self) -> Option<Arc<StoreModel>> {
        self.store_model
            .read()
            .expect("store_model poisoned")
            .model
            .clone()
    }

    pub fn invalidate_store_model(&self) {
        let mut slot = self.store_model.write().expect("store_model poisoned");
        slot.model = None;
        slot.generation += 1;
    }

    /// The authenticated Steam client, or a `401` error when the user
    /// hasn't logged in yet. Request handlers that touch Steam should go
    /// through this so the logged-out case is a clean `Unauthorized`.
    pub async fn steam(&self) -> Result<Arc<SteamClient>, ApiError> {
        self.steam_access()
            .client()
            .await
            .ok_or_else(|| ApiError::unauthorized("not logged in to Steam"))
    }

    pub fn steam_access(&self) -> SteamAccess {
        SteamAccess::new(Arc::clone(&self.steam), self.resuming.subscribe())
    }

    pub fn begin_resume(&self) -> ResumeGuard {
        ResumeGuard::new(Arc::clone(&self.resuming))
    }

    pub fn is_resuming(&self) -> bool {
        *self.resuming.borrow()
    }

    /// Fires on every change that [`AuthStatus`](crate::routes::auth::AuthStatus) reflects.
    pub fn auth_changes(&self) -> (watch::Receiver<()>, watch::Receiver<bool>) {
        (self.pending_login.subscribe(), self.resuming.subscribe())
    }

    /// Install a freshly authenticated connection (login).
    pub fn set_steam(&self, client: SteamClient) {
        self.steam.store(Some(Arc::new(client)));
        self.pending_login.notify();
    }

    /// Drop the current connection (logout). The cached refresh token is
    /// kept on disk so the next login can skip the password.
    pub fn clear_steam(&self) {
        self.steam.store(None);
        self.pending_login.notify();
    }

    /// Fetch (or load from cache) a manifest and record it as indexed.
    pub async fn open_manifest(
        &self,
        app_id: AppId,
        depot_id: DepotId,
        manifest_id: ManifestId,
        branch: &str,
    ) -> Result<Snapshot, VfsError> {
        let started = Instant::now();
        let downloads = Arc::clone(&self.downloads);
        // A manifest on disk opens without Steam; fetches through it wait for the login.
        let snap = self
            .store
            .open_depot_manifest_with_chunks(
                Arc::new(self.steam_access()),
                app_id.0,
                depot_id.0,
                manifest_id.0,
                branch,
                move |cdn| TrackedChunkStore::new(cdn, downloads),
            )
            .await?;
        let fresh = self
            .store_index
            .write()
            .expect("store_index poisoned")
            .add_manifest(app_id, snap.manifest());
        if fresh {
            // A newly-cached manifest changes the manifest→chunk graph.
            self.invalidate_store_model();
            self.mount.register(app_id, depot_id, manifest_id, branch);
        }
        tracing::trace!(
            depot_id = %depot_id,
            manifest_id = %manifest_id,
            branch,
            cached = !fresh,
            time = ?started.elapsed(),
            "opened manifest"
        );
        Ok(snap)
    }
}

#[derive(Default)]
struct StoreModelSlot {
    model: Option<Arc<StoreModel>>,
    /// Bumped by every invalidation.
    generation: u64,
}
