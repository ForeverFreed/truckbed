//! A conversion whose account loses the title's library: the next request for one of its files
//! is answered like one for the title itself, and ends the playback, which frees its slot.

use axum::http::StatusCode;
use futures::future::join_all;
use serde_json::{Value, json};
use truckbed_core::events::Event;

use crate::common::{Harness, movie, role, user};
use crate::ownership::{convert, with_idle_ffmpeg};
use crate::paused::refused;

/// An account that sees two libraries through its role, and a film in one of them.
struct World {
    h: Harness,
    admin: String,
    viewer: String,
    role: i64,
    film: i64,
    /// The library of `film`.
    library: i64,
    other: i64,
}

impl World {
    async fn new() -> Self {
        let h = with_idle_ffmpeg().await;
        let admin = h.admin().await;
        let (library, film) = movie(&h, "Film").await;
        let (other, _) = movie(&h, "Other").await;
        let sees =
            json!({"name": "Viewers", "allLibraries": false, "libraryIds": [library, other]});
        let role = role(&h, &admin, sees).await;
        let (_, viewer) = user(&h, &admin, "viewer", json!({"roleId": role})).await;
        Self {
            h,
            admin,
            viewer,
            role,
            film,
            library,
            other,
        }
    }

    /// Changes which libraries the viewer's role sees.
    async fn sees(&self, libraries: &[i64]) {
        let uri = format!("/api/v1/roles/{}", self.role);
        let body = json!({"libraryIds": libraries});
        self.h.patch(&uri, Some(&self.admin), body).await.json_ok();
    }

    /// Every URL that serves what a conversion plays. The idle ffmpeg writes nothing, so only
    /// the first answers its viewer; without the check, the others wait for the encoder.
    async fn media_of(&self, session: &str) -> [String; 4] {
        let base = format!("/api/v1/playback/{session}");
        let state = self.h.get(&base, Some(&self.viewer)).await.json_ok();
        let rendition = state["renditions"][0]["id"].as_str().unwrap();
        [
            format!("{base}/{rendition}/index.m3u8"),
            format!("{base}/master.m3u8"),
            format!("{base}/{rendition}/init.mp4"),
            format!("{base}/{rendition}/0.m4s"),
        ]
    }

    /// The sessions of `GET /playback`.
    async fn playbacks(&self) -> Vec<String> {
        let list = self.h.get("/api/v1/playback", Some(&self.admin)).await;
        let list = list.json_ok();
        let ids = list.as_array().unwrap().iter().map(|p| &p["id"]);
        ids.map(|id| id.as_str().unwrap().to_owned()).collect()
    }
}

#[tokio::test]
async fn a_conversion_ends_when_its_account_loses_the_library() {
    let w = World::new().await;
    let h = &w.h;
    let title = format!("/api/v1/items/{}", w.film);
    // The other slots are taken, so whether this one is free shows.
    let mut others = Vec::new();
    for _ in 0..3 {
        others.push(convert(h, &w.admin, w.film, None).await);
    }

    for (n, what) in [
        "a playlist",
        "the master playlist",
        "the init segment",
        "a segment",
    ]
    .into_iter()
    .enumerate()
    {
        w.sees(&[w.library, w.other]).await;
        let session = convert(h, &w.viewer, w.film, None).await;
        let media = w.media_of(&session).await;
        refused(h, &w.admin, w.film).await;

        // A change that leaves the library alone leaves the playback alone.
        w.sees(&[w.library]).await;
        let playlist = h.get(&media[0], Some(&w.viewer)).await;
        assert_eq!(playlist.status, StatusCode::OK, "{}", playlist.text());

        w.sees(&[w.other]).await;
        let asked = h.get(&media[n], Some(&w.viewer)).await;
        assert_eq!(
            asked.status,
            StatusCode::NOT_FOUND,
            "{what}: {}",
            asked.text()
        );
        let titles = h.get(&title, Some(&w.viewer)).await;
        assert_eq!(asked.text(), titles.text(), "{what}, like the title itself");

        assert!(!w.playbacks().await.contains(&session), "{what} ends it");
        assert!(h.state.transcoder.get(&session).is_none(), "{what}");
        let next = convert(h, &w.admin, w.film, None).await;
        let ended = h
            .delete(&format!("/api/v1/playback/{next}"), Some(&w.admin))
            .await;
        assert_eq!(ended.status, StatusCode::NO_CONTENT, "{}", ended.text());
    }
    assert_eq!(w.playbacks().await, others, "nobody else's ended");
    h.state.transcoder.stop_all().await;
}

/// A player asks for several files at once: they all come too late, and the playback ends once.
#[tokio::test]
async fn overlapping_requests_after_a_lost_library_end_the_playback_once() {
    let w = World::new().await;
    let h = &w.h;
    let session = convert(h, &w.viewer, w.film, None).await;
    let media = w.media_of(&session).await;
    w.sees(&[]).await;
    let mut events = h.state.bus.subscribe();
    let requests = media.iter().cycle().take(12);
    let answers = join_all(requests.map(|uri| h.get(uri, Some(&w.viewer)))).await;
    for answer in answers {
        assert_eq!(answer.status, StatusCode::NOT_FOUND, "{}", answer.text());
        assert_eq!(answer.json()["code"], "not_found");
    }
    // Published before the answers, so they are waiting already.
    let stopped: Vec<Value> = std::iter::from_fn(|| events.try_recv().ok())
        .filter(|e| matches!(**e, Event::PlaybackStopped { .. }))
        .map(|e| serde_json::to_value(&*e).unwrap()["sessionId"].clone())
        .collect();
    assert_eq!(stopped, [json!(session)]);
}
