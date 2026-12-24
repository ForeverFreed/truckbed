//! Notification destinations (Server → Notifications): where the server tells its owner
//! what happens. Needs the `notifications` settings area. Delivery is
//! `truckbed_notifications`'; a destination's secret is write-only here.

use axum::extract::State;
use axum::http::StatusCode;
use truckbed_core::model::{DestinationKind, NotificationEvent};
use truckbed_db::notifications::{self as db, Destination, DestinationFields};

use crate::dto::{
    CreateDestinationRequest, NotificationDestination, NotificationEventInfo, NotificationOptions,
    NotificationTestResult, UpdateDestinationRequest,
};
use crate::error::{ApiError, ApiResult};
use crate::extract::{Json, Path};
use crate::state::{AppState, NotificationsArea};

fn dto(state: &AppState, d: Destination) -> NotificationDestination {
    NotificationDestination {
        last_error: state.notifications.failure(d.id).map(|f| f.error),
        secret_set: d.secret.is_some(),
        id: d.id,
        name: d.name,
        kind: d.kind,
        enabled: d.enabled,
        events: d.events,
        server_url: d.server_url,
        topic: d.topic,
        chat_id: d.chat_id,
        email: d.email,
        created_at: d.created_at,
        updated_at: d.updated_at,
    }
}

/// Text from a request: trimmed, `None` when empty.
fn given(text: Option<String>) -> Option<String> {
    text.map(|t| t.trim().to_owned()).filter(|t| !t.is_empty())
}

fn name(name: &str) -> ApiResult<String> {
    let name = name.trim();
    if name.is_empty() {
        return Err(ApiError::bad_request("a destination needs a name"));
    }
    if name.chars().count() > 64 || name.chars().any(char::is_control) {
        return Err(ApiError::bad_request(
            "a destination's name is up to 64 characters, without line breaks",
        ));
    }
    Ok(name.to_owned())
}

/// Each event once, in [`NotificationEvent::ALL`]'s order.
fn events(mut events: Vec<NotificationEvent>) -> Vec<NotificationEvent> {
    events.sort_by_key(|e| NotificationEvent::ALL.iter().position(|a| a == e));
    events.dedup();
    events
}

fn url(text: &str, what: &str) -> ApiResult<String> {
    truckbed_notifications::http_url(text)
        .map_err(|e| ApiError::bad_request(format!("{what}: {e}")))
}

/// Checks a destination as it would be stored, keeping only the fields its kind uses.
fn checked(mut d: DestinationFields) -> ApiResult<DestinationFields> {
    d.name = name(&d.name)?;
    d.events = events(d.events);
    if let Some(secret) = &d.secret
        && (secret.len() > 2048 || secret.chars().any(char::is_control))
    {
        return Err(ApiError::bad_request(
            "the secret is up to 2048 characters, on one line",
        ));
    }
    let needs_secret = |what: &str| ApiError::bad_request(format!("enter {what}"));
    let (server_url, topic, chat_id, email) = match d.kind {
        DestinationKind::Discord | DestinationKind::Webhook => {
            let secret = d
                .secret
                .as_deref()
                .ok_or_else(|| needs_secret("the webhook URL"))?;
            d.secret = Some(url(secret, "the webhook URL")?);
            (None, None, None, None)
        }
        DestinationKind::Ntfy => {
            let server = d
                .server_url
                .as_deref()
                .ok_or_else(|| ApiError::bad_request("enter the ntfy server's URL"))?;
            let topic = d
                .topic
                .clone()
                .ok_or_else(|| ApiError::bad_request("enter the ntfy topic"))?;
            if topic.len() > 64
                || !topic
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
            {
                return Err(ApiError::bad_request(
                    "an ntfy topic is up to 64 letters, digits, `-` and `_`",
                ));
            }
            (
                Some(url(server, "the ntfy server")?),
                Some(topic),
                None,
                None,
            )
        }
        DestinationKind::Telegram => {
            let token = d
                .secret
                .as_deref()
                .ok_or_else(|| needs_secret("the bot token"))?;
            let looks_right = token.split_once(':').is_some_and(|(id, rest)| {
                !id.is_empty()
                    && id.chars().all(|c| c.is_ascii_digit())
                    && !rest.is_empty()
                    && rest
                        .chars()
                        .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
            });
            if !looks_right {
                return Err(ApiError::bad_request(
                    "a bot token looks like 123456789:AAH… (from @BotFather)",
                ));
            }
            let chat = d
                .chat_id
                .clone()
                .ok_or_else(|| ApiError::bad_request("enter the chat's id"))?;
            let digits = chat.strip_prefix('-').unwrap_or(&chat);
            let numeric = !digits.is_empty() && digits.chars().all(|c| c.is_ascii_digit());
            let channel = chat.strip_prefix('@').is_some_and(|n| {
                !n.is_empty() && n.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
            });
            if chat.len() > 64 || !(numeric || channel) {
                return Err(ApiError::bad_request(
                    "a chat id is a number (like -1001234567890) or a @channel name",
                ));
            }
            (None, None, Some(chat), None)
        }
        DestinationKind::Email => {
            let address = d
                .email
                .as_deref()
                .ok_or_else(|| ApiError::bad_request("enter an email address"))?;
            let address = super::users::valid_email(address)?;
            d.secret = None;
            (None, None, None, Some(address))
        }
    };
    d.server_url = server_url;
    d.topic = topic;
    d.chat_id = chat_id;
    d.email = email;
    Ok(d)
}

async fn find(state: &AppState, id: i64) -> ApiResult<Destination> {
    db::get(&state.db, id)
        .await?
        .ok_or_else(|| ApiError::not_found("destination"))
}

/// Every notification destination, by name.
#[utoipa::path(get, path = "/notifications/destinations", tag = "settings",
    responses(
        (status = 200, body = [NotificationDestination]),
        (status = 401, body = truckbed_core::ApiErrorBody),
        (status = 403, body = truckbed_core::ApiErrorBody),
    ))]
pub async fn list_destinations(
    State(state): State<AppState>,
    _manager: NotificationsArea,
) -> ApiResult<Json<Vec<NotificationDestination>>> {
    let list = db::list(&state.db).await?;
    Ok(Json(list.into_iter().map(|d| dto(&state, d)).collect()))
}

/// Adds a notification destination. An email destination needs the server's email to be
/// set up.
#[utoipa::path(post, path = "/notifications/destinations", tag = "settings",
    request_body = CreateDestinationRequest,
    responses(
        (status = 201, body = NotificationDestination),
        (status = 400, description = "Something its kind needs is missing or wrong", body = truckbed_core::ApiErrorBody),
        (status = 401, body = truckbed_core::ApiErrorBody),
        (status = 403, body = truckbed_core::ApiErrorBody),
        (status = 409, description = "The name is taken, or `destination_limit`", body = truckbed_core::ApiErrorBody),
    ))]
pub async fn create_destination(
    State(state): State<AppState>,
    NotificationsArea(actor): NotificationsArea,
    Json(req): Json<CreateDestinationRequest>,
) -> ApiResult<(StatusCode, Json<NotificationDestination>)> {
    if req.kind == DestinationKind::Email && state.accounts.policy().smtp.is_none() {
        return Err(ApiError::bad_request(
            "email isn't set up on this server: set up its email settings first",
        ));
    }
    let fields = checked(DestinationFields {
        name: req.name,
        kind: req.kind,
        enabled: req.enabled,
        events: req.events,
        server_url: given(req.server_url),
        topic: given(req.topic),
        chat_id: given(req.chat_id),
        email: given(req.email),
        secret: given(req.secret),
    })?;
    let id = db::create(&state.db, &fields).await?;
    tracing::info!(by = %actor.user.username, destination = %fields.name, kind = %fields.kind, "notification destination added");
    let created = find(&state, id).await?;
    Ok((StatusCode::CREATED, Json(dto(&state, created))))
}

/// Changes a notification destination. A secret left out stays as it is, unless `serverUrl`
/// changes: a saved access token is only ever sent to the server it was entered for, so it
/// must be sent again or removed (`clearSecret`). Any change clears the delivery problem and
/// drops what was waiting to be sent.
#[utoipa::path(patch, path = "/notifications/destinations/{id}", tag = "settings",
    params(("id" = i64, Path)),
    request_body = UpdateDestinationRequest,
    responses(
        (status = 200, body = NotificationDestination),
        (status = 400, description = "Something its kind needs is missing or wrong, or `secret_required`: `serverUrl` changed and the saved token wasn't entered again", body = truckbed_core::ApiErrorBody),
        (status = 401, body = truckbed_core::ApiErrorBody),
        (status = 403, body = truckbed_core::ApiErrorBody),
        (status = 404, body = truckbed_core::ApiErrorBody),
        (status = 409, description = "The name is taken", body = truckbed_core::ApiErrorBody),
    ))]
pub async fn update_destination(
    State(state): State<AppState>,
    NotificationsArea(actor): NotificationsArea,
    Path(id): Path<i64>,
    Json(req): Json<UpdateDestinationRequest>,
) -> ApiResult<Json<NotificationDestination>> {
    let current = find(&state, id).await?;
    let mut fields = current.fields();
    if let Some(name) = req.name {
        fields.name = name;
    }
    if let Some(enabled) = req.enabled {
        fields.enabled = enabled;
    }
    if let Some(events) = req.events {
        fields.events = events;
    }
    if req.server_url.is_some() {
        fields.server_url = given(req.server_url);
    }
    if req.topic.is_some() {
        fields.topic = given(req.topic);
    }
    if req.chat_id.is_some() {
        fields.chat_id = given(req.chat_id);
    }
    if req.email.is_some() {
        fields.email = given(req.email);
    }
    let new_secret = given(req.secret);
    let entered = new_secret.is_some();
    if let Some(secret) = new_secret {
        fields.secret = Some(secret);
    } else if req.clear_secret {
        if current.kind != DestinationKind::Ntfy {
            return Err(ApiError::bad_request(
                "only an ntfy destination's access token can be removed",
            ));
        }
        fields.secret = None;
    }
    let fields = checked(fields)?;
    // A saved secret goes only where it was entered for. The other kinds either have the
    // address in the secret (Discord, webhook) or no address of their own (Telegram, email).
    if fields.secret.is_some() && !entered && fields.server_url != current.server_url {
        return Err(ApiError::new(
            StatusCode::BAD_REQUEST,
            "secret_required",
            "the server's address changed: enter the access token again, or remove it",
        ));
    }
    if !db::update(&state.db, id, &fields).await? {
        return Err(ApiError::not_found("destination"));
    }
    state.notifications.forget(id);
    tracing::info!(by = %actor.user.username, destination = %fields.name, "notification destination changed");
    Ok(Json(dto(&state, find(&state, id).await?)))
}

/// Deletes a notification destination.
#[utoipa::path(delete, path = "/notifications/destinations/{id}", tag = "settings",
    params(("id" = i64, Path)),
    responses(
        (status = 204, description = "Deleted"),
        (status = 401, body = truckbed_core::ApiErrorBody),
        (status = 403, body = truckbed_core::ApiErrorBody),
        (status = 404, body = truckbed_core::ApiErrorBody),
    ))]
pub async fn delete_destination(
    State(state): State<AppState>,
    NotificationsArea(actor): NotificationsArea,
    Path(id): Path<i64>,
) -> ApiResult<StatusCode> {
    let current = find(&state, id).await?;
    if !db::delete(&state.db, id).await? {
        return Err(ApiError::not_found("destination"));
    }
    state.notifications.forget(id);
    tracing::info!(by = %actor.user.username, destination = %current.name, "notification destination deleted");
    Ok(StatusCode::NO_CONTENT)
}

/// Sends a test notification to a destination now (whether it's on or off), once, and says
/// how it went: `ok`, or the service's error. A success clears its delivery problem.
#[utoipa::path(post, path = "/notifications/destinations/{id}/test", tag = "settings",
    params(("id" = i64, Path)),
    responses(
        (status = 200, body = NotificationTestResult),
        (status = 401, body = truckbed_core::ApiErrorBody),
        (status = 403, body = truckbed_core::ApiErrorBody),
        (status = 404, body = truckbed_core::ApiErrorBody),
    ))]
pub async fn test_destination(
    State(state): State<AppState>,
    _manager: NotificationsArea,
    Path(id): Path<i64>,
) -> ApiResult<Json<NotificationTestResult>> {
    let destination = find(&state, id).await?;
    let result = state.notifications.test(&destination).await;
    Ok(Json(NotificationTestResult {
        ok: result.is_ok(),
        error: result.err(),
    }))
}

/// What the notifications page offers: the events that can notify, the kinds of
/// destination, and whether email works.
#[utoipa::path(get, path = "/notifications/options", tag = "settings",
    responses(
        (status = 200, body = NotificationOptions),
        (status = 401, body = truckbed_core::ApiErrorBody),
        (status = 403, body = truckbed_core::ApiErrorBody),
    ))]
pub async fn notification_options(
    State(state): State<AppState>,
    _manager: NotificationsArea,
) -> Json<NotificationOptions> {
    Json(NotificationOptions {
        events: NotificationEvent::ALL
            .iter()
            .map(|event| NotificationEventInfo {
                event: *event,
                group: event.group(),
            })
            .collect(),
        kinds: DestinationKind::ALL.to_vec(),
        email_available: state.accounts.policy().smtp.is_some(),
    })
}

/// Lets the notifier read the server's email settings as they are when it sends.
pub fn smtp_source(state: &AppState) -> truckbed_notifications::SmtpSource {
    let weak = std::sync::Arc::downgrade(&state.0);
    std::sync::Arc::new(move || weak.upgrade().and_then(|s| s.accounts.policy().smtp))
}
