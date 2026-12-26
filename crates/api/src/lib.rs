//! The TruckBed HTTP API.
//!
//! Routes are declared with `utoipa` annotations, and the OpenAPI document is built from
//! the same router, so the spec can't drift from the code. `openapi.json` at the repo root
//! is generated from [`openapi`], and every client is generated from that file.
//!
//! Conventions:
//! * versioned routes live under `/api/v1`; `/health` is unversioned (it's for orchestrators);
//! * JSON bodies use `camelCase`; times are unix milliseconds;
//! * a request body names only fields its route defines: one it doesn't is a 400 (`extract.rs`);
//! * errors are `{ "code": "...", "message": "..." }` ([`ApiErrorBody`]) with a matching status,
//!   also for a request no handler can read (the extractors in `extract.rs`);
//! * authentication: see [`state::CurrentUser`].

use axum::Router;
use axum::extract::State;
use axum::http::{Method, StatusCode};
use axum::routing::any;
use truckbed_core::{ApiErrorBody, Health, HealthStatus, ServerInfo};
use utoipa::openapi::security::{ApiKey, ApiKeyValue, HttpAuthScheme, HttpBuilder, SecurityScheme};
use utoipa::{Modify, OpenApi};
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

pub mod accounts;
pub mod branding;
pub mod dto;
pub mod emails;
pub mod error;
mod extract;
mod images;
pub mod playbacks;
pub mod routes;
pub mod state;
pub mod stream_tokens;

pub use error::{ApiError, ApiResult};
pub use state::{AppState, AppStateInner, AuthConfig, Lifecycle};

use extract::Json;
use routes::{
    account, auth, history, invites, items, libraries, logo, matches, metrics, notifications,
    playback, playlists, plugins, roles, security, series, settings, system, themes, users, views,
};

#[derive(OpenApi)]
#[openapi(
    info(
        title = "TruckBed API",
        description = "HTTP API of the TruckBed media server. Generated from the server code.\n\n\
            Errors have the body `ApiErrorBody`: a stable `code` for programs and a `message` \
            that says what is wrong. Each operation lists the ones it can answer, except four \
            that any operation can:\n\n\
            - 405 `method_not_allowed`: the path doesn't take this method; `Allow` lists those \
            it does.\n\
            - 413 `payload_too_large`: the request body is larger than the operation takes.\n\
            - 415 `unsupported_media_type`: the body has to be JSON, with \
            `Content-Type: application/json`.\n\
            - 500 `internal`: something failed in the server, and its log says what; \
            `transcode_failed` when it is the conversion of a video.\n\n\
            Everywhere, a body or query that can't be read is a 400 `bad_request`, and so is a \
            body with a field the operation doesn't define: the `message` names the field. (For \
            a setting that doesn't exist, the code is `invalid_settings`.) A path parameter that \
            can't be read is a 404 `not_found`, like one that names nothing. Every operation that \
            needs a sign-in can answer 403: \
            `mfa_setup_required` while the account still has to set up two-step sign-in, and \
            `forbidden` for a cookie sent from another origin or a stream token of another \
            URL.",
        license(name = "GPL-3.0-or-later", identifier = "GPL-3.0-or-later"),
    ),
    tags(
        (name = "system", description = "Server status and information"),
        (name = "auth", description = "Setup, sign-in and sessions"),
        (name = "users", description = "Accounts, roles and invites (the `manage_users` permission), and your own profile"),
        (name = "libraries", description = "Libraries and scanning"),
        (name = "items", description = "Browsing movies and shows"),
        (name = "playback", description = "Streaming and watch state"),
        (name = "history", description = "Watch history and statistics"),
        (name = "playlists", description = "Your own playlists (when your role has them)"),
        (name = "settings", description = "Server settings (each section needs its settings area)"),
        (name = "plugins", description = "Plugins (the `manage_plugins` permission)"),
    ),
    // Types only referenced from parameters must be listed, or their $refs dangle.
    components(schemas(
        ApiErrorBody,
        truckbed_core::events::Event,
        truckbed_core::model::ImageKind,
        truckbed_core::model::Permission,
        // The built-in themes' ids: theme ids are plain strings in the bodies that carry them.
        truckbed_core::model::BuiltinTheme,
        truckbed_core::logs::LogLevel,
        dto::LibraryActivity,
        dto::SortField,
        dto::SortOrder,
        // Only referenced from the `filter` query parameter (JSON).
        dto::FilterGroup,
        dto::FilterRule,
        dto::FilterField,
        dto::FilterOp,
        dto::FilterMatch,
        // Only referenced from the `range` query parameter.
        metrics::MetricsRange,
    )),
    modifiers(&Security),
    security(("bearer" = []), ("cookie" = [])),
)]
struct ApiDoc;

/// The contract of the plugins' own routes (registered by hand in [`api_router`]).
#[derive(OpenApi)]
#[openapi(paths(plugins::plugin_http), modifiers(&PluginRoutesDoc))]
struct PluginRoutesDoc;

/// One handler serves every method: each gets an operation id of its own, and only the
/// methods that send a body have one.
impl Modify for PluginRoutesDoc {
    fn modify(&self, openapi: &mut utoipa::openapi::OpenApi) {
        for item in openapi.paths.paths.values_mut() {
            for (method, operation, body) in [
                ("get", &mut item.get, false),
                ("post", &mut item.post, true),
                ("put", &mut item.put, true),
                ("patch", &mut item.patch, true),
                ("delete", &mut item.delete, false),
            ] {
                if let Some(operation) = operation {
                    operation.operation_id = Some(format!("plugin_http_{method}"));
                    if body {
                        if let Some(utoipa::openapi::RefOr::T(request_body)) =
                            &mut operation.request_body
                        {
                            request_body.required = Some(utoipa::openapi::Required::False);
                        }
                    } else {
                        operation.request_body = None;
                    }
                }
            }
        }
    }
}

struct Security;

impl Modify for Security {
    fn modify(&self, openapi: &mut utoipa::openapi::OpenApi) {
        let components = openapi.components.get_or_insert_with(Default::default);
        components.add_security_scheme(
            "bearer",
            SecurityScheme::Http(HttpBuilder::new().scheme(HttpAuthScheme::Bearer).build()),
        );
        components.add_security_scheme(
            "cookie",
            SecurityScheme::ApiKey(ApiKey::Cookie(ApiKeyValue::new(state::SESSION_COOKIE))),
        );
    }
}

fn api_router() -> OpenApiRouter<AppState> {
    let v1 = OpenApiRouter::new()
        .routes(routes!(system_info))
        .routes(routes!(logo::get_logo, logo::delete_logo))
        .routes(routes!(openapi_json))
        .routes(routes!(auth::setup_status, auth::setup))
        .routes(routes!(auth::login))
        .routes(routes!(auth::logout))
        .routes(routes!(auth::me))
        .routes(routes!(auth::change_password))
        .routes(routes!(account::options))
        .routes(routes!(account::signup))
        .routes(routes!(account::invite_info))
        .routes(routes!(account::verify_email))
        .routes(routes!(account::request_reset))
        .routes(routes!(account::confirm_reset))
        .routes(routes!(account::mfa_login))
        .routes(routes!(account::passkey_start))
        .routes(routes!(account::passkey_finish))
        .routes(routes!(account::quick_connect_start))
        .routes(routes!(account::quick_connect_poll))
        .routes(routes!(account::quick_connect_approve))
        .routes(routes!(account::test_email))
        .routes(routes!(security::totp_status, security::totp_begin))
        .routes(routes!(security::totp_confirm))
        .routes(routes!(security::totp_disable))
        .routes(routes!(security::new_recovery_codes))
        .routes(routes!(security::list_passkeys))
        .routes(routes!(security::passkey_register_start))
        .routes(routes!(security::passkey_register_finish))
        .routes(routes!(security::rename_passkey))
        .routes(routes!(security::remove_passkey))
        .routes(routes!(security::reset_user_mfa))
        .routes(routes!(invites::list_invites, invites::create_invite))
        .routes(routes!(invites::delete_invite))
        .routes(routes!(roles::list_roles, roles::create_role))
        .routes(routes!(roles::update_role, roles::delete_role))
        .routes(routes!(themes::get_appearance, themes::put_appearance))
        .routes(routes!(themes::list_themes, themes::create_theme))
        .routes(routes!(themes::update_theme, themes::delete_theme))
        .routes(routes!(users::list_users, users::create_user))
        .routes(routes!(users::update_user, users::delete_user))
        .routes(routes!(users::get_preferences, users::update_preferences))
        .routes(routes!(users::update_me))
        .routes(routes!(users::put_avatar, users::delete_avatar))
        .routes(routes!(users::get_avatar))
        .routes(routes!(users::my_devices, users::sign_out_other_devices))
        .routes(routes!(users::sign_out_device))
        .routes(routes!(users::user_devices, users::sign_out_user))
        .routes(routes!(users::send_password_reset))
        .routes(routes!(
            libraries::list_libraries,
            libraries::create_library
        ))
        .routes(routes!(
            libraries::get_library,
            libraries::update_library,
            libraries::delete_library
        ))
        .routes(routes!(libraries::scan_library))
        .routes(routes!(libraries::scan_all))
        .routes(routes!(libraries::activity))
        .routes(routes!(libraries::pause_index))
        .routes(routes!(libraries::resume_index))
        .routes(routes!(libraries::directories))
        .routes(routes!(items::list_items))
        .routes(routes!(items::list_item_ids))
        .routes(routes!(items::genre_sections))
        .routes(routes!(views::list_views, views::create_view))
        .routes(routes!(views::update_view, views::delete_view))
        .routes(routes!(
            playlists::list_playlists,
            playlists::create_playlist
        ))
        .routes(routes!(
            playlists::get_playlist,
            playlists::rename_playlist,
            playlists::delete_playlist
        ))
        .routes(routes!(playlists::add_to_playlist))
        .routes(routes!(playlists::remove_from_playlist))
        .routes(routes!(playlists::move_entry))
        .routes(routes!(items::filter_options))
        .routes(routes!(items::similar))
        .routes(routes!(items::get_item))
        .routes(routes!(items::children))
        .routes(routes!(series::next_episode))
        .routes(routes!(
            series::get_track_preferences,
            series::put_track_preferences
        ))
        .routes(routes!(items::resume))
        .routes(routes!(items::latest))
        .routes(routes!(items::search))
        .routes(routes!(items::match_items))
        .routes(routes!(items::image))
        .routes(routes!(items::stream))
        .routes(routes!(items::progress))
        .routes(routes!(items::mark_played, items::mark_unplayed))
        .routes(routes!(items::refresh))
        .routes(routes!(items::bulk_played))
        .routes(routes!(items::bulk_refresh))
        .routes(routes!(matches::match_candidates))
        .routes(routes!(matches::pick_match, matches::take_back_match))
        .routes(routes!(playback::start_playback))
        .routes(routes!(playback::list_sessions))
        .routes(routes!(playback::master))
        .routes(routes!(playback::rendition_file))
        .routes(routes!(playback::session_info, playback::stop_playback))
        .routes(routes!(playback::stop_with_message))
        .routes(routes!(playback::send_message))
        .routes(routes!(playback::message_everyone))
        .routes(routes!(playback::subtitle))
        .routes(routes!(playback::hardware))
        .routes(routes!(history::my_history, history::clear_my_history))
        .routes(routes!(history::remove_my_entry))
        .routes(routes!(history::my_statistics))
        .routes(routes!(history::user_history, history::clear_user_history))
        .routes(routes!(history::remove_user_entry))
        .routes(routes!(history::user_statistics))
        .routes(routes!(history::most_played))
        .routes(routes!(history::user_totals))
        .routes(routes!(settings::get_settings))
        .routes(routes!(settings::put_section))
        .routes(routes!(settings::audit_log))
        .routes(routes!(settings::export))
        .routes(routes!(settings::import))
        .routes(routes!(settings::restart))
        .routes(routes!(system::logs))
        .routes(routes!(system::problems))
        .routes(routes!(metrics::metrics))
        .routes(routes!(
            notifications::list_destinations,
            notifications::create_destination
        ))
        .routes(routes!(
            notifications::update_destination,
            notifications::delete_destination
        ))
        .routes(routes!(notifications::test_destination))
        .routes(routes!(notifications::notification_options))
        .routes(routes!(system::events))
        .routes(routes!(plugins::list_plugins))
        .routes(routes!(plugins::rescan_plugins))
        .routes(routes!(plugins::get_plugin, plugins::remove_plugin))
        .routes(routes!(plugins::enable_plugin))
        .routes(routes!(plugins::disable_plugin))
        .routes(routes!(plugins::run_plugin_task))
        .routes(routes!(plugins::ui_extensions))
        .routes(routes!(
            plugins::get_plugin_settings,
            plugins::put_plugin_settings
        ))
        // A plugin's own routes. The wildcard is registered by hand, since a documented path
        // can't hold one; the contract gets the same handler as `/plugins/{id}/http/{path}`.
        // Every method reaches the handler, so one no route lists is a 404 like an unlisted
        // path.
        .route("/plugins/{id}/http/{*path}", any(plugins::plugin_http))
        .merge(OpenApiRouter::with_openapi(PluginRoutesDoc::openapi()))
        // The logo's body is read with its own limit (`branding::MAX_LOGO_BYTES`).
        .routes(routes!(logo::put_logo))
        // Plugin files are larger than the default body limit.
        .merge(
            OpenApiRouter::new()
                .routes(routes!(plugins::install_plugin))
                .layer(axum::extract::DefaultBodyLimit::max(
                    truckbed_plugin_host::MAX_PLUGIN_BYTES,
                )),
        );
    OpenApiRouter::with_openapi(ApiDoc::openapi())
        .routes(routes!(health))
        .nest(truckbed_core::API_PREFIX, v1)
}

/// The API router, without UI serving or middleware. `/api` and unknown paths below it get a
/// JSON 404, and a method a path doesn't serve a JSON 405; everything else is left to the
/// caller's fallback (the web UI). Also starts the watch
/// for playbacks that end by themselves ([`playbacks::spawn_reaper`]) and the watch history
/// writer ([`playbacks::spawn_history_writer`]) and the notifier, so call it inside the
/// runtime. Failed conversions are published as `transcode_failed` from then on.
pub fn router(state: AppState) -> Router {
    playbacks::spawn_reaper(&state);
    playbacks::spawn_history_writer(&state);
    state
        .notifications
        .start(&state.bus, notifications::smtp_source(&state));
    let bus = state.bus.clone();
    state
        .transcoder
        .on_failure(std::sync::Arc::new(move |failure| {
            bus.publish(truckbed_core::events::Event::TranscodeFailed {
                session_id: failure.session_id,
                user_id: failure.user_id,
                item_id: failure.item_id,
                error: failure.error,
            });
        }));
    let (router, _) = api_router().split_for_parts();
    router
        .method_not_allowed_fallback(method_not_allowed)
        .route("/api", any(api_not_found))
        .route("/api/", any(api_not_found))
        .route("/api/{*rest}", any(api_not_found))
        .with_state(state)
}

/// The OpenAPI document describing [`router`].
pub fn openapi() -> utoipa::openapi::OpenApi {
    let (_, mut doc) = api_router().split_for_parts();
    doc.info.version = truckbed_core::SERVER_VERSION.to_owned();
    doc
}

async fn api_not_found() -> ApiError {
    ApiError::not_found("endpoint")
}

/// axum adds the `Allow` header.
async fn method_not_allowed(method: Method) -> ApiError {
    ApiError::new(
        StatusCode::METHOD_NOT_ALLOWED,
        "method_not_allowed",
        format!("this endpoint doesn't take {method}"),
    )
}

/// Liveness check for Docker/Kubernetes/systemd. Always `200 {"status":"ok"}` while the
/// server is accepting requests.
#[utoipa::path(get, path = "/health", tag = "system", security(),
    responses((status = 200, description = "Server is up", body = Health)))]
async fn health() -> Json<Health> {
    Json(Health {
        status: HealthStatus::Ok,
    })
}

/// Public information about this server: its name and its logo. Needs no authentication,
/// so clients can show which server they're talking to before login.
#[utoipa::path(get, path = "/system/info", tag = "system", security(),
    responses((status = 200, description = "Server information", body = ServerInfo)))]
async fn system_info(State(state): State<AppState>) -> Json<ServerInfo> {
    Json(ServerInfo {
        logo_url: state.branding.logo().map(|logo| logo.url()),
        ..ServerInfo::current(state.server_name.clone())
    })
}

/// This API's OpenAPI document.
#[utoipa::path(get, path = "/openapi.json", tag = "system", security(),
    responses((status = 200, description = "OpenAPI 3.1 document", content_type = "application/json")))]
async fn openapi_json() -> Json<utoipa::openapi::OpenApi> {
    Json(openapi())
}

#[cfg(test)]
mod tests {
    /// Generated clients name an operation by its id: two handlers with the same name in
    /// different modules would share one, and one of them would get the other's types.
    #[test]
    fn operation_ids_are_unique() {
        let doc = serde_json::to_value(super::openapi()).unwrap();
        let mut ids: Vec<&str> = doc["paths"]
            .as_object()
            .unwrap()
            .values()
            .flat_map(|ops| ops.as_object().unwrap().values())
            .filter_map(|op| op["operationId"].as_str())
            .collect();
        let count = ids.len();
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), count, "a repeated operationId");
    }
}
