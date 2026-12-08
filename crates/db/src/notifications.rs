//! `notification_destinations`: where notifications go (Server → Notifications).

use sqlx::FromRow;
use truckbed_core::model::{DestinationKind, NotificationEvent};

use crate::{Db, DbError, Refusal, Result, now_ms};

/// The most destinations a server keeps.
pub const MAX_DESTINATIONS: i64 = 50;

/// A destination, as stored. `secret` is the webhook URL, bot token or access token.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Destination {
    pub id: i64,
    pub name: String,
    pub kind: DestinationKind,
    pub enabled: bool,
    pub events: Vec<NotificationEvent>,
    pub server_url: Option<String>,
    pub topic: Option<String>,
    pub chat_id: Option<String>,
    pub email: Option<String>,
    pub secret: Option<String>,
    pub created_at: i64,
    pub updated_at: i64,
}

/// What a destination is, without its id and times: for creating and changing one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DestinationFields {
    pub name: String,
    pub kind: DestinationKind,
    pub enabled: bool,
    pub events: Vec<NotificationEvent>,
    pub server_url: Option<String>,
    pub topic: Option<String>,
    pub chat_id: Option<String>,
    pub email: Option<String>,
    pub secret: Option<String>,
}

impl Destination {
    pub fn fields(&self) -> DestinationFields {
        DestinationFields {
            name: self.name.clone(),
            kind: self.kind,
            enabled: self.enabled,
            events: self.events.clone(),
            server_url: self.server_url.clone(),
            topic: self.topic.clone(),
            chat_id: self.chat_id.clone(),
            email: self.email.clone(),
            secret: self.secret.clone(),
        }
    }
}

#[derive(FromRow)]
struct Row {
    id: i64,
    name: String,
    kind: String,
    enabled: bool,
    events: String,
    server_url: Option<String>,
    topic: Option<String>,
    chat_id: Option<String>,
    email: Option<String>,
    secret: Option<String>,
    created_at: i64,
    updated_at: i64,
}

const COLUMNS: &str = "id, name, kind, enabled, events, server_url, topic, chat_id, email, \
                       secret, created_at, updated_at";

impl TryFrom<Row> for Destination {
    type Error = DbError;

    fn try_from(row: Row) -> Result<Self> {
        let kind = row
            .kind
            .parse()
            .map_err(|e| DbError::Corrupt(format!("destination {}: {e}", row.id)))?;
        // An event this version doesn't know is skipped, not an error.
        let names: Vec<String> = serde_json::from_str(&row.events)
            .map_err(|e| DbError::Corrupt(format!("destination {}'s events: {e}", row.id)))?;
        let events = names.iter().filter_map(|n| n.parse().ok()).collect();
        Ok(Self {
            id: row.id,
            name: row.name,
            kind,
            enabled: row.enabled,
            events,
            server_url: row.server_url,
            topic: row.topic,
            chat_id: row.chat_id,
            email: row.email,
            secret: row.secret,
            created_at: row.created_at,
            updated_at: row.updated_at,
        })
    }
}

fn events_json(events: &[NotificationEvent]) -> String {
    let names: Vec<&str> = events.iter().map(|e| e.as_str()).collect();
    serde_json::Value::from(names).to_string()
}

fn name_conflict(name: &str) -> impl FnOnce(sqlx::Error) -> DbError + '_ {
    move |e| match e {
        sqlx::Error::Database(d) if d.is_unique_violation() => {
            DbError::Conflict(format!("destination name `{name}`"))
        }
        e => e.into(),
    }
}

/// Every destination, by name.
pub async fn list(db: &Db) -> Result<Vec<Destination>> {
    let rows: Vec<Row> = sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "SELECT {COLUMNS} FROM notification_destinations ORDER BY name COLLATE NOCASE"
    )))
    .fetch_all(db.pool())
    .await?;
    rows.into_iter().map(TryInto::try_into).collect()
}

pub async fn get(db: &Db, id: i64) -> Result<Option<Destination>> {
    let row: Option<Row> = sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "SELECT {COLUMNS} FROM notification_destinations WHERE id = ?"
    )))
    .bind(id)
    .fetch_optional(db.pool())
    .await?;
    row.map(TryInto::try_into).transpose()
}

/// The destinations that are on and want `event`, by name.
pub async fn subscribed(db: &Db, event: NotificationEvent) -> Result<Vec<Destination>> {
    let rows: Vec<Row> = sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "SELECT {COLUMNS} FROM notification_destinations
         WHERE enabled = 1 AND EXISTS (SELECT 1 FROM json_each(events) WHERE value = ?)
         ORDER BY name COLLATE NOCASE"
    )))
    .bind(event.as_str())
    .fetch_all(db.pool())
    .await?;
    rows.into_iter().map(TryInto::try_into).collect()
}

/// Adds a destination and returns its id. Refused at [`MAX_DESTINATIONS`]; the count and
/// the insert are one statement.
pub async fn create(db: &Db, d: &DestinationFields) -> Result<i64> {
    let now = now_ms();
    let id: Option<i64> = sqlx::query_scalar(
        "INSERT INTO notification_destinations
             (name, kind, enabled, events, server_url, topic, chat_id, email, secret,
              created_at, updated_at)
         SELECT ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?
         WHERE (SELECT COUNT(*) FROM notification_destinations) < ?
         RETURNING id",
    )
    .bind(&d.name)
    .bind(d.kind.as_str())
    .bind(d.enabled)
    .bind(events_json(&d.events))
    .bind(&d.server_url)
    .bind(&d.topic)
    .bind(&d.chat_id)
    .bind(&d.email)
    .bind(&d.secret)
    .bind(now)
    .bind(now)
    .bind(MAX_DESTINATIONS)
    .fetch_optional(db.pool())
    .await
    .map_err(name_conflict(&d.name))?;
    id.ok_or_else(|| Refusal::TooManyDestinations.into())
}

/// Replaces a destination's fields (its kind stays); `false` when there is no such
/// destination.
pub async fn update(db: &Db, id: i64, d: &DestinationFields) -> Result<bool> {
    let done = sqlx::query(
        "UPDATE notification_destinations
         SET name = ?, enabled = ?, events = ?, server_url = ?, topic = ?, chat_id = ?,
             email = ?, secret = ?, updated_at = ?
         WHERE id = ?",
    )
    .bind(&d.name)
    .bind(d.enabled)
    .bind(events_json(&d.events))
    .bind(&d.server_url)
    .bind(&d.topic)
    .bind(&d.chat_id)
    .bind(&d.email)
    .bind(&d.secret)
    .bind(now_ms())
    .bind(id)
    .execute(db.pool())
    .await
    .map_err(name_conflict(&d.name))?;
    Ok(done.rows_affected() > 0)
}

/// `false` when there is no such destination.
pub async fn delete(db: &Db, id: i64) -> Result<bool> {
    let done = sqlx::query("DELETE FROM notification_destinations WHERE id = ?")
        .bind(id)
        .execute(db.pool())
        .await?;
    Ok(done.rows_affected() > 0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn discord(name: &str, events: &[NotificationEvent]) -> DestinationFields {
        DestinationFields {
            name: name.into(),
            kind: DestinationKind::Discord,
            enabled: true,
            events: events.to_vec(),
            server_url: None,
            topic: None,
            chat_id: None,
            email: None,
            secret: Some("https://discord.example/api/webhooks/1/token".into()),
        }
    }

    #[tokio::test]
    async fn create_list_update_delete() {
        let db = Db::in_memory().await.unwrap();
        let id = create(
            &db,
            &discord(
                "Den",
                &[
                    NotificationEvent::PlaybackStarted,
                    NotificationEvent::ScanFailed,
                ],
            ),
        )
        .await
        .unwrap();
        let stored = get(&db, id).await.unwrap().unwrap();
        assert_eq!(
            stored.fields(),
            discord(
                "Den",
                &[
                    NotificationEvent::PlaybackStarted,
                    NotificationEvent::ScanFailed
                ]
            )
        );
        assert!(
            create(&db, &discord("den", &[]))
                .await
                .unwrap_err()
                .is_unique_violation(),
            "names are unique without case"
        );

        let mut changed = stored.fields();
        changed.name = "Attic".into();
        changed.enabled = false;
        changed.events = vec![NotificationEvent::TitlesAdded];
        changed.secret = None;
        assert!(update(&db, id, &changed).await.unwrap());
        assert_eq!(get(&db, id).await.unwrap().unwrap().fields(), changed);
        assert!(!update(&db, id + 1, &changed).await.unwrap());

        let other = create(&db, &discord("Basement", &[])).await.unwrap();
        let names: Vec<String> = list(&db)
            .await
            .unwrap()
            .into_iter()
            .map(|d| d.name)
            .collect();
        assert_eq!(names, ["Attic", "Basement"]);

        assert!(delete(&db, id).await.unwrap());
        assert!(!delete(&db, id).await.unwrap());
        assert!(get(&db, id).await.unwrap().is_none());
        assert!(get(&db, other).await.unwrap().is_some());
    }

    #[tokio::test]
    async fn subscribed_are_the_enabled_ones_that_want_the_event() {
        let db = Db::in_memory().await.unwrap();
        let wants = create(
            &db,
            &discord(
                "B wants",
                &[NotificationEvent::SignUp, NotificationEvent::InviteUsed],
            ),
        )
        .await
        .unwrap();
        create(
            &db,
            &discord("Other event", &[NotificationEvent::InviteUsed]),
        )
        .await
        .unwrap();
        let mut off = discord("A off", &[NotificationEvent::SignUp]);
        off.enabled = false;
        create(&db, &off).await.unwrap();
        let found: Vec<i64> = subscribed(&db, NotificationEvent::SignUp)
            .await
            .unwrap()
            .into_iter()
            .map(|d| d.id)
            .collect();
        assert_eq!(found, [wants]);
    }

    #[tokio::test]
    async fn unknown_events_are_skipped() {
        let db = Db::in_memory().await.unwrap();
        let id = create(&db, &discord("Den", &[NotificationEvent::SignUp]))
            .await
            .unwrap();
        sqlx::query(
            "UPDATE notification_destinations SET events = '[\"sign_up\",\"from_the_future\"]'",
        )
        .execute(db.pool())
        .await
        .unwrap();
        assert_eq!(
            get(&db, id).await.unwrap().unwrap().events,
            [NotificationEvent::SignUp]
        );
    }

    #[tokio::test]
    async fn the_count_is_capped() {
        let db = Db::in_memory().await.unwrap();
        for n in 0..MAX_DESTINATIONS {
            create(&db, &discord(&format!("d{n}"), &[])).await.unwrap();
        }
        assert!(matches!(
            create(&db, &discord("one more", &[])).await,
            Err(DbError::Refused(Refusal::TooManyDestinations))
        ));
    }
}
