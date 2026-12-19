//! `/patch.gfi` — the patch as a file the BROWSER carries, in both directions.
//!
//! A copy in and a copy out, not a second save semantics: `save_path` is untouched, so Ctrl-S keeps
//! meaning "overwrite the file this patch came from".

use axum::body::Bytes;
use axum::extract::State;
use axum::http::{header, StatusCode};
use axum::response::{IntoResponse, Response};
use serde_json::json;

use crate::AppState;

/// The name the browser's Save dialog opens with: the open patch's own filename, or a default.
/// A quote or a control character would end the header field it sits in, so neither survives.
fn download_name(state: &AppState) -> String {
    let kept = |c: char| !c.is_control() && !"\"\\".contains(c);
    state
        .save_path
        .lock()
        .as_deref()
        .and_then(|p| std::path::Path::new(p).file_name().map(|n| n.to_string_lossy().replace(|c| !kept(c), "_")))
        .filter(|n| !n.is_empty())
        .unwrap_or_else(|| "patch.gfi".into())
}

/// What a pack of the open patch takes, under the graph lock the caller holds, so the manifest and
/// the workspace describe one moment: every live node's state and the wide variables written into
/// `mount`, then the manifest and the custom types it bundles. A save and a download both pack this.
pub(crate) fn taken(state: &AppState, g: &mut goofi_graph::Graph, mount: &std::path::Path) -> Result<(String, Vec<(String, std::path::PathBuf)>), String> {
    g.persist();
    g.persist_variables(mount)?;
    Ok((g.serialize(), crate::bundled_custom(state, g)))
}

/// Pack the open patch into `path` as a save packs it, without making `path` the patch's home or
/// touching its unsaved mark: a copy to go back to.
pub(crate) fn pack_to(state: &AppState, path: &std::path::Path) -> Result<(), String> {
    let held = state.hold_mount().ok_or("the session has no workspace")?;
    let mount = held.path();
    let (manifest, extra) = taken(state, &mut state.graph.lock(), &mount)?;
    goofi_graph::archive::write_gfi(path, &manifest, &mount, &extra)
}

/// Pack the open patch, its mount held through the zip so a load meanwhile cannot delete it.
fn pack(state: &AppState) -> Result<Vec<u8>, String> {
    let held = state.hold_mount().ok_or("the session has no workspace")?;
    let mount = held.path();
    let tmp = crate::nonce_hex().and_then(|n| goofi_transport::scratch(state.hub.id(), &format!("export-{n}.gfi")))?;
    let tmp = goofi_supervisor::scope::PathLease::new(tmp);
    let (manifest, extra) = taken(state, &mut state.graph.lock(), &mount)?;
    let packed = goofi_graph::archive::write_gfi(tmp.path(), &manifest, &mount, &extra);
    packed.and_then(|()| std::fs::read(tmp.path()).map_err(|e| format!("{}: {e}", tmp.path().display())))
}

/// `GET /patch.gfi` — pack the open patch and hand it over.
pub(crate) async fn download(State(state): State<AppState>) -> Response {
    match crate::blocking(&state, pack).await {
        Ok(bytes) => (
            [
                (header::CONTENT_TYPE, "application/octet-stream".to_string()),
                (
                    header::CONTENT_DISPOSITION,
                    format!("attachment; filename=\"{}\"", download_name(&state)),
                ),
            ],
            bytes,
        )
            .into_response(),
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, e).into_response(),
    }
}

/// `POST /patch.gfi` — replace the open patch with the uploaded archive, through the real `load`
/// op. `adopt: false`, because the staged copy is deleted the moment the load returns.
pub(crate) async fn upload(State(state): State<AppState>, body: Bytes) -> Response {
    let tmp = match crate::nonce_hex().and_then(|n| goofi_transport::scratch(state.hub.id(), &format!("import-{n}.gfi"))) {
        Ok(tmp) => goofi_supervisor::scope::PathLease::new(tmp),
        Err(e) => return (StatusCode::INTERNAL_SERVER_ERROR, e).into_response(),
    };
    if let Err(e) = std::fs::write(tmp.path(), &body) {
        return (StatusCode::INTERNAL_SERVER_ERROR, format!("{}: {e}", tmp.path().display())).into_response();
    }
    let Some(path) = tmp.path().to_str().map(str::to_string) else {
        return (StatusCode::INTERNAL_SERVER_ERROR, "the temp directory's name is not UTF-8\n").into_response();
    };
    let load = crate::blocking(&state, move |s| s.call("session load", json!({ "path": path, "adopt": false }), "upload"));
    match load.await {
        Ok(_) => (StatusCode::OK, "loaded\n").into_response(),
        Err(e) => (StatusCode::BAD_REQUEST, format!("{e}\n")).into_response(),
    }
}
