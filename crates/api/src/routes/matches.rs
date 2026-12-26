//! Fixing a wrong match: searching the metadata provider for the entry a movie or a series
//! really is, picking it, and giving the title back to automatic matching
//! (docs/decisions.md, Fixing a wrong match).

use axum::extract::State;
use serde::{Deserialize, Serialize};
use truckbed_core::model::ItemKind;
use truckbed_db::items::Item;
use truckbed_metadata::{Candidate, Candidates, MatchError, TMDB};
use utoipa::{IntoParams, ToSchema};

use super::items::{ItemDetailDto, item_detail, visible_item};
use crate::error::{ApiError, ApiResult};
use crate::extract::{Json, Path, Query};
use crate::state::{AppState, CurrentUser, ManageLibraries};

const MAX_QUERY: usize = 200;

#[derive(Debug, Deserialize, IntoParams)]
#[serde(rename_all = "camelCase")]
#[into_params(parameter_in = Query)]
pub struct MatchCandidatesParams {
    /// Text to search for, at most 200 characters, or an id as a folder name carries it:
    /// `tmdbid-603`, `[imdbid-tt0133093]`, `tvdb-81189`. Without it the search starts from the
    /// title and year in the title's folder or file name.
    pub q: Option<String>,
    /// Only entries of this year (1000–9999), or of any when there are none. Ignored without
    /// `q` and for an id.
    pub year: Option<i32>,
}

/// What a search for a title's entry found.
#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct MatchCandidates {
    /// What was searched for: `q`, or the title in the folder or file name.
    pub query: String,
    /// The year that went with it.
    pub year: Option<i32>,
    /// At most 20, in the provider's order.
    pub candidates: Vec<MatchCandidate>,
    /// The title that an NFO file beside the movie or series sets. It has no ids, so it stays
    /// whatever is picked. `null`: a pick sets the title.
    pub nfo_title: Option<String>,
}

/// An entry at the metadata provider that a title can be matched with.
#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct MatchCandidate {
    /// The metadata provider: `tmdb`.
    pub provider: String,
    /// The entry's id there.
    pub id: String,
    /// In the server's metadata language.
    pub title: String,
    /// When it differs from `title`.
    pub original_title: Option<String>,
    /// The year it was released or first aired.
    pub year: Option<i32>,
    pub overview: Option<String>,
    /// A small poster, at the provider's image host.
    pub poster_url: Option<String>,
    /// The title is matched with this entry.
    pub current: bool,
}

/// The entry a title really is, as a search result names it.
#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct PickMatchRequest {
    /// `tmdb`.
    pub provider: String,
    /// The entry's id there: digits.
    pub id: String,
}

impl From<Candidates> for MatchCandidates {
    fn from(c: Candidates) -> Self {
        Self {
            query: c.query,
            year: c.year,
            candidates: c.found.into_iter().map(Into::into).collect(),
            nfo_title: c.nfo_title,
        }
    }
}

impl From<Candidate> for MatchCandidate {
    fn from(c: Candidate) -> Self {
        Self {
            provider: c.provider.to_owned(),
            id: c.id,
            title: c.title,
            original_title: c.original_title,
            year: c.year,
            overview: c.overview,
            poster_url: c.poster_url,
            current: c.current,
        }
    }
}

/// A movie or a series the caller may see: like any item otherwise 404, and 400 for a season
/// or an episode.
async fn visible_title(state: &AppState, current: &CurrentUser, id: i64) -> ApiResult<Item> {
    let item = visible_item(state, current, id).await?;
    match item.kind {
        ItemKind::Movie | ItemKind::Series => Ok(item),
        ItemKind::Season | ItemKind::Episode => Err(MatchError::NotATitle.into()),
    }
}

/// Runs a change of a title's match, and queues the refresh of what follows from it. It is
/// carried through also when the caller hangs up meanwhile.
async fn carry_out(
    state: &AppState,
    change: impl Future<Output = Result<Vec<i64>, MatchError>> + Send + 'static,
) -> ApiResult<()> {
    let library = state.library.clone();
    let task = tokio::spawn(async move {
        let follow = change.await?;
        if !follow.is_empty() {
            library.queue_refresh(follow);
        }
        Ok::<_, MatchError>(())
    });
    Ok(task.await.map_err(ApiError::internal)??)
}

/// Searches the metadata provider for the entry a movie or a series really is. Needs the
/// `manage_libraries` permission.
#[utoipa::path(get, path = "/items/{id}/match/candidates", tag = "items",
    params(("id" = i64, Path, description = "Item id of a movie or a series"), MatchCandidatesParams),
    responses(
        (status = 200, body = MatchCandidates),
        (status = 400, description = "An unreadable query, or a season or an episode", body = truckbed_core::ApiErrorBody),
        (status = 401, body = truckbed_core::ApiErrorBody),
        (status = 403, body = truckbed_core::ApiErrorBody),
        (status = 404, body = truckbed_core::ApiErrorBody),
        (status = 409, description = "`metadata_off`: the built-in provider is turned off (`metadata.tmdb_enabled`)", body = truckbed_core::ApiErrorBody),
        (status = 502, description = "`provider_key_refused`: the provider refuses the server's API key", body = truckbed_core::ApiErrorBody),
        (status = 503, description = "`provider_unavailable`: the provider can't be reached, is busy or fails", body = truckbed_core::ApiErrorBody),
    ))]
pub async fn match_candidates(
    State(state): State<AppState>,
    ManageLibraries(manager): ManageLibraries,
    Path(id): Path<i64>,
    Query(params): Query<MatchCandidatesParams>,
) -> ApiResult<Json<MatchCandidates>> {
    let item = visible_title(&state, &manager, id).await?;
    let query = params.q.as_deref();
    if query.is_some_and(|q| q.chars().count() > MAX_QUERY) {
        return Err(ApiError::bad_request(format!(
            "The text to search for can have at most {MAX_QUERY} characters."
        )));
    }
    if params.year.is_some_and(|y| !(1000..=9999).contains(&y)) {
        return Err(ApiError::bad_request(
            "The year has to be between 1000 and 9999.",
        ));
    }
    let found = state.metadata.candidates(&item, query, params.year).await?;
    Ok(Json(found.into()))
}

/// Matches a movie or a series with an entry and keeps the match through scans and refreshes.
/// The answer has the entry's texts; its artwork, what plugins add, and a series' seasons and
/// episodes follow in the background. Needs the `manage_libraries` permission.
#[utoipa::path(put, path = "/items/{id}/match", tag = "items", request_body = PickMatchRequest,
    params(("id" = i64, Path, description = "Item id of a movie or a series")),
    responses(
        (status = 200, body = ItemDetailDto),
        (status = 400, description = "An unreadable body, no such provider, not an id there, or a season or an episode", body = truckbed_core::ApiErrorBody),
        (status = 401, body = truckbed_core::ApiErrorBody),
        (status = 403, body = truckbed_core::ApiErrorBody),
        (status = 404, body = truckbed_core::ApiErrorBody),
        (status = 409, description = "`metadata_off`: the built-in provider is turned off (`metadata.tmdb_enabled`)", body = truckbed_core::ApiErrorBody),
        (status = 422, description = "`entry_not_found`: the provider has no such entry", body = truckbed_core::ApiErrorBody),
        (status = 502, description = "`provider_key_refused`: the provider refuses the server's API key", body = truckbed_core::ApiErrorBody),
        (status = 503, description = "`provider_unavailable`: the provider can't be reached, is busy or fails; `unavailable`: the title is being refreshed", body = truckbed_core::ApiErrorBody),
    ))]
pub async fn pick_match(
    State(state): State<AppState>,
    ManageLibraries(manager): ManageLibraries,
    Path(id): Path<i64>,
    Json(req): Json<PickMatchRequest>,
) -> ApiResult<Json<ItemDetailDto>> {
    visible_title(&state, &manager, id).await?;
    if req.provider != TMDB {
        return Err(ApiError::bad_request(format!(
            "There is no such provider to match with; it has to be `{TMDB}`."
        )));
    }
    let digits = req.id.bytes().all(|b| b.is_ascii_digit());
    let Some(entry) = req.id.parse::<i64>().ok().filter(|_| digits) else {
        return Err(ApiError::bad_request(
            "The provider's ids are whole numbers.",
        ));
    };
    let metadata = state.metadata.clone();
    carry_out(&state, async move { metadata.pick(id, entry).await }).await?;
    Ok(Json(item_detail(&state, &manager, id).await?))
}

/// Gives a movie or a series back to automatic matching: by its NFO file, the ids in its
/// folder or file name, or a search. A title nobody picked an entry for stays as it is. Needs
/// the `manage_libraries` permission.
#[utoipa::path(delete, path = "/items/{id}/match", tag = "items",
    params(("id" = i64, Path, description = "Item id of a movie or a series")),
    responses(
        (status = 200, body = ItemDetailDto),
        (status = 400, description = "A season or an episode", body = truckbed_core::ApiErrorBody),
        (status = 401, body = truckbed_core::ApiErrorBody),
        (status = 403, body = truckbed_core::ApiErrorBody),
        (status = 404, body = truckbed_core::ApiErrorBody),
        (status = 502, description = "`provider_key_refused`: the provider refuses the server's API key", body = truckbed_core::ApiErrorBody),
        (status = 503, description = "`provider_unavailable`: the provider can't be reached, is busy or fails; `unavailable`: the title is being refreshed", body = truckbed_core::ApiErrorBody),
    ))]
pub async fn take_back_match(
    State(state): State<AppState>,
    ManageLibraries(manager): ManageLibraries,
    Path(id): Path<i64>,
) -> ApiResult<Json<ItemDetailDto>> {
    visible_title(&state, &manager, id).await?;
    let metadata = state.metadata.clone();
    carry_out(&state, async move { metadata.take_back(id).await }).await?;
    Ok(Json(item_detail(&state, &manager, id).await?))
}
