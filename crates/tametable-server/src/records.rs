//! `/api/…` over the records: reading, editing, the graphs, the map, issues.

use crate::events::{announce, hashes, mutate};
use crate::{ApiError, ApiResult, AppState, geocode, library, reply};
use axum::{
    Json,
    body::Bytes,
    extract::{Query, State},
    http::StatusCode,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tametable_core::vault::Record;

/// Light entry for the finder and the record browser.
#[derive(Serialize)]
struct Summary<'a> {
    id: &'a str,
    kind: &'a str,
    title: &'a str,
    aliases: &'a [String],
    tags: &'a [String],
    parent: Option<&'a str>,
    path: &'a str,
    hash: &'a str,
}

fn summary(r: &Record) -> Summary<'_> {
    Summary {
        id: &r.id,
        kind: &r.kind,
        title: &r.title,
        aliases: &r.aliases,
        tags: &r.tags,
        parent: r.parent.as_deref(),
        path: &r.path,
        hash: &r.hash,
    }
}

/// Id, title and kind of a record: what the map lists as related.
#[derive(Serialize)]
struct Brief<'a> {
    id: &'a str,
    title: &'a str,
    kind: &'a str,
}

#[derive(Deserialize)]
pub(crate) struct IdQuery {
    id: String,
}

pub(crate) async fn list(State(s): State<AppState>) -> ApiResult {
    let v = s.vault.read().await;
    reply(v.records.values().map(summary).collect::<Vec<_>>())
}

pub(crate) async fn config(State(s): State<AppState>) -> ApiResult {
    reply(&s.vault.read().await.config)
}

pub(crate) async fn get(State(s): State<AppState>, Query(q): Query<IdQuery>) -> ApiResult {
    let v = s.vault.read().await;
    let r = v.get(&q.id)?;
    let text = v.read(&q.id)?;
    reply(json!({ "record": r, "text": text }))
}

#[derive(Deserialize)]
pub(crate) struct PutBody {
    text: String,
    base_hash: Option<String>,
}

/// Editor saves. Not announced: the saving editor would race its own write.
pub(crate) async fn put(
    State(s): State<AppState>,
    Query(q): Query<IdQuery>,
    Json(b): Json<PutBody>,
) -> ApiResult {
    let mut v = s.vault.write().await;
    let hash = v.write(&q.id, &b.text, b.base_hash.as_deref())?;
    reply(json!({ "hash": hash, "record": v.get(&q.id)? }))
}

#[derive(Deserialize)]
pub(crate) struct CreateBody {
    kind: Option<String>,
    parent: Option<String>,
    title: String,
    /// The body; when absent, the kind's template (if any) gives it.
    body: Option<String>,
}

pub(crate) async fn create(State(s): State<AppState>, Json(b): Json<CreateBody>) -> ApiResult {
    let body = b.body.as_deref();
    let id = match (b.parent.as_deref(), b.kind.as_deref()) {
        (Some(p), _) => mutate(&s, |v| v.create_child(p, &b.title, body)).await?,
        (None, Some(k)) => mutate(&s, |v| v.create(k, &b.title, body)).await?,
        (None, None) => return Err(ApiError::bad_request("kind or parent required")),
    };
    reply(json!({ "id": id }))
}

pub(crate) async fn delete(State(s): State<AppState>, Query(q): Query<IdQuery>) -> ApiResult {
    mutate(&s, |v| v.delete(&q.id)).await?;
    reply(json!({ "ok": true }))
}

#[derive(Deserialize)]
pub(crate) struct RenameBody {
    id: String,
    new_id: String,
}

pub(crate) async fn rename(State(s): State<AppState>, Json(b): Json<RenameBody>) -> ApiResult {
    let mut v = s.vault.write().await;
    let before = hashes(&v);
    let (new_id, n) = v.rename(&b.id, &b.new_id)?;
    announce(&s, &before, &v, Some((&b.id, &new_id)));
    reply(json!({ "rewrites": n, "id": new_id }))
}

#[derive(Deserialize)]
pub(crate) struct MoveBody {
    id: String,
    kind: String,
}

pub(crate) async fn move_kind(State(s): State<AppState>, Json(b): Json<MoveBody>) -> ApiResult {
    mutate(&s, |v| v.move_kind(&b.id, &b.kind)).await?;
    reply(json!({ "ok": true }))
}

#[derive(Deserialize)]
pub(crate) struct FieldBody {
    id: String,
    key: String,
    value: Option<Value>,
}

pub(crate) async fn set_field(State(s): State<AppState>, Json(b): Json<FieldBody>) -> ApiResult {
    let value = b.value.filter(|x| !x.is_null());
    let hash = mutate(&s, |v| v.set_field(&b.id, &b.key, value.as_ref())).await?;
    reply(json!({ "hash": hash }))
}

#[derive(Deserialize)]
pub(crate) struct AttachQuery {
    id: String,
    name: String,
}

pub(crate) async fn attach(
    State(s): State<AppState>,
    Query(q): Query<AttachQuery>,
    body: Bytes,
) -> ApiResult {
    let path = s.vault.write().await.attach(&q.id, &q.name, &body)?;
    reply(json!({ "path": path }))
}

pub(crate) async fn backlinks(State(s): State<AppState>, Query(q): Query<IdQuery>) -> ApiResult {
    let v = s.vault.read().await;
    v.get(&q.id)?;
    reply(
        v.backlinks(&q.id)
            .into_iter()
            .map(summary)
            .collect::<Vec<_>>(),
    )
}

pub(crate) async fn mentions(State(s): State<AppState>, Query(q): Query<IdQuery>) -> ApiResult {
    reply(s.vault.read().await.unlinked_mentions(&q.id)?)
}

#[derive(Deserialize)]
pub(crate) struct LinkMentionBody {
    from: String,
    target: String,
    start: usize,
    end: usize,
}

pub(crate) async fn link_mention(
    State(s): State<AppState>,
    Json(b): Json<LinkMentionBody>,
) -> ApiResult {
    let hash = mutate(&s, |v| v.link_mention(&b.from, &b.target, b.start, b.end)).await?;
    reply(json!({ "hash": hash }))
}

#[derive(Deserialize)]
pub(crate) struct SearchQuery {
    q: String,
    limit: Option<usize>,
}

/// Full-text search over the records (the UI joins hits to its summaries).
pub(crate) async fn search(State(s): State<AppState>, Query(q): Query<SearchQuery>) -> ApiResult {
    let v = s.vault.read().await;
    reply(v.search(&q.q, q.limit.unwrap_or(40).min(200)))
}

pub(crate) async fn scene_graph(State(s): State<AppState>) -> ApiResult {
    reply(s.vault.read().await.scene_graph())
}

pub(crate) async fn link_graph(State(s): State<AppState>) -> ApiResult {
    reply(json!({ "edges": s.vault.read().await.link_graph() }))
}

pub(crate) async fn issues(State(s): State<AppState>) -> ApiResult {
    let mut all = s.vault.read().await.issues.clone();
    all.extend(library::book_ref_issues(&s).await);
    reply(&all)
}

/// Records with `geo: [lat, lon]` (places, and any other kind given a
/// location) as GeoJSON, with the records referring to them.
pub(crate) async fn places(State(s): State<AppState>) -> ApiResult {
    let v = s.vault.read().await;
    let features: Vec<Value> = v
        .records
        .values()
        .filter_map(|r| {
            let geo = r.fields.get("geo")?.as_array()?;
            let lat = geo.first()?.as_f64()?;
            let lon = geo.get(1)?.as_f64()?;
            let related: Vec<Brief> = v
                .backlinks(&r.id)
                .into_iter()
                .map(|b| Brief {
                    id: &b.id,
                    title: &b.title,
                    kind: &b.kind,
                })
                .collect();
            Some(json!({
                "type": "Feature",
                "geometry": {"type": "Point", "coordinates": [lon, lat]},
                "properties": {
                    "id": r.id, "title": r.title, "kind": r.kind,
                    "address": r.fields.get("address"),
                    "related": related,
                }
            }))
        })
        .collect();
    reply(json!({ "type": "FeatureCollection", "features": features }))
}

#[derive(Deserialize)]
pub(crate) struct GeocodeQuery {
    q: String,
    limit: Option<usize>,
}

/// Address search (OpenStreetMap Nominatim): `{results: [{label, lat, lon, kind}]}`.
pub(crate) async fn geocode_search(Query(q): Query<GeocodeQuery>) -> ApiResult {
    let limit = q.limit.unwrap_or(6).clamp(1, 10);
    let results = geocode::search(q.q, limit)
        .await
        .map_err(|e| ApiError::new(StatusCode::BAD_GATEWAY, e))?;
    reply(json!({ "results": results }))
}
