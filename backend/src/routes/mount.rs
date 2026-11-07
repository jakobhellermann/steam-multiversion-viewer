// TODO(ai-review): review for style and correctness
//! `/api/mount/*` — toggle the depot filesystem and report its state.

use std::sync::Arc;

use axum::Json;
use axum::extract::State;

use crate::http::ApiError;
use crate::routes::game_info::cached_game_info;
use crate::routes::library::{AppInfo, app_info_cache_key, app_manifest_refs};
use crate::state::AppState;
use crate::state::mount::{
    MountControlError, MountDeps, MountNaming, MountStatus, ProjfsEnableOutcome,
    prompt_enable_projfs,
};

/// Result of `POST /api/mount/start`.
#[derive(serde::Serialize, utoipa::ToSchema)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum StartResult {
    /// Mount is up at `mountpoint`.
    Mounted {
        #[schema(value_type = String)]
        mountpoint: std::path::PathBuf,
    },
    /// ProjFS wasn't enabled; a UAC prompt to enable it was shown. The user
    /// retries the mount afterwards.
    ProjfsPrompt { outcome: ProjfsEnableOutcome },
}

/// Start depot mount
#[utoipa::path(
    post,
    path = "/api/mount/start",
    tag = "mount",
    responses((status = 200, body = StartResult))
)]
#[tracing::instrument(skip_all)]
pub async fn start(State(state): State<AppState>) -> Result<Json<StartResult>, ApiError> {
    let steam = state.steam().await?; // 401 if not logged in
    let cfg = state.config.load();
    // Snapshot the index under its lock so we can drop it before
    // entering Mount::start (which acquires the mount's own lock).
    let index_snapshot = state
        .store_index
        .read()
        .expect("store_index poisoned")
        .indexed()
        .collect::<Vec<_>>();
    // the current manifests of every app whose info is cached, so an app shows
    // up once it was looked at, before any of its manifests is downloaded
    let heads: Vec<_> = state
        .disk_cache
        .list::<AppInfo>("app_info")?
        .into_iter()
        .flat_map(|(_, info)| {
            app_manifest_refs(&info, &[])
                .into_iter()
                .map(move |r| (info.appid, r.depot_id, r.manifest_id, r.branch))
        })
        .collect();
    let mountpoint = cfg.mountpoint.as_std_path().to_path_buf();
    let result = state
        .mount
        .start_with(
            mountpoint,
            tokio::runtime::Handle::current(),
            MountDeps {
                steam,
                store: Arc::clone(&state.store),
                downloads: Arc::clone(&state.downloads),
                naming: cfg.mount_by_name.then(|| mount_naming(&state)),
            },
            index_snapshot.into_iter(),
            &state.extra_manifests,
            heads,
        )
        .await;
    match result {
        Ok(MountStatus::Mounted { mountpoint }) => Ok(Json(StartResult::Mounted { mountpoint })),
        Ok(MountStatus::Idle | MountStatus::Unsupported) => {
            Err(ApiError::internal("mount start returned no mount"))
        }
        // ProjFS is off: prompt for elevation (UAC). We don't auto-mount —
        // the user retries the mount after enabling.
        Err(MountControlError::ProjFsNotEnabled) => {
            let outcome = tokio::task::spawn_blocking(prompt_enable_projfs)
                .await
                .map_err(|e| ApiError::internal(e.to_string()))?
                .map_err(mount_err)?;
            Ok(Json(StartResult::ProjfsPrompt { outcome }))
        }
        Err(e) => Err(mount_err(e)),
    }
}

/// Stop depot mount
#[utoipa::path(
    post,
    path = "/api/mount/stop",
    tag = "mount",
    responses((status = 200, body = MountStatus))
)]
#[tracing::instrument(skip_all)]
pub async fn stop(State(state): State<AppState>) -> Result<Json<MountStatus>, ApiError> {
    state.mount.stop().await.map_err(mount_err)?;
    Ok(Json(state.mount.status()))
}

/// Depot mount status
#[utoipa::path(
    get,
    path = "/api/mount/status",
    tag = "mount",
    responses((status = 200, body = MountStatus))
)]
#[tracing::instrument(skip_all)]
pub async fn status(State(state): State<AppState>) -> Json<MountStatus> {
    Json(state.mount.status())
}

fn mount_naming(state: &AppState) -> MountNaming {
    let names_state = state.clone();
    let version_state = state.clone();
    MountNaming {
        app_name: Arc::new(move |appid| {
            Ok(names_state
                .disk_cache
                .read::<AppInfo>(&app_info_cache_key(appid))?
                .map(|(info, _)| info.name))
        }),
        version: Arc::new(move |appid, depot_id, manifest_id, branch| {
            let state = version_state.clone();
            Box::pin(async move {
                let info = cached_game_info(&state, appid, depot_id, manifest_id, &branch)
                    .await
                    .map_err(|e| std::io::Error::other(e.message))?;
                Ok(info.game_version().map(str::to_owned))
            })
        }),
    }
}

fn mount_err(e: MountControlError) -> ApiError {
    use axum::http::StatusCode;
    let status = match &e {
        MountControlError::AlreadyMounted | MountControlError::NotMounted => StatusCode::CONFLICT,
        MountControlError::Unsupported => StatusCode::NOT_IMPLEMENTED,
        _ => StatusCode::INTERNAL_SERVER_ERROR,
    };
    tracing::error!(error = %e, source = ?source_chain(&e), "mount control failed");
    ApiError::new(status, e.to_string())
}

fn source_chain(err: &dyn std::error::Error) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = err.source();
    while let Some(e) = cur {
        out.push(e.to_string());
        cur = e.source();
    }
    out
}
