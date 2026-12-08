//! What a notification says: a title and one line of server English per event, with the
//! names of users, titles and libraries looked up when the notification is made (the events
//! carry ids).

use std::collections::HashMap;

use serde_json::{Map, Value};
use truckbed_core::model::{ItemKind, NotificationEvent, PlayMode};
use truckbed_db::{Db, accounts, items, libraries, plugins, users};
use truckbed_events::Event;

/// One notification, the same for every destination.
#[derive(Debug, Clone, PartialEq)]
pub struct Message {
    /// `None` for a test message.
    pub event: Option<NotificationEvent>,
    pub title: String,
    pub text: String,
    /// When it happened, unix ms.
    pub time: i64,
    /// The event's own fields (camelCase), as plugins get them.
    pub fields: Map<String, Value>,
}

impl Message {
    /// The `type` a webhook gets: the event's name, or `test`.
    pub fn type_name(&self) -> &'static str {
        self.event.map_or("test", NotificationEvent::as_str)
    }

    /// The message the Send test button sends.
    pub fn test(server: &str, destination: &str, now: i64) -> Self {
        Self {
            event: None,
            title: "Test notification".into(),
            text: format!("{server} can send notifications to “{destination}”."),
            time: now,
            fields: Map::new(),
        }
    }
}

/// Which notifiable event a server event is, if any. A scan's `library_scan_finished` is
/// [`NotificationEvent::TitlesAdded`] (whether it added anything is known when the message
/// is made).
pub fn trigger(event: &Event) -> Option<NotificationEvent> {
    use NotificationEvent as N;
    match event {
        Event::PlaybackStarted { .. } => Some(N::PlaybackStarted),
        Event::PlaybackStopped { .. } => Some(N::PlaybackStopped),
        Event::LibraryScanFinished { .. } => Some(N::TitlesAdded),
        Event::UserSignedUp {
            invite_id: None, ..
        } => Some(N::SignUp),
        Event::UserSignedUp {
            invite_id: Some(_), ..
        } => Some(N::InviteUsed),
        Event::SignInLockedOut { .. } => Some(N::SignInLockout),
        Event::LibraryScanFailed { .. } => Some(N::ScanFailed),
        Event::TranscodeFailed { .. } => Some(N::TranscodeFailed),
        Event::PluginStopped { .. } => Some(N::PluginStopped),
        Event::UserCreated { .. }
        | Event::UserUpdated { .. }
        | Event::UserDeleted { .. }
        | Event::RoleCreated { .. }
        | Event::RoleUpdated { .. }
        | Event::RoleDeleted { .. }
        | Event::AppearanceChanged
        | Event::LibraryCreated { .. }
        | Event::LibraryUpdated { .. }
        | Event::LibraryDeleted { .. }
        | Event::LibraryScanStarted { .. }
        | Event::ItemAdded { .. }
        | Event::ItemUpdated { .. }
        | Event::ItemRemoved { .. }
        | Event::MetadataRefreshed { .. }
        | Event::PlaybackProgress { .. }
        | Event::ItemPlayed { .. }
        | Event::PlaybackPaused { .. }
        | Event::PlaybackResumed { .. }
        | Event::WatchHistoryCleared { .. }
        | Event::PlaybackMessage { .. }
        | Event::ServerStopping { .. } => None,
    }
}

/// Titles a scan adds per library, until its `library_scan_finished`: one notification per
/// scan, not one per file.
#[derive(Debug, Default)]
pub struct Additions {
    by_library: HashMap<i64, Vec<i64>>,
}

/// Titles kept per library and scan; a larger scan's message counts the rest.
const MAX_TRACKED: usize = 500;

impl Additions {
    /// Follows the bus: notes added items, forgets a library's when its scan stopped on an
    /// error or it was deleted.
    pub fn note(&mut self, event: &Event) {
        match event {
            Event::ItemAdded {
                item_id,
                library_id,
                ..
            } => {
                let ids = self.by_library.entry(*library_id).or_default();
                if ids.len() < MAX_TRACKED {
                    ids.push(*item_id);
                }
            }
            Event::LibraryScanFailed {
                library_id,
                error: Some(_),
                ..
            }
            | Event::LibraryDeleted { library_id } => {
                self.by_library.remove(library_id);
            }
            _ => {}
        }
    }

    /// The items added to a library since the last call.
    pub fn take(&mut self, library_id: i64) -> Vec<i64> {
        self.by_library.remove(&library_id).unwrap_or_default()
    }
}

/// Builds the message for an event that [`trigger`]s one. `added`: the items a finished
/// scan added ([`Additions::take`]). `None` when there's nothing to say (a scan that added
/// nothing).
pub async fn build(db: &Db, event: &Event, added: &[i64], now: i64) -> Option<Message> {
    let kind = trigger(event)?;
    let mut fields = match serde_json::to_value(event) {
        Ok(Value::Object(map)) => map,
        _ => Map::new(),
    };
    fields.remove("type");
    let (title, text) = match event {
        Event::PlaybackStarted {
            user_id,
            item_id,
            mode,
            device,
            client,
            ..
        } => (
            format!("{} started watching", user_name(db, *user_id).await),
            format!(
                "{} on {} ({client}) · {}",
                item_name(db, *item_id).await,
                one_line(device, 64),
                match mode {
                    PlayMode::Direct => "direct play",
                    PlayMode::Remux => "remux",
                    PlayMode::Transcode => "transcode",
                }
            ),
        ),
        Event::PlaybackStopped {
            user_id,
            item_id,
            started_at,
            ..
        } => (
            format!("{} stopped watching", user_name(db, *user_id).await),
            format!(
                "{} after {}",
                item_name(db, *item_id).await,
                duration(now - started_at)
            ),
        ),
        Event::LibraryScanFinished {
            library_id,
            added: count,
            ..
        } => {
            if *count == 0 {
                return None;
            }
            fields.insert("itemIds".into(), Value::from(added.to_vec()));
            (
                format!("New in {}", library_name(db, *library_id).await),
                added_text(db, added, *count).await,
            )
        }
        Event::UserSignedUp { user_id, invite_id } => {
            let who = account_name(db, *user_id).await;
            match invite_id {
                None => ("New account".into(), format!("{who} signed up.")),
                Some(id) => {
                    let note = accounts::get_invite(db, *id)
                        .await
                        .ok()
                        .flatten()
                        .map(|i| one_line(&i.note, 80))
                        .filter(|n| !n.is_empty());
                    let text = match note {
                        Some(note) => format!("{who} signed up with the invite “{note}”."),
                        None => format!("{who} signed up with an invite."),
                    };
                    ("Invite used".into(), text)
                }
            }
        }
        Event::SignInLockedOut { name, address, .. } => (
            "Sign-in locked".into(),
            match address {
                Some(address) => format!(
                    "Too many failed sign-ins for “{}” from {address}. Signing in is paused for a while.",
                    one_line(name, 64)
                ),
                None => format!(
                    "Too many failed sign-ins for “{}”. Signing in is paused for a while.",
                    one_line(name, 64)
                ),
            },
        ),
        Event::LibraryScanFailed {
            library_id,
            unavailable_folders,
            error,
        } => (
            format!("Scan failed: {}", library_name(db, *library_id).await),
            match (error, unavailable_folders) {
                (Some(error), _) => format!("The scan stopped: {}", one_line(error, 300)),
                (None, 1) => {
                    "One of its folders is unavailable; its titles were kept as they were.".into()
                }
                (None, n) => format!(
                    "{n} of its folders are unavailable; their titles were kept as they were."
                ),
            },
        ),
        Event::TranscodeFailed {
            user_id,
            item_id,
            error,
            ..
        } => (
            "Transcoding failed".into(),
            format!(
                "{} for {}: {}",
                item_name(db, *item_id).await,
                user_name(db, *user_id).await,
                one_line(error, 300)
            ),
        ),
        Event::PluginStopped { plugin_id, error } => (
            format!("Plugin stopped: {}", plugin_name(db, plugin_id).await),
            format!("Turned off after crashing: {}", one_line(error, 300)),
        ),
        _ => return None,
    };
    Some(Message {
        event: Some(kind),
        title,
        text,
        time: now,
        fields,
    })
}

/// Text from users or files, on one line and at most `max` characters.
pub(crate) fn one_line(text: &str, max: usize) -> String {
    let flat: String = text
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    let flat = flat.trim();
    if flat.chars().count() <= max {
        return flat.to_owned();
    }
    let mut cut: String = flat.chars().take(max.saturating_sub(1)).collect();
    cut.push('…');
    cut
}

async fn user_name(db: &Db, id: i64) -> String {
    match users::get(db, id).await {
        Ok(Some(user)) => one_line(&user.display_name, 64),
        _ => "A deleted account".into(),
    }
}

/// `Display Name (username)`, or the username alone when they're the same.
async fn account_name(db: &Db, id: i64) -> String {
    match users::get(db, id).await {
        Ok(Some(user)) if user.display_name == user.username => one_line(&user.username, 64),
        Ok(Some(user)) => format!(
            "{} ({})",
            one_line(&user.display_name, 64),
            one_line(&user.username, 64)
        ),
        _ => "A deleted account".into(),
    }
}

async fn library_name(db: &Db, id: i64) -> String {
    match libraries::get(db, id).await {
        Ok(Some(library)) => one_line(&library.name, 64),
        _ => "a deleted library".into(),
    }
}

async fn plugin_name(db: &Db, id: &str) -> String {
    let name = plugins::get(db, id)
        .await
        .ok()
        .flatten()
        .and_then(|row| serde_json::from_str::<Value>(&row.manifest).ok())
        .and_then(|m| m.get("name").and_then(Value::as_str).map(str::to_owned));
    one_line(&name.unwrap_or_else(|| id.to_owned()), 64)
}

/// A title as people say it: `Alien (1979)`, `Severance S01E02 · Half Loop`.
async fn item_name(db: &Db, id: i64) -> String {
    let Ok(Some(item)) = items::get(db, id).await else {
        return "a title that's gone".into();
    };
    let title = one_line(&item.title, 120);
    match item.kind {
        ItemKind::Movie | ItemKind::Series => match item.year {
            Some(year) => format!("{title} ({year})"),
            None => title,
        },
        ItemKind::Season => {
            let series = parent_title(db, item.parent_id).await;
            match (series, item.index_number) {
                (Some(series), Some(n)) => format!("{series} season {n}"),
                (Some(series), None) => format!("{series} · {title}"),
                (None, _) => title,
            }
        }
        ItemKind::Episode => {
            let season = match item.parent_id {
                Some(id) => items::get(db, id).await.ok().flatten(),
                None => None,
            };
            let series = match &season {
                Some(season) => parent_title(db, season.parent_id).await,
                None => None,
            };
            let code = match (
                season.as_ref().and_then(|s| s.index_number),
                item.index_number,
            ) {
                (Some(s), Some(e)) => format!(" S{s:02}E{e:02}"),
                (None, Some(e)) => format!(" E{e:02}"),
                _ => String::new(),
            };
            match series {
                Some(series) => format!("{series}{code} · {title}"),
                None => title,
            }
        }
    }
}

async fn parent_title(db: &Db, id: Option<i64>) -> Option<String> {
    let item = items::get(db, id?).await.ok().flatten()?;
    Some(one_line(&item.title, 120))
}

/// Shown in an added-titles message; the rest are counted.
const LISTED: usize = 5;

/// `Added: Alien (1979), Severance (3 episodes) and 2 more.` Episodes and seasons count
/// under their show. `count`: what the scan reported, for when the items weren't tracked.
async fn added_text(db: &Db, ids: &[i64], count: u64) -> String {
    // Each new title once, in the order they were added; a show with its new episodes.
    let mut titles: Vec<(i64, String, u64)> = Vec::new();
    let mut add =
        |id: i64, name: String, episodes: u64| match titles.iter_mut().find(|(t, ..)| *t == id) {
            Some(entry) => entry.2 += episodes,
            None => titles.push((id, name, episodes)),
        };
    for id in ids {
        let Ok(Some(item)) = items::get(db, *id).await else {
            continue;
        };
        match item.kind {
            ItemKind::Movie | ItemKind::Series => {
                let name = match item.year {
                    Some(year) => format!("{} ({year})", one_line(&item.title, 120)),
                    None => one_line(&item.title, 120),
                };
                add(item.id, name, 0);
            }
            ItemKind::Season => {}
            ItemKind::Episode => {
                let season = match item.parent_id {
                    Some(id) => items::get(db, id).await.ok().flatten(),
                    None => None,
                };
                let series = match season.and_then(|s| s.parent_id) {
                    Some(id) => items::get(db, id).await.ok().flatten(),
                    None => None,
                };
                if let Some(series) = series {
                    let name = match series.year {
                        Some(year) => format!("{} ({year})", one_line(&series.title, 120)),
                        None => one_line(&series.title, 120),
                    };
                    add(series.id, name, 1);
                }
            }
        }
    }
    if titles.is_empty() {
        return match count {
            1 => "1 new item.".into(),
            n => format!("{n} new items."),
        };
    }
    let names: Vec<String> = titles
        .iter()
        .map(|(_, name, episodes)| match episodes {
            0 => name.clone(),
            1 => format!("{name} (1 episode)"),
            n => format!("{name} ({n} episodes)"),
        })
        .collect();
    let listed = &names[..names.len().min(LISTED)];
    let more = names.len() - listed.len();
    let list = match (listed, more) {
        ([one], 0) => one.clone(),
        (_, 0) => {
            let (last, rest) = listed.split_last().unwrap_or((&listed[0], &[]));
            format!("{} and {last}", rest.join(", "))
        }
        (_, more) => format!("{} and {more} more", listed.join(", ")),
    };
    format!("Added: {list}.")
}

/// `1 h 5 min`, `12 min`, `under a minute`.
fn duration(ms: i64) -> String {
    let minutes = ms.max(0) / 60_000;
    match (minutes / 60, minutes % 60) {
        (0, 0) => "under a minute".into(),
        (0, m) => format!("{m} min"),
        (h, 0) => format!("{h} h"),
        (h, m) => format!("{h} h {m} min"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use truckbed_core::model::{BuiltinRole, LibraryAccess, LibraryKind, NotificationEvent as N};

    #[test]
    fn every_notifiable_event_has_a_trigger() {
        let events = [
            Event::PlaybackStarted {
                session_id: "s".into(),
                user_id: 1,
                item_id: 1,
                mode: PlayMode::Direct,
                device: String::new(),
                client: String::new(),
                address: None,
            },
            Event::PlaybackStopped {
                session_id: "s".into(),
                user_id: 1,
                item_id: 1,
                position_ms: None,
                started_at: 0,
            },
            Event::LibraryScanFinished {
                library_id: 1,
                added: 1,
                updated: 0,
                removed: 0,
                failed: 0,
            },
            Event::UserSignedUp {
                user_id: 1,
                invite_id: None,
            },
            Event::UserSignedUp {
                user_id: 1,
                invite_id: Some(1),
            },
            Event::SignInLockedOut {
                name: "x".into(),
                address: None,
                user_id: None,
            },
            Event::LibraryScanFailed {
                library_id: 1,
                unavailable_folders: 1,
                error: None,
            },
            Event::TranscodeFailed {
                session_id: "s".into(),
                user_id: 1,
                item_id: 1,
                error: String::new(),
            },
            Event::PluginStopped {
                plugin_id: "p".into(),
                error: String::new(),
            },
        ];
        let triggered: Vec<N> = events.iter().filter_map(trigger).collect();
        assert_eq!(triggered, N::ALL);
    }

    #[test]
    fn durations_and_lines() {
        assert_eq!(duration(30_000), "under a minute");
        assert_eq!(duration(12 * 60_000), "12 min");
        assert_eq!(duration(65 * 60_000), "1 h 5 min");
        assert_eq!(duration(120 * 60_000), "2 h");
        assert_eq!(one_line(" a\nb\tc ", 10), "a b c");
        assert_eq!(one_line("abcdef", 4), "abc…");
    }

    async fn movie(db: &Db, library: i64, title: &str, year: i32) -> i64 {
        items::upsert_scanned(
            db,
            &items::ScannedItem {
                library_id: library,
                parent_id: None,
                kind: ItemKind::Movie,
                identity: &format!("movie:{title}"),
                title,
                year: Some(year),
                index_number: None,
                index_number_end: None,
                path: None,
            },
        )
        .await
        .unwrap()
        .0
    }

    async fn child(
        db: &Db,
        library: i64,
        parent: Option<i64>,
        kind: ItemKind,
        title: &str,
        n: Option<i32>,
    ) -> i64 {
        items::upsert_scanned(
            db,
            &items::ScannedItem {
                library_id: library,
                parent_id: parent,
                kind,
                identity: &format!("{kind}:{title}:{n:?}:{parent:?}"),
                title,
                year: None,
                index_number: n,
                index_number_end: None,
                path: None,
            },
        )
        .await
        .unwrap()
        .0
    }

    #[tokio::test]
    async fn messages_name_people_titles_and_libraries() {
        let db = Db::in_memory().await.unwrap();
        let library = libraries::create(&db, "Movies", LibraryKind::Movies, &[])
            .await
            .unwrap();
        let sam = users::create(
            &db,
            &users::NewUser {
                username: "sam".into(),
                display_name: "Sam Q".into(),
                password_hash: "x".into(),
                role: BuiltinRole::Default.into(),
                library_access: LibraryAccess::Role,
                library_ids: vec![],
                email: None,
                email_verified: false,
            },
        )
        .await
        .unwrap();
        let alien = movie(&db, library, "Alien", 1979).await;
        let show = child(&db, library, None, ItemKind::Series, "Severance", None).await;
        let season = child(
            &db,
            library,
            Some(show),
            ItemKind::Season,
            "Season 1",
            Some(1),
        )
        .await;
        let episode = child(
            &db,
            library,
            Some(season),
            ItemKind::Episode,
            "Half Loop",
            Some(2),
        )
        .await;
        let started = build(
            &db,
            &Event::PlaybackStarted {
                session_id: "s".into(),
                user_id: sam,
                item_id: episode,
                mode: PlayMode::Transcode,
                device: "Living room".into(),
                client: "web".into(),
                address: Some("10.0.0.2".into()),
            },
            &[],
            1_000,
        )
        .await
        .unwrap();
        assert_eq!(started.event, Some(N::PlaybackStarted));
        assert_eq!(started.title, "Sam Q started watching");
        assert_eq!(
            started.text,
            "Severance S01E02 · Half Loop on Living room (web) · transcode"
        );
        assert_eq!(started.fields["address"], "10.0.0.2");
        assert!(!started.fields.contains_key("type"));

        let stopped = build(
            &db,
            &Event::PlaybackStopped {
                session_id: "s".into(),
                user_id: sam,
                item_id: alien,
                position_ms: None,
                started_at: 0,
            },
            &[],
            65 * 60_000,
        )
        .await
        .unwrap();
        assert_eq!(
            (stopped.title.as_str(), stopped.text.as_str()),
            ("Sam Q stopped watching", "Alien (1979) after 1 h 5 min")
        );

        let signed_up = build(
            &db,
            &Event::UserSignedUp {
                user_id: sam,
                invite_id: None,
            },
            &[],
            0,
        )
        .await
        .unwrap();
        assert_eq!(signed_up.event, Some(N::SignUp));
        assert_eq!(signed_up.text, "Sam Q (sam) signed up.");

        let gone = build(
            &db,
            &Event::TranscodeFailed {
                session_id: "s".into(),
                user_id: 999,
                item_id: 999,
                error: "Conversion failed!\nreally".into(),
            },
            &[],
            0,
        )
        .await
        .unwrap();
        assert_eq!(
            gone.text,
            "a title that's gone for A deleted account: Conversion failed! really"
        );
    }

    #[tokio::test]
    async fn one_message_per_scan_lists_what_it_added() {
        let db = Db::in_memory().await.unwrap();
        let library = libraries::create(&db, "Films", LibraryKind::Movies, &[])
            .await
            .unwrap();
        let mut ids = Vec::new();
        for (n, title) in ["A", "B", "C", "D", "E", "F", "G"].iter().enumerate() {
            ids.push(movie(&db, library, title, 2000 + n as i32).await);
        }
        let show = child(&db, library, None, ItemKind::Series, "Show", None).await;
        let season = child(&db, library, Some(show), ItemKind::Season, "S1", Some(1)).await;
        let e1 = child(
            &db,
            library,
            Some(season),
            ItemKind::Episode,
            "One",
            Some(1),
        )
        .await;
        let e2 = child(
            &db,
            library,
            Some(season),
            ItemKind::Episode,
            "Two",
            Some(2),
        )
        .await;

        let finished = |added| Event::LibraryScanFinished {
            library_id: library,
            added,
            updated: 0,
            removed: 0,
            failed: 0,
        };
        let mut additions = Additions::default();
        for id in [ids[0], show, season, e1, e2] {
            additions.note(&Event::ItemAdded {
                item_id: id,
                library_id: library,
                kind: ItemKind::Movie,
            });
        }
        let added = additions.take(library);
        assert!(additions.take(library).is_empty(), "taken once");
        let m = build(&db, &finished(5), &added, 0).await.unwrap();
        assert_eq!(m.event, Some(N::TitlesAdded));
        assert_eq!(m.title, "New in Films");
        assert_eq!(m.text, "Added: A (2000) and Show (2 episodes).");
        assert_eq!(m.fields["itemIds"], serde_json::json!(added));

        let m = build(&db, &finished(7), &ids, 0).await.unwrap();
        assert_eq!(
            m.text,
            "Added: A (2000), B (2001), C (2002), D (2003), E (2004) and 2 more."
        );
        // Items the subscriber missed are counted.
        let m = build(&db, &finished(3), &[], 0).await.unwrap();
        assert_eq!(m.text, "3 new items.");
        // A scan that added nothing says nothing.
        assert!(build(&db, &finished(0), &[], 0).await.is_none());
    }

    #[test]
    fn additions_are_forgotten_when_a_scan_stops_on_an_error() {
        let mut additions = Additions::default();
        let added = Event::ItemAdded {
            item_id: 1,
            library_id: 7,
            kind: ItemKind::Movie,
        };
        additions.note(&added);
        additions.note(&Event::LibraryScanFailed {
            library_id: 7,
            unavailable_folders: 0,
            error: Some("disk on fire".into()),
        });
        assert!(additions.take(7).is_empty());
        additions.note(&added);
        additions.note(&Event::LibraryScanFailed {
            library_id: 7,
            unavailable_folders: 1,
            error: None,
        });
        assert_eq!(
            additions.take(7),
            [1],
            "a missing folder doesn't undo the rest"
        );
    }
}
