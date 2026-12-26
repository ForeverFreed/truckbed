//! Browsing items, artwork, direct playback and watch state.

use std::path::{Path as FsPath, PathBuf};

use axum::body::Body;
use axum::extract::{FromRequest, State};
use axum::http::{HeaderValue, Request, StatusCode, header};
use axum::response::{IntoResponse, Response};
use serde::{Deserialize, Serialize};
use tower_http::services::ServeFile;
use truckbed_core::events::Event;
use truckbed_core::model::{ImageKind, ItemKind, MatchSource, Permission, PlayMode, PlaybackState};
use truckbed_db::filter::{GenreSection, ListQuery, SortBy};
use truckbed_db::images;
use truckbed_db::items;
use truckbed_db::matches;
use truckbed_db::media;
use truckbed_db::user_data;
use utoipa::ToSchema;

use crate::dto::{
    BulkFailure, BulkIdsRequest, BulkPlayedRequest, BulkResult, ChildItemDto, ExternalId,
    FilterGroup, GenreSectionDto, GenreSections, HomeParams, ImageParams, ItemIds, ItemPage,
    ItemSummaryDto, LibraryFilterOptions, ListItemsParams, MatchKind, MatchRequest, MatchResult,
    MediaFileDto, ParentRef, ProgressDto, ProgressRequest, Resolution, SearchParams, SortField,
    SortOrder, StopReason, StreamParams, UserDataDto, file_details_hidden, summaries,
};
use crate::error::{ApiError, ApiResult};
use crate::extract::{Json, Path, Query};
use crate::state::{AppState, CurrentUser, ManageLibraries};

/// Loads an item the user may see, or 404 (also for items in libraries they can't access,
/// so ids don't leak, and for ones missing from disk, which are hidden from everyone).
pub(crate) async fn visible_item(
    state: &AppState,
    current: &CurrentUser,
    id: i64,
) -> ApiResult<items::Item> {
    items::get(&state.db, id)
        .await?
        .filter(|i| i.missing_since.is_none() && current.user.can_access_library(i.library_id))
        .ok_or_else(|| ApiError::not_found("item"))
}

/// Top-level items (movies or series) of a library, sorted and paged.
#[utoipa::path(get, path = "/libraries/{id}/items", tag = "items",
    params(("id" = i64, Path, description = "Library id"), ListItemsParams),
    responses(
        (status = 200, body = ItemPage),
        (status = 400, body = truckbed_core::ApiErrorBody),
        (status = 401, body = truckbed_core::ApiErrorBody),
        (status = 403, description = "Sorting or filtering by file details, which your role hides", body = truckbed_core::ApiErrorBody),
        (status = 404, body = truckbed_core::ApiErrorBody),
    ))]
pub async fn list_items(
    State(state): State<AppState>,
    current: CurrentUser,
    Path(library_id): Path<i64>,
    Query(params): Query<ListItemsParams>,
) -> ApiResult<Json<ItemPage>> {
    let query = library_query(&state, &current, library_id, params).await?;
    let (rows, total) =
        items::list_top_level(&state.db, library_id, current.user.id, &query).await?;
    Ok(Json(ItemPage {
        items: summaries(rows, &current.user),
        total,
        offset: query.offset,
        limit: query.limit,
    }))
}

/// Ids of every match of a library view, in its order (selecting all for a bulk action).
/// Takes the same parameters as the items list; `limit` and `offset` are ignored.
#[utoipa::path(get, path = "/libraries/{id}/items/ids", tag = "items",
    params(("id" = i64, Path, description = "Library id"), ListItemsParams),
    responses(
        (status = 200, body = ItemIds),
        (status = 400, body = truckbed_core::ApiErrorBody),
        (status = 401, body = truckbed_core::ApiErrorBody),
        (status = 403, description = "Sorting or filtering by file details, which your role hides", body = truckbed_core::ApiErrorBody),
        (status = 404, body = truckbed_core::ApiErrorBody),
    ))]
pub async fn list_item_ids(
    State(state): State<AppState>,
    current: CurrentUser,
    Path(library_id): Path<i64>,
    Query(params): Query<ListItemsParams>,
) -> ApiResult<Json<ItemIds>> {
    let query = library_query(&state, &current, library_id, params).await?;
    let ids = items::list_top_level_ids(&state.db, library_id, current.user.id, &query).await?;
    Ok(Json(ItemIds { ids }))
}

/// The genre sections of a library view (grouping by genre): one per genre with its number
/// of titles, alphabetical, then the titles without a genre. Takes the same parameters as the
/// items list; the sort, `genre`, `noGenre`, `limit` and `offset` don't change the answer.
#[utoipa::path(get, path = "/libraries/{id}/items/genres", tag = "items",
    params(("id" = i64, Path, description = "Library id"), ListItemsParams),
    responses(
        (status = 200, body = GenreSections),
        (status = 400, body = truckbed_core::ApiErrorBody),
        (status = 401, body = truckbed_core::ApiErrorBody),
        (status = 403, body = truckbed_core::ApiErrorBody),
        (status = 404, body = truckbed_core::ApiErrorBody),
    ))]
pub async fn genre_sections(
    State(state): State<AppState>,
    current: CurrentUser,
    Path(library_id): Path<i64>,
    Query(params): Query<ListItemsParams>,
) -> ApiResult<Json<GenreSections>> {
    let query = library_query(&state, &current, library_id, params).await?;
    let (sections, total) =
        items::genre_sections(&state.db, library_id, current.user.id, &query).await?;
    Ok(Json(GenreSections {
        sections: sections
            .into_iter()
            .map(|s| GenreSectionDto {
                genre: s.genre,
                count: s.count,
            })
            .collect(),
        total,
    }))
}

/// A library view's query from the request, after checking the library is the user's to see.
async fn library_query(
    state: &AppState,
    current: &CurrentUser,
    library_id: i64,
    params: ListItemsParams,
) -> ApiResult<ListQuery> {
    if !current.user.can_access_library(library_id)
        || truckbed_db::libraries::get(&state.db, library_id)
            .await?
            .is_none()
    {
        return Err(ApiError::not_found("library"));
    }
    // The order and the matches would tell what the hidden fields don't.
    if !current.user.file_details
        && (params.sort.is_file_detail()
            || params.resolution.is_some()
            || params.codec.is_some()
            || params.hdr.is_some()
            || params.min_size.is_some()
            || params.max_size.is_some())
    {
        return Err(file_details_hidden());
    }
    let list = |s: &Option<String>| -> Vec<String> {
        s.as_deref()
            .unwrap_or("")
            .split(',')
            .map(str::trim)
            .filter(|v| !v.is_empty())
            .map(str::to_owned)
            .collect()
    };
    let mut resolutions = Vec::new();
    for r in list(&params.resolution) {
        let r = Resolution::parse(&r).ok_or_else(|| {
            ApiError::bad_request(format!("unknown resolution {r:?} (sd, hd, fhd, uhd)"))
        })?;
        resolutions.push(r.to_db());
    }
    let expr = match params
        .filter
        .as_deref()
        .map(str::trim)
        .filter(|f| !f.is_empty())
    {
        Some(json) => {
            let group = filter_param(json).await?;
            if !current.user.file_details && group.uses_file_details() {
                return Err(file_details_hidden());
            }
            Some(group.to_db().map_err(ApiError::bad_request)?)
        }
        None => None,
    };
    let genre = match (params.genre.as_deref().map(str::trim), params.no_genre) {
        (Some(_), Some(true)) => {
            return Err(ApiError::bad_request(
                "genre and noGenre can't be used together",
            ));
        }
        (Some(g), _) if g.is_empty() || g.chars().count() > 200 => {
            return Err(ApiError::bad_request("genre is 1–200 characters"));
        }
        (Some(g), _) => Some(GenreSection::Named(g.to_owned())),
        (None, Some(true)) => Some(GenreSection::Without),
        (None, _) => None,
    };
    Ok(ListQuery {
        sort: sort_by(params.sort),
        descending: matches!(params.order, SortOrder::Desc),
        search: params.search,
        played: params.played,
        resolutions,
        video_codecs: list(&params.codec),
        hdr: params.hdr,
        added_within_days: params.added_within_days,
        min_size: params.min_size,
        max_size: params.max_size,
        missing_metadata: params.missing_metadata,
        expr,
        genre,
        limit: params.limit.unwrap_or(100).clamp(1, 500),
        offset: params.offset.max(0),
    })
}

/// The `filter` query parameter: a [`FilterGroup`] as JSON. It is read like the request body
/// `{"filter": …}`, by the extractor that reads those, so a field no filter has is refused
/// as it is in a saved view.
async fn filter_param(json: &str) -> ApiResult<FilterGroup> {
    #[derive(Deserialize)]
    struct Params {
        filter: FilterGroup,
    }

    // First on its own: what isn't a filter is said of the parameter, not of a body, and what
    // gets past here is one JSON value.
    serde_json::from_str::<FilterGroup>(json)
        .map_err(|e| ApiError::bad_request(format!("filter: {e}")))?;
    let request = Request::builder()
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(format!(r#"{{"filter":{json}}}"#)))
        .map_err(ApiError::internal)?;
    let Json(Params { filter }) = Json::from_request(request, &()).await?;
    Ok(filter)
}

fn sort_by(field: SortField) -> SortBy {
    match field {
        SortField::Title => SortBy::Title,
        SortField::DateAdded => SortBy::DateAdded,
        SortField::ReleaseDate => SortBy::ReleaseDate,
        SortField::Rating => SortBy::Rating,
        SortField::Runtime => SortBy::Runtime,
        SortField::Size => SortBy::Size,
        SortField::Resolution => SortBy::Resolution,
    }
}

/// The values a library's filter menus can offer (only those present in it).
#[utoipa::path(get, path = "/libraries/{id}/filters", tag = "items",
    params(("id" = i64, Path, description = "Library id")),
    responses(
        (status = 200, body = LibraryFilterOptions),
        (status = 401, body = truckbed_core::ApiErrorBody),
        (status = 403, body = truckbed_core::ApiErrorBody),
        (status = 404, body = truckbed_core::ApiErrorBody),
    ))]
pub async fn filter_options(
    State(state): State<AppState>,
    current: CurrentUser,
    Path(library_id): Path<i64>,
) -> ApiResult<Json<LibraryFilterOptions>> {
    if !current.user.can_access_library(library_id)
        || truckbed_db::libraries::get(&state.db, library_id)
            .await?
            .is_none()
    {
        return Err(ApiError::not_found("library"));
    }
    let genres = items::genres(&state.db, library_id).await?;
    if !current.user.file_details {
        return Ok(Json(LibraryFilterOptions {
            resolutions: Vec::new(),
            video_codecs: Vec::new(),
            hdr: false,
            genres,
        }));
    }
    let (video_codecs, resolutions, hdr) = items::filter_options(&state.db, library_id).await?;
    Ok(Json(LibraryFilterOptions {
        resolutions: resolutions.into_iter().map(Resolution::from_db).collect(),
        video_codecs,
        hdr,
        genres,
    }))
}

/// Titles like this one (shared genres), for the details page's “More like this” row.
#[utoipa::path(get, path = "/items/{id}/similar", tag = "items",
    params(("id" = i64, Path, description = "Item id"), HomeParams),
    responses(
        (status = 200, body = [ItemSummaryDto]),
        (status = 400, body = truckbed_core::ApiErrorBody),
        (status = 401, body = truckbed_core::ApiErrorBody),
        (status = 403, body = truckbed_core::ApiErrorBody),
        (status = 404, body = truckbed_core::ApiErrorBody),
    ))]
pub async fn similar(
    State(state): State<AppState>,
    current: CurrentUser,
    Path(id): Path<i64>,
    Query(params): Query<HomeParams>,
) -> ApiResult<Json<Vec<ItemSummaryDto>>> {
    visible_item(&state, &current, id).await?;
    let scope = library_scope(&current, params.library_id)?;
    let rows = items::similar(
        &state.db,
        id,
        current.user.id,
        scope.as_deref(),
        params.limit.unwrap_or(20),
    )
    .await?;
    Ok(Json(summaries(rows, &current.user)))
}

#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ItemDetailDto {
    #[serde(flatten)]
    pub summary: ItemSummaryDto,
    pub original_title: Option<String>,
    pub overview: Option<String>,
    pub tagline: Option<String>,
    pub official_rating: Option<String>,
    pub genres: Vec<String>,
    pub studios: Vec<String>,
    pub external_ids: Vec<ExternalId>,
    /// Where a movie's or a series' match at the metadata provider came from. `null`: it has
    /// none, or it was matched before the server kept track and not refreshed since. Only
    /// included with the `manage_libraries` permission, and not for seasons and episodes.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schema(value_type = Option<MatchSource>)]
    pub match_source: Option<Option<MatchSource>>,
    /// Nearest first: season, then series (for episodes).
    pub parents: Vec<ParentRef>,
    pub files: Vec<MediaFileDto>,
    pub play_count: i64,
    pub last_played_at: Option<i64>,
}

/// Everything about one item, including its files and streams.
#[utoipa::path(get, path = "/items/{id}", tag = "items",
    params(("id" = i64, Path, description = "Item id")),
    responses(
        (status = 200, body = ItemDetailDto),
        (status = 401, body = truckbed_core::ApiErrorBody),
        (status = 403, body = truckbed_core::ApiErrorBody),
        (status = 404, body = truckbed_core::ApiErrorBody),
    ))]
pub async fn get_item(
    State(state): State<AppState>,
    current: CurrentUser,
    Path(id): Path<i64>,
) -> ApiResult<Json<ItemDetailDto>> {
    Ok(Json(item_detail(&state, &current, id).await?))
}

/// [`get_item`]'s answer.
pub(crate) async fn item_detail(
    state: &AppState,
    current: &CurrentUser,
    id: i64,
) -> ApiResult<ItemDetailDto> {
    let item = visible_item(state, current, id).await?;
    let summary = items::summary(&state.db, id, current.user.id)
        .await?
        .ok_or_else(|| ApiError::not_found("item"))?;
    let data = user_data::get(&state.db, current.user.id, id).await?;
    let mut files = Vec::new();
    for file in media::files_for_item(&state.db, id).await? {
        let streams = media::streams(&state.db, file.id).await?;
        let subs = media::external_subtitles(&state.db, file.id).await?;
        let chapters = media::chapters(&state.db, file.id).await?;
        files.push(MediaFileDto::new(
            file,
            streams,
            subs,
            chapters,
            &current.user,
        ));
    }
    let parents = items::ancestors(&state.db, id)
        .await?
        .into_iter()
        .map(|p| ParentRef {
            id: p.id,
            kind: p.kind,
            title: p.title,
            index_number: p.index_number,
        })
        .collect();
    let external_ids = items::external_ids(&state.db, id)
        .await?
        .into_iter()
        .map(|(provider, value)| ExternalId { provider, value })
        .collect();
    let top_level = matches!(item.kind, ItemKind::Movie | ItemKind::Series);
    let match_source = if top_level && current.user.can(Permission::ManageLibraries) {
        Some(matches::get(&state.db, id).await?.and_then(|m| m.source))
    } else {
        None
    };

    Ok(ItemDetailDto {
        summary: ItemSummaryDto::for_user(summary, &current.user),
        original_title: item.original_title,
        overview: item.overview,
        tagline: item.tagline,
        official_rating: item.official_rating,
        genres: item.genres,
        studios: item.studios,
        external_ids,
        match_source,
        parents,
        files,
        play_count: data.play_count,
        last_played_at: data.last_played_at,
    })
}

/// Seasons of a series, or episodes of a season.
#[utoipa::path(get, path = "/items/{id}/children", tag = "items",
    params(("id" = i64, Path, description = "Item id")),
    responses(
        (status = 200, body = [ChildItemDto]),
        (status = 401, body = truckbed_core::ApiErrorBody),
        (status = 403, body = truckbed_core::ApiErrorBody),
        (status = 404, body = truckbed_core::ApiErrorBody),
    ))]
pub async fn children(
    State(state): State<AppState>,
    current: CurrentUser,
    Path(id): Path<i64>,
) -> ApiResult<Json<Vec<ChildItemDto>>> {
    visible_item(&state, &current, id).await?;
    Ok(Json(
        items::children(&state.db, id, current.user.id)
            .await?
            .into_iter()
            .map(|child| ChildItemDto::for_user(child, &current.user))
            .collect(),
    ))
}

fn library_scope(current: &CurrentUser, library_id: Option<i64>) -> ApiResult<Option<Vec<i64>>> {
    match library_id {
        Some(id) if current.user.can_access_library(id) => Ok(Some(vec![id])),
        Some(_) => Err(ApiError::not_found("library")),
        None => Ok(AppState::library_filter(&current.user)),
    }
}

/// Partially watched movies and episodes ("Continue watching"), most recently played first.
/// The server's `playback.continue_watching_count` and `playback.continue_watching_weeks`
/// bound it: at most that many, played within that many weeks. `limit` can ask for fewer,
/// not more.
#[utoipa::path(get, path = "/items/resume", tag = "items", params(HomeParams),
    responses(
        (status = 200, body = [ItemSummaryDto]),
        (status = 400, body = truckbed_core::ApiErrorBody),
        (status = 401, body = truckbed_core::ApiErrorBody),
        (status = 403, body = truckbed_core::ApiErrorBody),
        (status = 404, description = "`libraryId` names no library you can see", body = truckbed_core::ApiErrorBody),
    ))]
pub async fn resume(
    State(state): State<AppState>,
    current: CurrentUser,
    Query(params): Query<HomeParams>,
) -> ApiResult<Json<Vec<ItemSummaryDto>>> {
    let scope = library_scope(&current, params.library_id)?;
    let policy = state.playbacks.policy();
    let most = i64::from(policy.continue_watching_count.max(1));
    let since = (policy.continue_watching_weeks > 0).then(|| {
        truckbed_db::now_ms() - i64::from(policy.continue_watching_weeks) * 7 * 86_400_000
    });
    let rows = items::resume(
        &state.db,
        current.user.id,
        scope.as_deref(),
        since,
        params.limit.unwrap_or(most).min(most),
    )
    .await?;
    Ok(Json(summaries(rows, &current.user)))
}

/// Recently added movies and series.
#[utoipa::path(get, path = "/items/latest", tag = "items", params(HomeParams),
    responses(
        (status = 200, body = [ItemSummaryDto]),
        (status = 400, body = truckbed_core::ApiErrorBody),
        (status = 401, body = truckbed_core::ApiErrorBody),
        (status = 403, body = truckbed_core::ApiErrorBody),
        (status = 404, description = "`libraryId` names no library you can see", body = truckbed_core::ApiErrorBody),
    ))]
pub async fn latest(
    State(state): State<AppState>,
    current: CurrentUser,
    Query(params): Query<HomeParams>,
) -> ApiResult<Json<Vec<ItemSummaryDto>>> {
    let scope = library_scope(&current, params.library_id)?;
    let rows = items::latest(
        &state.db,
        current.user.id,
        scope.as_deref(),
        params.limit.unwrap_or(20),
    )
    .await?;
    Ok(Json(summaries(rows, &current.user)))
}

/// Movies, series and episodes matching a title search, across the libraries the user can
/// see.
#[utoipa::path(get, path = "/search", tag = "items", params(SearchParams),
    responses(
        (status = 200, body = [ItemSummaryDto]),
        (status = 400, body = truckbed_core::ApiErrorBody),
        (status = 401, body = truckbed_core::ApiErrorBody),
        (status = 403, body = truckbed_core::ApiErrorBody),
    ))]
pub async fn search(
    State(state): State<AppState>,
    current: CurrentUser,
    Query(params): Query<SearchParams>,
) -> ApiResult<Json<Vec<ItemSummaryDto>>> {
    let scope = AppState::library_filter(&current.user);
    let rows = items::search(
        &state.db,
        current.user.id,
        scope.as_deref(),
        &params.q,
        params.limit.unwrap_or(50),
    )
    .await?;
    Ok(Json(summaries(rows, &current.user)))
}

/// Most titles one `POST /items/match` looks for.
const MATCH_MAX_ITEMS: usize = 50;
/// Most ids of one looked-for title.
const MATCH_MAX_IDS: usize = 8;

/// A provider name: 1-32 of `a-z`, `0-9` and `_`.
fn match_provider_ok(provider: &str) -> bool {
    (1..=32).contains(&provider.len())
        && provider
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
}

/// Which of the given titles (by their ids at providers such as TMDB) are in the libraries
/// the user can see: for each, in order, the id of the movie or series, or null. Lets a
/// plugin's results leave out titles the library has.
#[utoipa::path(post, path = "/items/match", tag = "items", request_body = MatchRequest,
    responses(
        (status = 200, body = MatchResult),
        (status = 400, body = truckbed_core::ApiErrorBody),
        (status = 401, body = truckbed_core::ApiErrorBody),
        (status = 403, body = truckbed_core::ApiErrorBody),
    ))]
pub async fn match_items(
    State(state): State<AppState>,
    current: CurrentUser,
    Json(req): Json<MatchRequest>,
) -> ApiResult<Json<MatchResult>> {
    if req.items.len() > MATCH_MAX_ITEMS {
        return Err(ApiError::bad_request(format!(
            "at most {MATCH_MAX_ITEMS} titles at once"
        )));
    }
    let mut wanted = Vec::with_capacity(req.items.len());
    for item in req.items {
        if item.ids.len() > MATCH_MAX_IDS {
            return Err(ApiError::bad_request(format!(
                "at most {MATCH_MAX_IDS} ids per title"
            )));
        }
        for (provider, value) in &item.ids {
            if !match_provider_ok(provider) {
                return Err(ApiError::bad_request(
                    "a provider is 1-32 lowercase letters, digits or underscores",
                ));
            }
            if !(1..=64).contains(&value.chars().count()) {
                return Err(ApiError::bad_request("an id is 1-64 characters"));
            }
        }
        wanted.push(items::ExternalMatch {
            kind: match item.kind {
                MatchKind::Movie => ItemKind::Movie,
                MatchKind::Series => ItemKind::Series,
            },
            ids: item.ids.into_iter().collect(),
        });
    }
    let scope = AppState::library_filter(&current.user);
    let matches = items::match_external(&state.db, scope.as_deref(), &wanted).await?;
    Ok(Json(MatchResult { matches }))
}

/// Widths images are scaled to, so the cache holds a handful of variants per image.
const WIDTHS: &[u32] = &[160, 240, 320, 480, 640, 960, 1280, 1920];

fn bucket(width: u32) -> u32 {
    WIDTHS
        .iter()
        .copied()
        .find(|w| *w >= width)
        .unwrap_or(*WIDTHS.last().expect("non-empty"))
}

/// Artwork, optionally scaled down. With `?tag=` (from the item's `images`) the response is
/// immutable and cached for a year.
#[utoipa::path(get, path = "/items/{id}/images/{kind}", tag = "items",
    params(("id" = i64, Path, description = "Item id"), ("kind" = ImageKind, Path, description = "Image kind"), ImageParams),
    responses(
        (status = 200, description = "The image", content_type = "image/*"),
        (status = 206, description = "Partial content", content_type = "image/*"),
        (status = 304, description = "The client's copy is current"),
        (status = 400, body = truckbed_core::ApiErrorBody),
        (status = 401, body = truckbed_core::ApiErrorBody),
        (status = 403, body = truckbed_core::ApiErrorBody),
        (status = 404, body = truckbed_core::ApiErrorBody),
        (status = 412, description = "`precondition_failed`: the file isn't the version a condition in the headers asks for", body = truckbed_core::ApiErrorBody),
        (status = 416, description = "`range_not_satisfiable`: the range isn't in the file, or is more than one. `Content-Range` says the file's length", body = truckbed_core::ApiErrorBody),
    ))]
pub async fn image(
    State(state): State<AppState>,
    current: CurrentUser,
    Path((id, kind)): Path<(i64, ImageKind)>,
    Query(params): Query<ImageParams>,
    request: Request<Body>,
) -> ApiResult<Response> {
    visible_item(&state, &current, id).await?;
    let image = images::image(&state.db, id, kind)
        .await?
        .ok_or_else(|| ApiError::not_found("image"))?;
    let source = PathBuf::from(&image.path);
    let path = match params.max_width {
        Some(w) => {
            let width = bucket(w.max(1));
            let cache = state.image_cache.join(id.to_string());
            let keep_png = kind == ImageKind::Logo;
            let target = cache.join(format!(
                "{}-{width}-{}.{}",
                kind.as_str(),
                image.updated_at,
                if keep_png { "png" } else { "jpg" }
            ));
            let (src, dst) = (source.clone(), target.clone());
            crate::images::scaled(&target, move || resize(&src, &dst, width, keep_png))
                .await
                .map_err(|e| {
                    tracing::warn!(path = %source.display(), "cannot resize image: {e}");
                    ApiError::not_found("image")
                })?;
            target
        }
        None => source,
    };
    let mut response = serve_file(&path, request).await?;
    let cache = if params.tag == Some(image.updated_at) {
        "private, max-age=31536000, immutable"
    } else {
        "private, max-age=300"
    };
    response
        .headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static(cache));
    Ok(response)
}

/// Writes a scaled-down copy (never upscales; small sources are copied as-is), turned
/// upright.
fn resize(src: &FsPath, dst: &FsPath, width: u32, keep_png: bool) -> Result<(), String> {
    let img = crate::images::decode(
        image::ImageReader::open(src)
            .map_err(|e| e.to_string())?
            .with_guessed_format()
            .map_err(|e| e.to_string())?,
    )?;
    let img = if img.width() > width {
        let height = (u64::from(img.height()) * u64::from(width) / u64::from(img.width().max(1)))
            .max(1) as u32;
        img.resize_exact(width, height, image::imageops::FilterType::Lanczos3)
    } else {
        img
    };
    if let Some(dir) = dst.parent() {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    // Unique per call: two requests for the same picture never write the same file.
    static COUNTER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let tmp = dst.with_extension(format!(
        "tmp{}-{}",
        std::process::id(),
        COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    ));
    let write = || -> Result<(), String> {
        if keep_png {
            img.save_with_format(&tmp, image::ImageFormat::Png)
                .map_err(|e| e.to_string())?;
        } else {
            let file = std::fs::File::create(&tmp).map_err(|e| e.to_string())?;
            let mut writer = std::io::BufWriter::new(file);
            let encoder = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut writer, 85);
            img.to_rgb8()
                .write_with_encoder(encoder)
                .map_err(|e| e.to_string())?;
        }
        std::fs::rename(&tmp, dst).map_err(|e| e.to_string())
    };
    let result = write();
    if result.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    result
}

/// Answers with the file at `path`, or as much of it as the request's headers ask for. The
/// file service answers what it can't serve without a body: here that is an [`ApiError`].
pub(crate) async fn serve_file(path: &FsPath, request: Request<Body>) -> ApiResult<Response> {
    let response = ServeFile::new(path)
        .try_call(request)
        .await
        .map_err(ApiError::internal)?;
    let refused = |code, message| {
        // What a client needs to ask again: the file's length and version.
        let mut error = ApiError::new(response.status(), code, message);
        for name in [
            header::CONTENT_RANGE,
            header::ACCEPT_RANGES,
            header::ETAG,
            header::LAST_MODIFIED,
        ] {
            if let Some(value) = response.headers().get(&name) {
                error = error.with_header(name, value.clone());
            }
        }
        error
    };
    match response.status() {
        StatusCode::NOT_FOUND => Err(ApiError::not_found("file")),
        StatusCode::PRECONDITION_FAILED => Err(refused(
            "precondition_failed",
            "the file isn't the version this request asks for",
        )),
        StatusCode::RANGE_NOT_SATISFIABLE => Err(refused(
            "range_not_satisfiable",
            "ask for one range that is in the file",
        )),
        _ => Ok(response.map(Body::new).into_response()),
    }
}

/// The original media file, for direct play. Supports HTTP range requests (seeking). Use the
/// playback info's `url`: it carries the `session` the file is served to, only while that
/// playback is live and plays the file as it is. Each request counts as a sign of life.
#[utoipa::path(get, path = "/items/{id}/stream", tag = "playback",
    params(("id" = i64, Path, description = "Item id"), StreamParams),
    responses(
        (status = 200, description = "The file", content_type = "video/*"),
        (status = 206, description = "Partial content", content_type = "video/*"),
        (status = 304, description = "The client's copy is current"),
        (status = 400, description = "No `session`", body = truckbed_core::ApiErrorBody),
        (status = 401, body = truckbed_core::ApiErrorBody),
        (status = 403, body = truckbed_core::ApiErrorBody),
        (status = 404, description = "No such item or file, or no live direct-play session of the caller for it", body = truckbed_core::ApiErrorBody),
        (status = 412, description = "`precondition_failed`: the file isn't the version a condition in the headers asks for", body = truckbed_core::ApiErrorBody),
        (status = 416, description = "`range_not_satisfiable`: the range isn't in the file, or is more than one. `Content-Range` says the file's length", body = truckbed_core::ApiErrorBody),
    ))]
pub async fn stream(
    State(state): State<AppState>,
    current: CurrentUser,
    Path(id): Path<i64>,
    params: ApiResult<Query<StreamParams>>,
    request: Request<Body>,
) -> ApiResult<Response> {
    let item = visible_item(&state, &current, id).await?;
    if !item.kind.is_playable() {
        return Err(ApiError::bad_request(
            "only movies and episodes can be played",
        ));
    }
    let Query(params) = params?;
    // A converted or repackaged playback doesn't open the original: it may be converted to
    // fit the remote bitrate limit.
    let playback = state
        .playbacks
        .get(&params.session)
        .filter(|p| p.mode == PlayMode::Direct)
        .filter(|p| params.file_id.is_none_or(|file_id| file_id == p.file_id))
        .filter(|p| state.playbacks.touch(&p.id, current.user.id, id))
        .ok_or_else(|| ApiError::not_found("playback session"))?;
    let file = media::files_for_item(&state.db, id)
        .await?
        .into_iter()
        .find(|f| f.id == playback.file_id)
        .ok_or_else(|| ApiError::not_found("file"))?;
    let mut response = serve_file(FsPath::new(&file.path), request).await?;
    response.headers_mut().insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("private, no-transform"),
    );
    Ok(response)
}

/// Reports the playback position and what the player is doing (call every ~10 s, paused or
/// not, and on pause, resume and stop). A title that has played to its end is reported at its
/// full length once, which marks it watched, and its playback then ended with
/// `DELETE /playback/{session}`. A report that says `paused` at position 0 keeps the playback
/// like any other, but nothing has been watched yet: the resume point, the watched mark and
/// the time the title was last played stay as they are.
#[utoipa::path(post, path = "/items/{id}/progress", tag = "playback", request_body = ProgressRequest,
    params(("id" = i64, Path, description = "Item id")),
    responses(
        (status = 200, body = ProgressDto),
        (status = 400, description = "An unreadable body, or an item that isn't a movie or an episode", body = truckbed_core::ApiErrorBody),
        (status = 401, body = truckbed_core::ApiErrorBody),
        (status = 403, body = truckbed_core::ApiErrorBody),
        (status = 404, body = truckbed_core::ApiErrorBody),
    ))]
pub async fn progress(
    State(state): State<AppState>,
    current: CurrentUser,
    Path(id): Path<i64>,
    Json(req): Json<ProgressRequest>,
) -> ApiResult<Json<ProgressDto>> {
    let item = visible_item(&state, &current, id).await?;
    if !item.kind.is_playable() {
        return Err(ApiError::bad_request(
            "only movies and episodes have a position",
        ));
    }
    let duration = req.duration_ms.or(item.runtime_ms);
    let position_ms = req.position_ms.max(0);
    // Paused at its very start, a title hasn't been watched: only the playback hears of it.
    let unwatched = position_ms == 0 && req.state == Some(PlaybackState::Paused);
    if !unwatched {
        let was_played = user_data::get(&state.db, current.user.id, id).await?.played;
        let played =
            user_data::set_progress(&state.db, current.user.id, id, position_ms, duration).await?;
        // Reports go on through the credits of a title that counts as played: it became so once.
        if played && !was_played {
            state.bus.publish(Event::ItemPlayed {
                user_id: current.user.id,
                item_id: id,
                played: true,
            });
        } else if !played {
            state.bus.publish(Event::PlaybackProgress {
                user_id: current.user.id,
                item_id: id,
                position_ms,
            });
        }
    }
    let mut session_ended = false;
    let mut stop = None;
    if let Some(session) = &req.session_id {
        match state
            .playbacks
            .report(session, current.user.id, req.state, position_ms)
        {
            Some(event) => {
                crate::playbacks::keep_stream(&state, session, event.as_ref());
                if let Some(event) = event {
                    state.bus.publish(event);
                }
            }
            None => {
                session_ended = true;
                stop = state.playbacks.stop_info(session, current.user.id);
            }
        }
    }
    let data = user_data::get(&state.db, current.user.id, id).await?;
    // Taken last: nothing can fail after this, so a message isn't lost with an error.
    let messages = req
        .session_id
        .as_deref()
        .map(|session| state.playbacks.take_messages(session, current.user.id))
        .unwrap_or_default();
    Ok(Json(ProgressDto {
        position_ms: data.position_ms,
        played: data.played,
        session_ended,
        session_stopped: stop
            .as_ref()
            .is_some_and(|s| s.reason == StopReason::Stopped),
        stop_reason: stop.as_ref().map(|s| s.reason),
        stop_message: stop.and_then(|s| s.message),
        messages,
    }))
}

async fn set_played(
    state: &AppState,
    current: &CurrentUser,
    id: i64,
    played: bool,
) -> ApiResult<Json<UserDataDto>> {
    visible_item(state, current, id).await?;
    user_data::set_played(&state.db, current.user.id, id, played).await?;
    state.bus.publish(Event::ItemPlayed {
        user_id: current.user.id,
        item_id: id,
        played,
    });
    let data = user_data::get(&state.db, current.user.id, id).await?;
    // Series and seasons have no row of their own: they are watched when every episode is.
    let watched = items::watched(&state.db, id, current.user.id)
        .await?
        .ok_or_else(|| ApiError::not_found("item"))?;
    Ok(Json(UserDataDto {
        position_ms: data.position_ms,
        played: watched,
    }))
}

/// Marks an item watched. For a series or season: every episode in it.
#[utoipa::path(post, path = "/items/{id}/played", tag = "playback",
    params(("id" = i64, Path, description = "Item id")),
    responses(
        (status = 200, body = UserDataDto),
        (status = 401, body = truckbed_core::ApiErrorBody),
        (status = 403, body = truckbed_core::ApiErrorBody),
        (status = 404, body = truckbed_core::ApiErrorBody),
    ))]
pub async fn mark_played(
    State(state): State<AppState>,
    current: CurrentUser,
    Path(id): Path<i64>,
) -> ApiResult<Json<UserDataDto>> {
    set_played(&state, &current, id, true).await
}

/// Marks an item unwatched. For a series or season: every episode in it.
#[utoipa::path(delete, path = "/items/{id}/played", tag = "playback",
    params(("id" = i64, Path, description = "Item id")),
    responses(
        (status = 200, body = UserDataDto),
        (status = 401, body = truckbed_core::ApiErrorBody),
        (status = 403, body = truckbed_core::ApiErrorBody),
        (status = 404, body = truckbed_core::ApiErrorBody),
    ))]
pub async fn mark_unplayed(
    State(state): State<AppState>,
    current: CurrentUser,
    Path(id): Path<i64>,
) -> ApiResult<Json<UserDataDto>> {
    set_played(&state, &current, id, false).await
}

/// Re-fetches metadata for an item and everything below it. Needs the `manage_libraries`
/// permission.
#[utoipa::path(post, path = "/items/{id}/refresh", tag = "items",
    params(("id" = i64, Path, description = "Item id")),
    responses(
        (status = 202, description = "Refresh queued"),
        (status = 401, body = truckbed_core::ApiErrorBody),
        (status = 403, body = truckbed_core::ApiErrorBody),
        (status = 404, body = truckbed_core::ApiErrorBody),
    ))]
pub async fn refresh(
    State(state): State<AppState>,
    ManageLibraries(manager): ManageLibraries,
    Path(id): Path<i64>,
) -> ApiResult<StatusCode> {
    let ids = refresh_ids(&state, &manager, id).await?;
    state.library.queue_refresh(ids);
    Ok(StatusCode::ACCEPTED)
}

/// The item and everything below it, marked for a metadata refresh.
async fn refresh_ids(state: &AppState, current: &CurrentUser, id: i64) -> ApiResult<Vec<i64>> {
    let item = visible_item(state, current, id).await?;
    let descendants = matches!(item.kind, ItemKind::Series | ItemKind::Season);
    Ok(items::clear_metadata_refreshed(&state.db, item.id, descendants).await?)
}

const BULK_MAX: usize = 1000;

fn bulk_limit(ids: &[i64]) -> ApiResult<()> {
    if ids.len() > BULK_MAX {
        return Err(ApiError::bad_request(format!(
            "at most {BULK_MAX} items at once"
        )));
    }
    Ok(())
}

fn failure(id: i64, e: &ApiError) -> BulkFailure {
    BulkFailure {
        id,
        code: e.code().to_owned(),
        message: e.message().to_owned(),
    }
}

/// Marks many items watched or unwatched, in one step: a request that fails has marked none.
/// Items you can't see are left out and listed as failed.
#[utoipa::path(post, path = "/items/bulk/played", tag = "playback", request_body = BulkPlayedRequest,
    responses(
        (status = 200, body = BulkResult),
        (status = 400, body = truckbed_core::ApiErrorBody),
        (status = 401, body = truckbed_core::ApiErrorBody),
        (status = 403, body = truckbed_core::ApiErrorBody),
    ))]
pub async fn bulk_played(
    State(state): State<AppState>,
    current: CurrentUser,
    Json(req): Json<BulkPlayedRequest>,
) -> ApiResult<Json<BulkResult>> {
    bulk_limit(&req.ids)?;
    let scope = AppState::library_filter(&current.user);
    let user_id = current.user.id;
    let marked =
        user_data::set_played_all(&state.db, user_id, scope.as_deref(), &req.ids, req.played)
            .await?;
    let mut result = BulkResult::default();
    for id in req.ids {
        if !marked.contains(&id) {
            result
                .failed
                .push(failure(id, &ApiError::not_found("item")));
            continue;
        }
        state.bus.publish(Event::ItemPlayed {
            user_id,
            item_id: id,
            played: req.played,
        });
        result.succeeded.push(id);
    }
    Ok(Json(result))
}

/// Re-fetches metadata for many items. Carries on past items that fail. Needs the
/// `manage_libraries` permission.
#[utoipa::path(post, path = "/items/bulk/refresh", tag = "items", request_body = BulkIdsRequest,
    responses(
        (status = 200, body = BulkResult),
        (status = 400, body = truckbed_core::ApiErrorBody),
        (status = 401, body = truckbed_core::ApiErrorBody),
        (status = 403, body = truckbed_core::ApiErrorBody),
    ))]
pub async fn bulk_refresh(
    State(state): State<AppState>,
    ManageLibraries(manager): ManageLibraries,
    Json(req): Json<BulkIdsRequest>,
) -> ApiResult<Json<BulkResult>> {
    bulk_limit(&req.ids)?;
    let mut result = BulkResult::default();
    let mut queue = Vec::new();
    for id in req.ids {
        match refresh_ids(&state, &manager, id).await {
            Ok(ids) => {
                queue.extend(ids);
                result.succeeded.push(id);
            }
            Err(e) => result.failed.push(failure(id, &e)),
        }
    }
    if !queue.is_empty() {
        state.library.queue_refresh(queue);
    }
    Ok(Json(result))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn widths_bucket_up() {
        assert_eq!(bucket(1), 160);
        assert_eq!(bucket(300), 320);
        assert_eq!(bucket(320), 320);
        assert_eq!(bucket(5000), 1920);
    }

    #[test]
    fn concurrent_resizes_of_one_image_all_succeed() {
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("poster.png");
        image::RgbImage::from_pixel(640, 480, image::Rgb([200, 30, 30]))
            .save(&src)
            .unwrap();
        let dst = dir.path().join("cache").join("poster-320-1.jpg");
        std::thread::scope(|scope| {
            let runs: Vec<_> = (0..8)
                .map(|_| scope.spawn(|| resize(&src, &dst, 320, false)))
                .collect();
            for run in runs {
                run.join().unwrap().unwrap();
            }
        });
        let made = image::open(&dst).unwrap();
        assert_eq!((made.width(), made.height()), (320, 240));
        let left: Vec<_> = std::fs::read_dir(dst.parent().unwrap())
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        assert_eq!(left, ["poster-320-1.jpg"], "no temp file stays behind");
    }

    #[test]
    fn artwork_past_the_size_limit_is_not_decoded() {
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("poster.png");
        image::GrayImage::new(12_001, 1).save(&src).unwrap();
        let dst = dir.path().join("poster-320-1.jpg");
        assert!(resize(&src, &dst, 320, false).is_err());
        assert!(!dst.exists());
    }
}
