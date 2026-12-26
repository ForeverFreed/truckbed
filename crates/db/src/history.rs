//! `watch_history`: one entry per playback that was watched long enough, and the statistics
//! read from them.
//!
//! An entry keeps what was played by name (title, series, numbers), so it outlives the
//! title: its `item_id` and `series_id` go `NULL` when the title leaves the library.

use sqlx::FromRow;
use truckbed_core::model::{ItemKind, Permissions, PlayMode};

use crate::{Db, DbError, Result, parse_enum, users};

/// What a playback has done so far: written when the entry is made, and again as it runs.
#[derive(Debug, Clone, PartialEq)]
pub struct Progress {
    pub ended_at: i64,
    pub played_ms: i64,
    pub position_ms: Option<i64>,
    pub play_method: PlayMode,
    pub device: String,
    pub client: String,
    pub address: Option<String>,
    pub buffering_count: i64,
    pub bitrate: Option<i64>,
}

/// One entry, with the libraries of its title and series (for the caller's access check). A
/// title or series that is missing from disk has no library here, like one that is gone.
#[derive(Debug, Clone, PartialEq)]
pub struct Entry {
    pub id: i64,
    pub user_id: i64,
    pub item_id: Option<i64>,
    pub item_library_id: Option<i64>,
    pub kind: ItemKind,
    pub title: String,
    pub series_id: Option<i64>,
    pub series_library_id: Option<i64>,
    pub series_title: Option<String>,
    pub season_number: Option<i32>,
    pub episode_number: Option<i32>,
    pub started_at: i64,
    pub ended_at: i64,
    pub played_ms: i64,
    pub position_ms: Option<i64>,
    pub play_method: PlayMode,
    pub device: String,
    pub client: String,
    pub address: Option<String>,
    pub buffering_count: i64,
    pub bitrate: Option<i64>,
}

#[derive(FromRow)]
struct EntryRow {
    id: i64,
    user_id: i64,
    item_id: Option<i64>,
    item_library_id: Option<i64>,
    kind: String,
    title: String,
    series_id: Option<i64>,
    series_library_id: Option<i64>,
    series_title: Option<String>,
    season_number: Option<i32>,
    episode_number: Option<i32>,
    started_at: i64,
    ended_at: i64,
    played_ms: i64,
    position_ms: Option<i64>,
    play_method: String,
    device: String,
    client: String,
    address: Option<String>,
    buffering_count: i64,
    bitrate: Option<i64>,
}

impl TryFrom<EntryRow> for Entry {
    type Error = DbError;

    fn try_from(r: EntryRow) -> Result<Self> {
        Ok(Self {
            id: r.id,
            user_id: r.user_id,
            item_id: r.item_id,
            item_library_id: r.item_library_id,
            kind: parse_enum(&r.kind)?,
            title: r.title,
            series_id: r.series_id,
            series_library_id: r.series_library_id,
            series_title: r.series_title,
            season_number: r.season_number,
            episode_number: r.episode_number,
            started_at: r.started_at,
            ended_at: r.ended_at,
            played_ms: r.played_ms,
            position_ms: r.position_ms,
            play_method: play_method(&r.play_method)?,
            device: r.device,
            client: r.client,
            address: r.address,
            buffering_count: r.buffering_count,
            bitrate: r.bitrate,
        })
    }
}

/// The `play_method` column's text.
fn method_str(mode: PlayMode) -> &'static str {
    match mode {
        PlayMode::Direct => "direct",
        PlayMode::Remux => "remux",
        PlayMode::Transcode => "transcode",
    }
}

fn play_method(value: &str) -> Result<PlayMode> {
    [PlayMode::Direct, PlayMode::Remux, PlayMode::Transcode]
        .into_iter()
        .find(|m| method_str(*m) == value)
        .ok_or_else(|| DbError::Corrupt(format!("unknown play method `{value}`")))
}

const ENTRY_COLUMNS: &str = "h.id, h.user_id, h.item_id, i.library_id AS item_library_id, h.kind,
    h.title, h.series_id, s.library_id AS series_library_id, h.series_title, h.season_number,
    h.episode_number, h.started_at, h.ended_at, h.played_ms, h.position_ms, h.play_method,
    h.device, h.client, h.address, h.buffering_count, h.bitrate
    FROM watch_history h
    LEFT JOIN items i ON i.id = h.item_id AND i.missing_since IS NULL
    LEFT JOIN items s ON s.id = h.series_id AND s.missing_since IS NULL";

/// Makes the entry of `user_id`'s playback of `item_id`, which started at `started_at`, with
/// the title, series and numbers the item has now. `None` if the item is gone or isn't a
/// movie or an episode.
pub async fn insert(
    db: &Db,
    user_id: i64,
    item_id: i64,
    started_at: i64,
    progress: &Progress,
) -> Result<Option<i64>> {
    Ok(sqlx::query_scalar(
        "INSERT INTO watch_history (user_id, item_id, kind, title, series_id, series_title,
             season_number, episode_number, started_at, ended_at, played_ms, position_ms,
             play_method, device, client, address, buffering_count, bitrate)
         SELECT ?, i.id, i.kind, i.title, sr.id, sr.title,
             se.index_number, CASE WHEN i.kind = 'episode' THEN i.index_number END,
             ?, ?, ?, ?, ?, ?, ?, ?, ?, ?
         FROM items i
         LEFT JOIN items se ON i.kind = 'episode' AND se.id = i.parent_id AND se.kind = 'season'
         LEFT JOIN items sr ON sr.id = se.parent_id AND sr.kind = 'series'
         WHERE i.id = ? AND i.kind IN ('movie', 'episode')
         RETURNING id",
    )
    .bind(user_id)
    .bind(started_at)
    .bind(progress.ended_at)
    .bind(progress.played_ms)
    .bind(progress.position_ms)
    .bind(method_str(progress.play_method))
    .bind(&progress.device)
    .bind(&progress.client)
    .bind(&progress.address)
    .bind(progress.buffering_count)
    .bind(progress.bitrate)
    .bind(item_id)
    .fetch_optional(db.pool())
    .await?)
}

/// Writes what the playback of entry `id` has done since. `false` if the entry is gone
/// (removed, or its user deleted).
pub async fn update(db: &Db, id: i64, progress: &Progress) -> Result<bool> {
    let done = sqlx::query(
        "UPDATE watch_history SET ended_at = ?, played_ms = ?, position_ms = ?, play_method = ?,
             device = ?, client = ?, address = ?, buffering_count = ?, bitrate = ?
         WHERE id = ?",
    )
    .bind(progress.ended_at)
    .bind(progress.played_ms)
    .bind(progress.position_ms)
    .bind(method_str(progress.play_method))
    .bind(&progress.device)
    .bind(&progress.client)
    .bind(&progress.address)
    .bind(progress.buffering_count)
    .bind(progress.bitrate)
    .bind(id)
    .execute(db.pool())
    .await?;
    Ok(done.rows_affected() > 0)
}

/// `user_id`'s entries, newest first: at most `limit`, older than entry `before`.
pub async fn list(db: &Db, user_id: i64, before: Option<i64>, limit: i64) -> Result<Vec<Entry>> {
    let rows: Vec<EntryRow> = sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "SELECT {ENTRY_COLUMNS}
         WHERE h.user_id = ? AND h.id < ?
         ORDER BY h.id DESC LIMIT ?"
    )))
    .bind(user_id)
    .bind(before.unwrap_or(i64::MAX))
    .bind(limit)
    .fetch_all(db.pool())
    .await?;
    rows.into_iter().map(Entry::try_from).collect()
}

pub async fn get(db: &Db, id: i64) -> Result<Option<Entry>> {
    let row: Option<EntryRow> = sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "SELECT {ENTRY_COLUMNS} WHERE h.id = ?"
    )))
    .bind(id)
    .fetch_optional(db.pool())
    .await?;
    row.map(Entry::try_from).transpose()
}

/// Removes every entry of `user_id`, and every watched mark and resume position, in one
/// transaction, for someone whose role holds `cap` (their own account's owner:
/// [`Permissions::ALL`]). Returns how many entries there were; `None` when there is no such
/// account. Refused when its role has a permission or a settings area beyond `cap`.
pub async fn clear(db: &Db, user_id: i64, cap: Permissions) -> Result<Option<u64>> {
    let mut tx = db.pool().begin_with("BEGIN IMMEDIATE").await?;
    if !users::in_reach(&mut tx, user_id, cap).await? {
        return Ok(None);
    }
    let removed = sqlx::query("DELETE FROM watch_history WHERE user_id = ?")
        .bind(user_id)
        .execute(&mut *tx)
        .await?
        .rows_affected();
    sqlx::query("DELETE FROM user_item_data WHERE user_id = ?")
        .bind(user_id)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(Some(removed))
}

/// Removes `user_id`'s entry `id` and resets its title's watched mark and resume position,
/// in one transaction, for someone whose role holds `cap` (as for [`clear`]). `None` if
/// `user_id` has no such entry; otherwise the title's id, if it is still in the library.
/// Refused when the account's role has a permission or a settings area beyond `cap`.
pub async fn remove(
    db: &Db,
    user_id: i64,
    id: i64,
    cap: Permissions,
) -> Result<Option<Option<i64>>> {
    let mut tx = db.pool().begin_with("BEGIN IMMEDIATE").await?;
    if !users::in_reach(&mut tx, user_id, cap).await? {
        return Ok(None);
    }
    let item: Option<Option<i64>> = sqlx::query_scalar(
        "DELETE FROM watch_history WHERE id = ? AND user_id = ? RETURNING item_id",
    )
    .bind(id)
    .bind(user_id)
    .fetch_optional(&mut *tx)
    .await?;
    if let Some(Some(item_id)) = item {
        sqlx::query("DELETE FROM user_item_data WHERE user_id = ? AND item_id = ?")
            .bind(user_id)
            .bind(item_id)
            .execute(&mut *tx)
            .await?;
    }
    tx.commit().await?;
    Ok(item)
}

/// Plays and playing time of one play method or one device.
#[derive(Debug, Clone, PartialEq)]
pub struct Tally<K> {
    pub key: K,
    pub plays: i64,
    pub played_ms: i64,
}

/// One user's totals for a period.
#[derive(Debug, Clone, PartialEq)]
pub struct Statistics {
    pub plays: i64,
    pub played_ms: i64,
    pub buffering_count: i64,
    /// Bits per second, weighted by playing time, over the entries that know theirs.
    pub bitrate: Option<i64>,
    /// Most plays first.
    pub by_method: Vec<Tally<PlayMode>>,
    /// `(device, client)`, most plays first.
    pub by_device: Vec<Tally<(String, String)>>,
}

/// `user_id`'s totals over the entries that started at or after `since` (unix ms; `None`:
/// all of them).
pub async fn statistics(db: &Db, user_id: i64, since: Option<i64>) -> Result<Statistics> {
    let since = since.unwrap_or(i64::MIN);
    let (plays, played_ms, buffering_count, bitrate): (i64, i64, i64, Option<f64>) =
        sqlx::query_as(
            "SELECT COUNT(*), COALESCE(SUM(played_ms), 0), COALESCE(SUM(buffering_count), 0),
                 CASE WHEN TOTAL(CASE WHEN bitrate IS NOT NULL THEN played_ms END) > 0
                      THEN TOTAL(bitrate * 1.0 * played_ms)
                           / TOTAL(CASE WHEN bitrate IS NOT NULL THEN played_ms END)
                      ELSE AVG(bitrate) END
             FROM watch_history WHERE user_id = ? AND started_at >= ?",
        )
        .bind(user_id)
        .bind(since)
        .fetch_one(db.pool())
        .await?;
    let methods: Vec<(String, i64, i64)> = sqlx::query_as(
        "SELECT play_method, COUNT(*), SUM(played_ms) FROM watch_history
         WHERE user_id = ? AND started_at >= ?
         GROUP BY play_method ORDER BY COUNT(*) DESC, play_method",
    )
    .bind(user_id)
    .bind(since)
    .fetch_all(db.pool())
    .await?;
    let devices: Vec<(String, String, i64, i64)> = sqlx::query_as(
        "SELECT device, client, COUNT(*), SUM(played_ms) FROM watch_history
         WHERE user_id = ? AND started_at >= ?
         GROUP BY device, client ORDER BY COUNT(*) DESC, device, client",
    )
    .bind(user_id)
    .bind(since)
    .fetch_all(db.pool())
    .await?;
    Ok(Statistics {
        plays,
        played_ms,
        buffering_count,
        bitrate: bitrate.map(|b| b.round() as i64),
        by_method: methods
            .into_iter()
            .map(|(m, plays, played_ms)| {
                Ok(Tally {
                    key: play_method(&m)?,
                    plays,
                    played_ms,
                })
            })
            .collect::<Result<_>>()?,
        by_device: devices
            .into_iter()
            .map(|(device, client, plays, played_ms)| Tally {
                key: (device, client),
                plays,
                played_ms,
            })
            .collect(),
    })
}

/// A movie or series in the most played list.
#[derive(Debug, Clone, PartialEq, FromRow)]
pub struct Ranked {
    /// `None` once the title has left the library.
    pub item_id: Option<i64>,
    pub library_id: Option<i64>,
    pub title: String,
    pub plays: i64,
}

/// How many titles each most-played list holds.
pub const MOST_PLAYED: i64 = 10;

/// The movies and the series with the most entries that started at or after `since`, most
/// first (ties: the most recently watched first). A series counts its episodes' entries.
/// A title that left the library, or is missing from disk, is counted by its name and has no
/// item.
pub async fn most_played(db: &Db, since: Option<i64>) -> Result<(Vec<Ranked>, Vec<Ranked>)> {
    let since = since.unwrap_or(i64::MIN);
    let movies: Vec<Ranked> = sqlx::query_as(
        "SELECT i.id AS item_id, i.library_id, COALESCE(i.title, h.title) AS title,
             COUNT(*) AS plays
         FROM watch_history h
         LEFT JOIN items i ON i.id = h.item_id AND i.missing_since IS NULL
         WHERE h.kind = 'movie' AND h.started_at >= ?
         GROUP BY h.item_id, CASE WHEN h.item_id IS NULL THEN h.title END
         ORDER BY plays DESC, MAX(h.id) DESC LIMIT ?",
    )
    .bind(since)
    .bind(MOST_PLAYED)
    .fetch_all(db.pool())
    .await?;
    let series: Vec<Ranked> = sqlx::query_as(
        "SELECT s.id AS item_id, s.library_id, COALESCE(s.title, h.series_title) AS title,
             COUNT(*) AS plays
         FROM watch_history h
         LEFT JOIN items s ON s.id = h.series_id AND s.missing_since IS NULL
         WHERE h.kind = 'episode' AND h.series_title IS NOT NULL AND h.started_at >= ?
         GROUP BY h.series_id, CASE WHEN h.series_id IS NULL THEN h.series_title END
         ORDER BY plays DESC, MAX(h.id) DESC LIMIT ?",
    )
    .bind(since)
    .bind(MOST_PLAYED)
    .fetch_all(db.pool())
    .await?;
    Ok((movies, series))
}

/// One account's totals for a period.
#[derive(Debug, Clone, PartialEq, FromRow)]
pub struct UserTotals {
    pub user_id: i64,
    pub username: String,
    pub display_name: String,
    pub plays: i64,
    pub played_ms: i64,
    /// When their latest entry in the period ended.
    pub last_played_at: Option<i64>,
}

/// Every account's totals over the entries that started at or after `since`, accounts
/// without any included, by name.
pub async fn user_totals(db: &Db, since: Option<i64>) -> Result<Vec<UserTotals>> {
    Ok(sqlx::query_as(
        "SELECT u.id AS user_id, u.username, u.display_name, COUNT(h.id) AS plays,
             COALESCE(SUM(h.played_ms), 0) AS played_ms, MAX(h.ended_at) AS last_played_at
         FROM users u LEFT JOIN watch_history h ON h.user_id = u.id AND h.started_at >= ?
         GROUP BY u.id ORDER BY u.display_name COLLATE NOCASE, u.id",
    )
    .bind(since.unwrap_or(i64::MIN))
    .fetch_all(db.pool())
    .await?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::items::{ScannedItem, upsert_scanned};
    use crate::test_support;
    use crate::user_data;
    use truckbed_core::model::{BuiltinRole, LibraryKind};

    async fn item(
        db: &Db,
        library_id: i64,
        parent_id: Option<i64>,
        kind: ItemKind,
        identity: &str,
        title: &str,
        index_number: Option<i32>,
    ) -> i64 {
        upsert_scanned(
            db,
            &ScannedItem {
                library_id,
                parent_id,
                kind,
                identity,
                title,
                year: None,
                index_number,
                index_number_end: None,
                path: None,
            },
        )
        .await
        .unwrap()
        .0
    }

    fn progress(played_ms: i64, method: PlayMode) -> Progress {
        Progress {
            ended_at: 2_000,
            played_ms,
            position_ms: Some(played_ms),
            play_method: method,
            device: "TV".into(),
            client: "web".into(),
            address: Some("192.0.2.7".into()),
            buffering_count: 1,
            bitrate: Some(8_000_000),
        }
    }

    /// A movie library with "Alien" and "Heat", and a shows library with one series of two
    /// episodes.
    struct Fixture {
        db: Db,
        user: i64,
        alien: i64,
        heat: i64,
        series: i64,
        ep1: i64,
        ep2: i64,
    }

    async fn fixture() -> Fixture {
        let db = test_support::db().await;
        let user = test_support::user(&db, "u", BuiltinRole::Default).await;
        let films = test_support::library(&db, LibraryKind::Movies).await;
        let shows = test_support::library(&db, LibraryKind::Shows).await;
        let alien = item(&db, films, None, ItemKind::Movie, "movie:a", "Alien", None).await;
        let heat = item(&db, films, None, ItemKind::Movie, "movie:h", "Heat", None).await;
        let series = item(&db, shows, None, ItemKind::Series, "series:d", "Dark", None).await;
        let season = item(
            &db,
            shows,
            Some(series),
            ItemKind::Season,
            "season:d1",
            "Season 1",
            Some(1),
        )
        .await;
        let ep1 = item(
            &db,
            shows,
            Some(season),
            ItemKind::Episode,
            "ep:1",
            "Secrets",
            Some(1),
        )
        .await;
        let ep2 = item(
            &db,
            shows,
            Some(season),
            ItemKind::Episode,
            "ep:2",
            "Lies",
            Some(2),
        )
        .await;
        Fixture {
            db,
            user,
            alien,
            heat,
            series,
            ep1,
            ep2,
        }
    }

    async fn play(f: &Fixture, item_id: i64, started_at: i64) -> i64 {
        insert(
            &f.db,
            f.user,
            item_id,
            started_at,
            &progress(60_000, PlayMode::Direct),
        )
        .await
        .unwrap()
        .unwrap()
    }

    #[tokio::test]
    async fn an_entry_keeps_its_title_when_the_title_goes() {
        let f = fixture().await;
        let id = play(&f, f.ep2, 1_000).await;
        let entry = get(&f.db, id).await.unwrap().unwrap();
        assert_eq!(
            (
                entry.kind,
                entry.title.as_str(),
                entry.series_id,
                entry.series_title.as_deref(),
                entry.season_number,
                entry.episode_number,
            ),
            (
                ItemKind::Episode,
                "Lies",
                Some(f.series),
                Some("Dark"),
                Some(1),
                Some(2)
            )
        );
        assert!(entry.item_library_id.is_some() && entry.series_library_id.is_some());

        // It runs on.
        let mut later = progress(120_000, PlayMode::Transcode);
        later.ended_at = 9_000;
        assert!(update(&f.db, id, &later).await.unwrap());
        let entry = get(&f.db, id).await.unwrap().unwrap();
        assert_eq!(
            (entry.played_ms, entry.ended_at, entry.play_method),
            (120_000, 9_000, PlayMode::Transcode)
        );

        // The series leaves the library: the entry stays, by name.
        sqlx::query("DELETE FROM items WHERE id = ?")
            .bind(f.series)
            .execute(f.db.pool())
            .await
            .unwrap();
        let entry = get(&f.db, id).await.unwrap().unwrap();
        assert_eq!((entry.item_id, entry.series_id), (None, None));
        assert_eq!(entry.title, "Lies");
        assert_eq!(entry.series_title.as_deref(), Some("Dark"));

        // A title that's gone gets no new entry; a series isn't something one plays.
        assert_eq!(
            insert(&f.db, f.user, f.ep1, 1, &progress(1, PlayMode::Direct))
                .await
                .unwrap(),
            None
        );
        assert_eq!(
            insert(
                &f.db,
                f.user,
                f.alien + 1_000,
                1,
                &progress(1, PlayMode::Direct)
            )
            .await
            .unwrap(),
            None
        );
    }

    #[tokio::test]
    async fn the_list_pages_newest_first() {
        let f = fixture().await;
        let ids = [
            play(&f, f.alien, 1).await,
            play(&f, f.heat, 2).await,
            play(&f, f.ep1, 3).await,
        ];
        let other = test_support::user(&f.db, "other", BuiltinRole::Default).await;
        insert(&f.db, other, f.alien, 4, &progress(1, PlayMode::Direct))
            .await
            .unwrap();
        let page = list(&f.db, f.user, None, 2).await.unwrap();
        assert_eq!(
            page.iter().map(|e| e.id).collect::<Vec<_>>(),
            [ids[2], ids[1]]
        );
        let rest = list(&f.db, f.user, Some(ids[1]), 2).await.unwrap();
        assert_eq!(rest.iter().map(|e| e.id).collect::<Vec<_>>(), [ids[0]]);
    }

    #[tokio::test]
    async fn statistics_add_up_over_a_period() {
        let f = fixture().await;
        play(&f, f.alien, 1_000).await;
        let mut converted = progress(30_000, PlayMode::Transcode);
        converted.device = "Phone".into();
        converted.bitrate = Some(2_000_000);
        converted.buffering_count = 3;
        insert(&f.db, f.user, f.heat, 5_000, &converted)
            .await
            .unwrap();
        let mut unknown = progress(10_000, PlayMode::Direct);
        unknown.bitrate = None;
        insert(&f.db, f.user, f.ep1, 6_000, &unknown).await.unwrap();

        let all = statistics(&f.db, f.user, None).await.unwrap();
        assert_eq!(
            (all.plays, all.played_ms, all.buffering_count),
            (3, 100_000, 5)
        );
        // (8 Mb/s × 60 s + 2 Mb/s × 30 s) / 90 s; the entry without a bitrate doesn't count.
        assert_eq!(all.bitrate, Some(6_000_000));
        assert_eq!(
            all.by_method,
            [
                Tally {
                    key: PlayMode::Direct,
                    plays: 2,
                    played_ms: 70_000
                },
                Tally {
                    key: PlayMode::Transcode,
                    plays: 1,
                    played_ms: 30_000
                },
            ]
        );
        assert_eq!(all.by_device.len(), 2);
        assert_eq!(all.by_device[0].key, ("TV".to_owned(), "web".to_owned()));
        assert_eq!(all.by_device[0].plays, 2);

        // Only what started in the period.
        let recent = statistics(&f.db, f.user, Some(5_000)).await.unwrap();
        assert_eq!((recent.plays, recent.played_ms), (2, 40_000));
        let none = statistics(&f.db, f.user, Some(10_000)).await.unwrap();
        assert_eq!((none.plays, none.played_ms, none.bitrate), (0, 0, None));
        assert!(none.by_method.is_empty() && none.by_device.is_empty());

        let totals = user_totals(&f.db, Some(5_000)).await.unwrap();
        assert_eq!(totals.len(), 1);
        assert_eq!(
            (
                totals[0].plays,
                totals[0].played_ms,
                totals[0].last_played_at
            ),
            (2, 40_000, Some(2_000))
        );
        let other = test_support::user(&f.db, "other", BuiltinRole::Default).await;
        let totals = user_totals(&f.db, None).await.unwrap();
        let other = totals.iter().find(|t| t.user_id == other).unwrap();
        assert_eq!(
            (other.plays, other.played_ms, other.last_played_at),
            (0, 0, None)
        );
    }

    #[tokio::test]
    async fn most_played_ranks_entries_and_series_count_their_episodes() {
        let f = fixture().await;
        // Heat twice, Alien once; the series' two episodes once each: Dark has two.
        play(&f, f.heat, 1).await;
        play(&f, f.alien, 2).await;
        play(&f, f.heat, 3).await;
        play(&f, f.ep1, 4).await;
        play(&f, f.ep2, 5).await;
        let (movies, series) = most_played(&f.db, None).await.unwrap();
        let names = |list: &[Ranked]| {
            list.iter()
                .map(|r| (r.title.clone(), r.plays))
                .collect::<Vec<_>>()
        };
        assert_eq!(names(&movies), [("Heat".into(), 2), ("Alien".into(), 1)]);
        assert_eq!(names(&series), [("Dark".into(), 2)]);
        assert_eq!(series[0].item_id, Some(f.series));

        // A title that is missing from disk is counted by name, as one that left is.
        sqlx::query("UPDATE items SET missing_since = 1 WHERE id IN (?, ?)")
            .bind(f.alien)
            .bind(f.series)
            .execute(f.db.pool())
            .await
            .unwrap();
        let (missing_movies, missing_series) = most_played(&f.db, None).await.unwrap();
        assert_eq!(names(&missing_movies), names(&movies));
        assert_eq!(names(&missing_series), names(&series));
        assert_eq!(
            (missing_movies[0].item_id, missing_movies[1].item_id),
            (Some(f.heat), None)
        );
        assert_eq!(
            (missing_series[0].item_id, missing_series[0].library_id),
            (None, None)
        );
        sqlx::query("UPDATE items SET missing_since = NULL")
            .execute(f.db.pool())
            .await
            .unwrap();

        // The period counts only later entries: Alien ties Heat, which was watched later.
        let (movies, _) = most_played(&f.db, Some(2)).await.unwrap();
        assert_eq!(names(&movies), [("Heat".into(), 1), ("Alien".into(), 1)]);
        let (movies, series) = most_played(&f.db, Some(4)).await.unwrap();
        assert!(movies.is_empty());
        assert_eq!(names(&series), [("Dark".into(), 2)]);

        // A title that left the library is still counted, by name.
        sqlx::query("DELETE FROM items WHERE id = ?")
            .bind(f.heat)
            .execute(f.db.pool())
            .await
            .unwrap();
        let (movies, _) = most_played(&f.db, None).await.unwrap();
        assert_eq!(names(&movies), [("Heat".into(), 2), ("Alien".into(), 1)]);
        assert_eq!(movies[0].item_id, None);

        // At most ten of each.
        for n in 0..12 {
            let id = item(
                &f.db,
                movies[1].library_id.unwrap(),
                None,
                ItemKind::Movie,
                &format!("movie:{n}"),
                &format!("Film {n}"),
                None,
            )
            .await;
            play(&f, id, 10).await;
        }
        let (movies, _) = most_played(&f.db, None).await.unwrap();
        assert_eq!(movies.len() as i64, MOST_PLAYED);
    }

    #[tokio::test]
    async fn clearing_resets_watch_state_and_removing_one_resets_its_title() {
        let f = fixture().await;
        let alien_entry = play(&f, f.alien, 1).await;
        play(&f, f.ep1, 2).await;
        user_data::set_progress(&f.db, f.user, f.alien, 600_000, Some(6_000_000))
            .await
            .unwrap();
        user_data::set_played(&f.db, f.user, f.ep1, true)
            .await
            .unwrap();
        user_data::set_progress(&f.db, f.user, f.heat, 600_000, Some(6_000_000))
            .await
            .unwrap();
        let other = test_support::user(&f.db, "other", BuiltinRole::Default).await;
        user_data::set_played(&f.db, other, f.alien, true)
            .await
            .unwrap();
        let other_entry = insert(&f.db, other, f.alien, 1, &progress(1, PlayMode::Direct))
            .await
            .unwrap()
            .unwrap();

        // One entry: its title's position goes; the rest stays. Someone else's isn't found.
        assert_eq!(
            remove(&f.db, f.user, other_entry, Permissions::ALL)
                .await
                .unwrap(),
            None
        );
        assert_eq!(
            remove(&f.db, f.user, alien_entry, Permissions::ALL)
                .await
                .unwrap(),
            Some(Some(f.alien))
        );
        assert_eq!(
            remove(&f.db, f.user, alien_entry, Permissions::ALL)
                .await
                .unwrap(),
            None
        );
        assert_eq!(
            user_data::get(&f.db, f.user, f.alien).await.unwrap(),
            Default::default()
        );
        assert_eq!(
            user_data::get(&f.db, f.user, f.heat)
                .await
                .unwrap()
                .position_ms,
            600_000
        );
        assert!(user_data::get(&f.db, f.user, f.ep1).await.unwrap().played);
        assert_eq!(list(&f.db, f.user, None, 10).await.unwrap().len(), 1);

        // Everything: entries, watched marks and positions, for this user only.
        assert_eq!(
            clear(&f.db, f.user, Permissions::ALL).await.unwrap(),
            Some(1)
        );
        assert!(list(&f.db, f.user, None, 10).await.unwrap().is_empty());
        for id in [f.alien, f.heat, f.ep1] {
            assert_eq!(
                user_data::get(&f.db, f.user, id).await.unwrap(),
                Default::default()
            );
        }
        assert!(user_data::get(&f.db, other, f.alien).await.unwrap().played);
        assert_eq!(list(&f.db, other, None, 10).await.unwrap().len(), 1);

        // An entry whose title is gone resets nothing.
        let gone = play(&f, f.heat, 3).await;
        sqlx::query("DELETE FROM items WHERE id = ?")
            .bind(f.heat)
            .execute(f.db.pool())
            .await
            .unwrap();
        assert_eq!(
            remove(&f.db, f.user, gone, Permissions::ALL).await.unwrap(),
            Some(None)
        );
    }

    #[tokio::test]
    async fn entries_go_with_their_user() {
        let f = fixture().await;
        let id = play(&f, f.alien, 1).await;
        crate::users::delete(&f.db, f.user).await.unwrap();
        assert_eq!(get(&f.db, id).await.unwrap(), None);
        assert!(
            !update(&f.db, id, &progress(1, PlayMode::Direct))
                .await
                .unwrap()
        );
    }
}
