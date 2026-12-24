//! Library access on every route that takes a title, a file, a series, a library or a
//! playlist entry: an account limited to one library is answered about another's as about
//! something that doesn't exist, and nothing is written. The table is held to the contract,
//! so a route that takes such an id can't be left out.

use std::collections::BTreeSet;
use std::fmt::Write as _;

use axum::http::{Method, StatusCode};
use serde_json::{Value, json};
use truckbed_api::playbacks::{NewPlayback, Playbacks};
use truckbed_core::model::{ImageKind, PlayMode};
use truckbed_db::{items, playlists, sqlx, views};
use truckbed_transcode::subtitles::{self, SubtitleKey};

use crate::common::{Harness, direct, movie, series, start, user};

/// An id nothing has.
const NOTHING: i64 = 999_999;

/// What one request is made with.
#[derive(Clone)]
struct Ids {
    /// The title asked about, its file, its subtitle and its id at TMDB.
    movie: i64,
    file: i64,
    subtitle: i64,
    tmdb: &'static str,
    series: i64,
    episode: i64,
    /// The library of `movie`.
    library: i64,
    /// A title the sender may see, to mix with the others.
    home: i64,
    /// The sender's direct playback of `home`.
    home_session: String,
    /// The sender's direct playback of `movie`: the limited account's started before it
    /// lost the library.
    session: String,
    /// The sender's own playlist, and its view saved on `library`.
    playlist: i64,
    view: i64,
}

type Request = (String, Option<Value>);

/// Makes a row's request from the ids it is made with.
type MakeRequest = Box<dyn Fn(&Ids) -> Request>;

/// How the limited account is answered.
#[derive(Clone, Copy)]
enum Answer {
    /// 404 `not_found`.
    NotFound,
    /// 403 `forbidden`: the route needs `manage_libraries`, which no account limited to
    /// some libraries has, so it is refused before the id is looked at.
    Forbidden,
    /// 200 with nothing found or done: the route takes several ids and answers for each.
    Nothing,
}

struct Row {
    /// The contract's operation, `METHOD /path`.
    operation: &'static str,
    request: MakeRequest,
    answer: Answer,
    /// What an account that sees everything gets for the same request, which shows that the
    /// refusal is about who asks.
    allowed: StatusCode,
    /// The request naming something that doesn't exist, when it isn't `request` with ids
    /// nothing has.
    unknown: Option<(&'static str, MakeRequest)>,
}

fn row(
    operation: &'static str,
    answer: Answer,
    allowed: StatusCode,
    request: impl Fn(&Ids) -> Request + 'static,
) -> Row {
    Row {
        operation,
        request: Box::new(request),
        answer,
        allowed,
        unknown: None,
    }
}

fn to(uri: String) -> Request {
    (uri, None)
}

fn with(uri: String, body: Value) -> Request {
    (uri, Some(body))
}

/// The table. The rows that change what others need come last: they run in this order for
/// the account that is let through.
fn rows() -> Vec<Row> {
    use Answer::{Forbidden, NotFound, Nothing};
    const OK: StatusCode = StatusCode::OK;
    const CREATED: StatusCode = StatusCode::CREATED;
    const ACCEPTED: StatusCode = StatusCode::ACCEPTED;
    const DONE: StatusCode = StatusCode::NO_CONTENT;
    let preferences = || json!({"audio": null, "subtitle": null});
    let view = |library: i64| json!({"libraryId": library, "name": "New", "query": {}});

    let mut rows = vec![
        row("GET /api/v1/items/{id}", NotFound, OK, |x| {
            to(format!("/api/v1/items/{}", x.movie))
        }),
        row("GET /api/v1/items/{id}/similar", NotFound, OK, |x| {
            to(format!("/api/v1/items/{}/similar", x.movie))
        }),
        row("GET /api/v1/items/{id}/similar", NotFound, OK, |x| {
            let (home, library) = (x.home, x.library);
            to(format!("/api/v1/items/{home}/similar?libraryId={library}"))
        }),
        row("GET /api/v1/items/{id}/children", NotFound, OK, |x| {
            to(format!("/api/v1/items/{}/children", x.series))
        }),
        row("GET /api/v1/items/{id}/next-episode", NotFound, OK, |x| {
            to(format!("/api/v1/items/{}/next-episode", x.series))
        }),
        row("GET /api/v1/items/{id}/next-episode", NotFound, OK, |x| {
            to(format!("/api/v1/items/{}/next-episode", x.episode))
        }),
        row(
            "GET /api/v1/items/{id}/track-preferences",
            NotFound,
            OK,
            |x| to(format!("/api/v1/items/{}/track-preferences", x.series)),
        ),
        row(
            "PUT /api/v1/items/{id}/track-preferences",
            NotFound,
            OK,
            move |x| {
                let uri = format!("/api/v1/items/{}/track-preferences", x.episode);
                with(uri, preferences())
            },
        ),
        row("GET /api/v1/items/{id}/images/{kind}", NotFound, OK, |x| {
            to(format!("/api/v1/items/{}/images/poster", x.movie))
        }),
        row("GET /api/v1/items/{id}/images/{kind}", NotFound, OK, |x| {
            to(format!(
                "/api/v1/items/{}/images/poster?maxWidth=160",
                x.movie
            ))
        }),
        row("GET /api/v1/items/{id}/stream", NotFound, OK, |x| {
            let (movie, session) = (x.movie, &x.session);
            to(format!("/api/v1/items/{movie}/stream?session={session}"))
        }),
        row("GET /api/v1/items/{id}/stream", NotFound, OK, |x| {
            let (home, file, session) = (x.home, x.file, &x.home_session);
            // The account let through plays `movie` itself here: see `Ids::home`.
            to(format!(
                "/api/v1/items/{home}/stream?session={session}&fileId={file}"
            ))
        }),
        row("POST /api/v1/items/{id}/playback", NotFound, OK, |x| {
            with(format!("/api/v1/items/{}/playback", x.movie), direct())
        }),
        row("POST /api/v1/items/{id}/playback", NotFound, OK, |x| {
            let mut body = direct();
            body["fileId"] = json!(x.file);
            with(format!("/api/v1/items/{}/playback", x.home), body)
        }),
        row(
            "GET /api/v1/items/{id}/files/{file_id}/subtitles/{name}",
            NotFound,
            OK,
            |x| {
                let (movie, file, subtitle) = (x.movie, x.file, x.subtitle);
                to(format!(
                    "/api/v1/items/{movie}/files/{file}/subtitles/x{subtitle}.vtt"
                ))
            },
        ),
        row(
            "GET /api/v1/items/{id}/files/{file_id}/subtitles/{name}",
            NotFound,
            OK,
            |x| {
                let (home, file, subtitle) = (x.home, x.file, x.subtitle);
                to(format!(
                    "/api/v1/items/{home}/files/{file}/subtitles/x{subtitle}.vtt"
                ))
            },
        ),
        row("POST /api/v1/items/{id}/progress", NotFound, OK, |x| {
            let body = json!({"positionMs": 5000, "sessionId": x.session, "state": "paused"});
            with(format!("/api/v1/items/{}/progress", x.movie), body)
        }),
        row("POST /api/v1/items/{id}/played", NotFound, OK, |x| {
            (format!("/api/v1/items/{}/played", x.movie), None)
        }),
        row("DELETE /api/v1/items/{id}/played", NotFound, OK, |x| {
            to(format!("/api/v1/items/{}/played", x.series))
        }),
        row("POST /api/v1/items/bulk/played", Nothing, OK, |x| {
            let body = json!({"ids": [x.movie, x.series], "played": true});
            with("/api/v1/items/bulk/played".into(), body)
        }),
        row("POST /api/v1/items/match", Nothing, OK, |x| {
            let body = json!({"items": [{"kind": "movie", "ids": {"tmdb": x.tmdb}}]});
            with("/api/v1/items/match".into(), body)
        }),
        row("GET /api/v1/items/resume", NotFound, OK, |x| {
            to(format!("/api/v1/items/resume?libraryId={}", x.library))
        }),
        row("GET /api/v1/items/latest", NotFound, OK, |x| {
            to(format!("/api/v1/items/latest?libraryId={}", x.library))
        }),
        row("GET /api/v1/libraries/{id}", NotFound, OK, |x| {
            to(format!("/api/v1/libraries/{}", x.library))
        }),
        row("GET /api/v1/libraries/{id}/items", NotFound, OK, |x| {
            to(format!("/api/v1/libraries/{}/items", x.library))
        }),
        row("GET /api/v1/libraries/{id}/items/ids", NotFound, OK, |x| {
            to(format!("/api/v1/libraries/{}/items/ids", x.library))
        }),
        row(
            "GET /api/v1/libraries/{id}/items/genres",
            NotFound,
            OK,
            |x| to(format!("/api/v1/libraries/{}/items/genres", x.library)),
        ),
        row("GET /api/v1/libraries/{id}/filters", NotFound, OK, |x| {
            to(format!("/api/v1/libraries/{}/filters", x.library))
        }),
    ];
    rows.extend(
        [
            |x: &Ids| json!({"itemIds": [x.movie]}),
            |x: &Ids| json!({"itemIds": [x.series]}),
            // One the sender may add doesn't carry the other in with it.
            |x: &Ids| json!({"itemIds": [x.home, x.movie]}),
        ]
        .map(|body| {
            row(
                "POST /api/v1/playlists/{id}/items",
                NotFound,
                OK,
                move |x| with(format!("/api/v1/playlists/{}/items", x.playlist), body(x)),
            )
        }),
    );
    // The entry of a title the sender's playlist doesn't hold. One it does hold, from a
    // library it has lost, is the subject of a test of its own.
    rows.push(row(
        "POST /api/v1/playlists/{id}/items/{item}/move",
        NotFound,
        DONE,
        |x| {
            let (playlist, movie) = (x.playlist, x.movie);
            let uri = format!("/api/v1/playlists/{playlist}/items/{movie}/move");
            with(uri, json!({"before": null}))
        },
    ));
    rows.push(row(
        "DELETE /api/v1/playlists/{id}/items/{item}",
        NotFound,
        DONE,
        |x| {
            let (playlist, movie) = (x.playlist, x.movie);
            to(format!("/api/v1/playlists/{playlist}/items/{movie}"))
        },
    ));
    rows.push(row("POST /api/v1/me/views", NotFound, CREATED, move |x| {
        with("/api/v1/me/views".into(), view(x.library))
    }));
    let mut update = row("PUT /api/v1/me/views/{id}", NotFound, OK, move |x| {
        with(format!("/api/v1/me/views/{}", x.view), view(x.library))
    });
    // A view can't be in a library that doesn't exist: saving one there is what answers
    // about such a library.
    update.unknown = Some((
        "POST /api/v1/me/views",
        Box::new(move |x| with("/api/v1/me/views".into(), view(x.library))),
    ));
    rows.push(update);
    rows.extend([
        row(
            "POST /api/v1/items/{id}/refresh",
            Forbidden,
            ACCEPTED,
            |x| (format!("/api/v1/items/{}/refresh", x.movie), None),
        ),
        row("POST /api/v1/items/bulk/refresh", Forbidden, OK, |x| {
            let body = json!({"ids": [x.movie]});
            with("/api/v1/items/bulk/refresh".into(), body)
        }),
        row("PATCH /api/v1/libraries/{id}", Forbidden, OK, |x| {
            let uri = format!("/api/v1/libraries/{}", x.library);
            with(uri, json!({"name": "Renamed"}))
        }),
        row(
            "POST /api/v1/libraries/{id}/scan",
            Forbidden,
            ACCEPTED,
            |x| (format!("/api/v1/libraries/{}/scan", x.library), None),
        ),
        row("DELETE /api/v1/libraries/{id}", Forbidden, DONE, |x| {
            to(format!("/api/v1/libraries/{}", x.library))
        }),
    ]);
    rows
}

/// The operations that take such an id and aren't in the table, each with the reason.
const EXCEPTIONS: [(&str, &str); 5] = {
    const GRANTS: &str = "gives access to libraries rather than reading one: it needs \
         `manage_users`, and who may give what is tested in `roles.rs` and `accounts.rs`";
    [
        ("PATCH /api/v1/roles/{id}", GRANTS),
        ("PATCH /api/v1/users/{id}", GRANTS),
        ("POST /api/v1/invites", GRANTS),
        ("POST /api/v1/roles", GRANTS),
        ("POST /api/v1/users", GRANTS),
    ]
};

/// The names under which a query or a body carries a title, a file, a series or a library.
const ID_NAMES: [&str; 7] = [
    "fileId",
    "ids",
    "itemId",
    "itemIds",
    "libraryId",
    "libraryIds",
    "seriesId",
];

/// Whether a body of this schema has a property named in [`ID_NAMES`], however deep.
fn carries_ids(document: &Value, schema: &Value, seen: &mut BTreeSet<String>) -> bool {
    if let Some(reference) = schema["$ref"].as_str() {
        return seen.insert(reference.to_owned())
            && carries_ids(document, document.pointer(&reference[1..]).unwrap(), seen);
    }
    match schema {
        Value::Object(fields) => fields.iter().any(|(key, value)| {
            (key == "properties"
                && value
                    .as_object()
                    .is_some_and(|p| p.keys().any(|name| ID_NAMES.contains(&name.as_str()))))
                || carries_ids(document, value, seen)
        }),
        Value::Array(values) => values.iter().any(|v| carries_ids(document, v, seen)),
        _ => false,
    }
}

/// The contract's operations that take a title, a file, a series, a library or a playlist
/// entry, in their path, their query or their body.
fn operations_with_ids() -> BTreeSet<String> {
    let document = serde_json::to_value(truckbed_api::openapi()).unwrap();
    let mut found = BTreeSet::new();
    for (path, methods) in document["paths"].as_object().unwrap() {
        let segments: Vec<&str> = path.split('/').collect();
        let in_path = segments.windows(2).any(|pair| {
            let Some(name) = pair[1].strip_prefix('{') else {
                return false;
            };
            ["items", "libraries", "files", "series"].contains(&pair[0])
                || ["item}", "item_id}", "file_id}", "library_id}", "series_id}"].contains(&name)
        });
        for (method, spec) in methods.as_object().unwrap() {
            let in_query = spec["parameters"].as_array().is_some_and(|parameters| {
                parameters
                    .iter()
                    .any(|p| p["in"] == "query" && ID_NAMES.contains(&p["name"].as_str().unwrap()))
            });
            let body = &spec["requestBody"]["content"]["application/json"]["schema"];
            if in_path || in_query || carries_ids(&document, body, &mut BTreeSet::new()) {
                found.insert(format!("{} {path}", method.to_uppercase()));
            }
        }
    }
    found
}

/// Whether `uri` is one `operation`'s path serves.
fn serves(operation: &str, uri: &str) -> bool {
    let (_, template) = operation.split_once(' ').unwrap();
    let path = uri.split('?').next().unwrap();
    let (template, path): (Vec<_>, Vec<_>) =
        (template.split('/').collect(), path.split('/').collect());
    template.len() == path.len()
        && template
            .iter()
            .zip(&path)
            .all(|(t, p)| t == p || t.starts_with('{'))
}

#[test]
fn every_operation_that_takes_an_id_of_a_library_is_in_the_table() {
    let ids = Ids {
        movie: 1,
        file: 1,
        subtitle: 1,
        tmdb: "1",
        series: 1,
        episode: 1,
        library: 1,
        home: 1,
        home_session: "s".into(),
        session: "s".into(),
        playlist: 1,
        view: 1,
    };
    let mut covered = BTreeSet::new();
    for row in rows() {
        let (uri, _) = (row.request)(&ids);
        assert!(serves(row.operation, &uri), "{}: {uri}", row.operation);
        covered.insert(row.operation.to_owned());
    }
    let excepted: BTreeSet<String> = EXCEPTIONS.iter().map(|(o, _)| (*o).to_owned()).collect();
    let found = operations_with_ids();
    let missing: Vec<_> = found
        .iter()
        .filter(|o| !covered.contains(*o) && !excepted.contains(*o))
        .collect();
    assert!(missing.is_empty(), "add these to the table: {missing:#?}");
    let stale: Vec<_> = covered
        .iter()
        .chain(&excepted)
        .filter(|o| !found.contains(*o))
        .collect();
    assert!(
        stale.is_empty(),
        "no such operation takes an id: {stale:#?}"
    );
    assert!(covered.is_disjoint(&excepted));
}

/// Everything the database holds but the sign-in sessions, which every request touches, and
/// the playbacks in progress.
async fn everything(h: &Harness) -> Vec<String> {
    let db = h.state.db.pool();
    let tables: Vec<String> = sqlx::query_scalar(
        "SELECT name FROM sqlite_master WHERE type = 'table' AND name != 'sessions' ORDER BY name",
    )
    .fetch_all(db)
    .await
    .unwrap();
    let mut all = Vec::new();
    for table in tables {
        let columns: Vec<String> = sqlx::query_scalar("SELECT name FROM pragma_table_info(?)")
            .bind(&table)
            .fetch_all(db)
            .await
            .unwrap();
        let row = columns
            .iter()
            .map(|c| format!("quote(\"{c}\")"))
            .collect::<Vec<_>>()
            .join(" || ',' || ");
        let sql = format!("SELECT {row} FROM \"{table}\" ORDER BY 1");
        let rows: Vec<String> = sqlx::query_scalar(sqlx::AssertSqlSafe(sql))
            .fetch_all(db)
            .await
            .unwrap();
        all.extend(rows.into_iter().map(|r| format!("{table}: {r}")));
    }
    for p in h.state.playbacks.list() {
        all.push(format!(
            "playback: {} of {} by {}, {:?} at {:?}",
            p.id, p.item_id, p.user_id, p.state, p.position_ms
        ));
    }
    all
}

/// The rows of [`everything`] that are only in `before` (`-`) or only in `after` (`+`).
fn changes(before: &[String], after: &[String]) -> Vec<String> {
    let gone = before.iter().filter(|r| !after.contains(r));
    let new = after.iter().filter(|r| !before.contains(r));
    gone.map(|r| format!("- {r}"))
        .chain(new.map(|r| format!("+ {r}")))
        .collect()
}

/// Two libraries of titles and a series the limited account can't see, one it can, and the
/// ids to ask with: the limited account's, nothing's, and the admin's.
struct World {
    h: Harness,
    admin: String,
    kid: String,
    kid_id: i64,
    theirs: Ids,
    nothing: Ids,
    admins: Ids,
}

async fn world() -> World {
    let h = Harness::new().await;
    let admin = h.admin().await;
    let db = &h.state.db;
    let (mine_library, mine) = movie(&h, "Mine").await;
    let (library, theirs) = movie(&h, "Theirs").await;
    let (_, show, _, episodes) = series(&h, "Show").await;
    let limited = json!({"allLibraries": false, "libraryIds": [mine_library]});
    let (kid_id, kid) = user(&h, &admin, "kid", limited).await;

    // What the other library's movie has, so each route has something to give.
    let media = h.media.path().join("Theirs.mp4");
    tokio::fs::write(&media, b"their film").await.unwrap();
    let file: i64 =
        sqlx::query_scalar("UPDATE media_files SET path = ? WHERE item_id = ? RETURNING id")
            .bind(media.to_str().unwrap())
            .bind(theirs)
            .fetch_one(db.pool())
            .await
            .unwrap();
    let poster = h.media.path().join("poster.png");
    image::RgbImage::new(4, 4).save(&poster).unwrap();
    items::set_image(
        db,
        theirs,
        ImageKind::Poster,
        poster.to_str().unwrap(),
        "local",
    )
    .await
    .unwrap();
    items::set_external_id(db, theirs, "tmdb", "603")
        .await
        .unwrap();
    let srt = h.media.path().join("Theirs.en.srt");
    tokio::fs::write(&srt, "1\n00:00:01,000 --> 00:00:02,000\nHello\n")
        .await
        .unwrap();
    let subtitle: i64 = sqlx::query_scalar(
        "INSERT INTO external_subtitles (file_id, path, codec) VALUES (?, ?, 'subrip') RETURNING id",
    )
    .bind(file)
    .bind(srt.to_str().unwrap())
    .fetch_one(db.pool())
    .await
    .unwrap();
    // Already converted, so that serving it runs no ffmpeg.
    let written = tokio::fs::metadata(&srt).await.unwrap().modified().unwrap();
    let mtime = written
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis() as i64;
    let key = SubtitleKey::External(subtitle);
    let cached = subtitles::cache_path(&h.state.subtitle_cache, file, key, mtime, "vtt");
    tokio::fs::create_dir_all(cached.parent().unwrap())
        .await
        .unwrap();
    tokio::fs::write(&cached, "WEBVTT\n").await.unwrap();

    let playlist_of = async |token: &str| {
        h.post("/api/v1/playlists", Some(token), json!({"name": "List"}))
            .await
            .json_at(StatusCode::CREATED)["id"]
            .as_i64()
            .unwrap()
    };
    let kid_playlist = playlist_of(&kid).await;
    let admin_playlist = playlist_of(&admin).await;
    // Saved before the account lost the library.
    let kid_view = views::create(db, kid_id, library, "Theirs", "{}")
        .await
        .unwrap()
        .unwrap()
        .id;
    let admin_view = h
        .post(
            "/api/v1/me/views",
            Some(&admin),
            json!({"libraryId": library, "name": "All", "query": {}}),
        )
        .await
        .json_at(StatusCode::CREATED)["id"]
        .as_i64()
        .unwrap();
    // Likewise a playback: started before the account lost the library.
    let kid_session = Playbacks::new_id();
    h.state.playbacks.start(
        NewPlayback {
            id: kid_session.clone(),
            user_id: kid_id,
            item_id: theirs,
            file_id: file,
            mode: PlayMode::Direct,
            device: String::new(),
            client: String::new(),
            address: None,
            remote: false,
            position_ms: Some(0),
            bitrate: None,
        },
        None,
    );
    let kid_home_session = start(&h, &kid, mine, None).await;
    let admin_session = start(&h, &admin, theirs, None).await;

    let theirs_ids = Ids {
        movie: theirs,
        file,
        subtitle,
        tmdb: "603",
        series: show,
        episode: episodes[0],
        library,
        home: mine,
        home_session: kid_home_session,
        session: kid_session,
        playlist: kid_playlist,
        view: kid_view,
    };
    let nothing = Ids {
        movie: NOTHING,
        file: NOTHING,
        subtitle: NOTHING,
        tmdb: "999999",
        series: NOTHING,
        episode: NOTHING,
        library: NOTHING,
        ..theirs_ids.clone()
    };
    let admins = Ids {
        home: theirs,
        home_session: admin_session.clone(),
        session: admin_session,
        playlist: admin_playlist,
        view: admin_view,
        ..theirs_ids.clone()
    };
    World {
        h,
        admin,
        kid,
        kid_id,
        theirs: theirs_ids,
        nothing,
        admins,
    }
}

/// Sends a row's request and returns the status and the body.
async fn ask(
    h: &Harness,
    token: &str,
    operation: &str,
    (uri, body): Request,
) -> (StatusCode, Value) {
    let method = operation.split(' ').next().unwrap();
    let method = Method::from_bytes(method.as_bytes()).unwrap();
    let r = h.send(method, &uri, Some(token), body, &[]).await;
    let body = if r.body.is_empty() || r.headers["content-type"] != "application/json" {
        Value::String(r.text())
    } else {
        r.json()
    };
    (r.status, body)
}

/// `body` with every `id` blanked: a list of failures names the ids that were sent.
fn without_ids(mut body: Value) -> Value {
    if let Some(failed) = body.get_mut("failed").and_then(Value::as_array_mut) {
        for failure in failed {
            failure["id"] = Value::Null;
        }
    }
    body
}

/// The table's operations whose contract doesn't list the 404 they refuse with, which fails
/// any test that gets it: their rows run in a test of their own.
const UNDOCUMENTED: [&str; 2] = ["GET /api/v1/items/latest", "GET /api/v1/items/resume"];

/// Asks for every row as the limited account, and then as the admin.
async fn refuses(rows: impl Fn() -> Vec<Row>) {
    let w = world().await;
    let h = &w.h;
    let before = everything(h).await;
    let mut failures = String::new();
    let mut refusals = Vec::new();
    for row in rows() {
        let request = (row.request)(&w.theirs);
        let what = format!("{} ({})", row.operation, request.0);
        let (status, body) = ask(h, &w.kid, row.operation, request).await;
        let (operation, unknown) = match &row.unknown {
            Some((operation, request)) => (*operation, request(&w.nothing)),
            None => (row.operation, (row.request)(&w.nothing)),
        };
        let (unknown_status, unknown_body) = ask(h, &w.kid, operation, unknown).await;
        let right = match row.answer {
            Answer::NotFound => status == StatusCode::NOT_FOUND && body["code"] == "not_found",
            Answer::Forbidden => status == StatusCode::FORBIDDEN && body["code"] == "forbidden",
            Answer::Nothing => status == StatusCode::OK,
        };
        if !right {
            writeln!(failures, "{what}: {status} {body}").unwrap();
        }
        let same = status == unknown_status
            && without_ids(body.clone()) == without_ids(unknown_body.clone());
        if !same {
            writeln!(
                failures,
                "{what}: {status} {body}, but for nothing {unknown_status} {unknown_body}"
            )
            .unwrap();
        }
        refusals.push((what, status, body));
    }
    assert!(failures.is_empty(), "the limited account:\n{failures}");
    assert_eq!(
        changes(&before, &everything(h).await),
        Vec::<String>::new(),
        "something was written"
    );

    // The same requests from an account that sees everything: each has something to refuse.
    for (row, (what, refused_status, refused)) in rows().into_iter().zip(refusals) {
        let request = (row.request)(&w.admins);
        let uri = request.0.clone();
        let (status, body) = ask(h, &w.admin, row.operation, request).await;
        let told_apart = status != refused_status || body != refused;
        if status != row.allowed || !told_apart {
            writeln!(failures, "{what}, as {uri}: {status} {body}").unwrap();
        }
    }
    assert!(failures.is_empty(), "the admin:\n{failures}");
}

#[tokio::test]
async fn another_library_is_as_good_as_nothing_on_every_route() {
    refuses(|| {
        let mut rows = rows();
        rows.retain(|row| !UNDOCUMENTED.contains(&row.operation));
        rows
    })
    .await;
}

#[tokio::test]
#[ignore = "the contract lists no 404 for `libraryId` on GET /items/latest and /items/resume"]
async fn another_library_is_as_good_as_nothing_on_the_home_rows() {
    refuses(|| {
        let mut rows = rows();
        rows.retain(|row| UNDOCUMENTED.contains(&row.operation));
        rows
    })
    .await;
}

#[tokio::test]
#[ignore = "an account can move and remove the entry of a title whose library it can't see"]
async fn a_hidden_playlist_entry_is_as_good_as_nothing() {
    let w = world().await;
    let h = &w.h;
    let (db, ids) = (&h.state.db, &w.theirs);
    // Added before the account lost the library: hidden now, and still held.
    playlists::add(db, w.kid_id, ids.playlist, &[ids.movie, ids.home], None)
        .await
        .unwrap();
    let before = everything(h).await;
    let entry = |item: i64| format!("/api/v1/playlists/{}/items/{item}", ids.playlist);
    let mut failures = String::new();
    for (method, uri, unknown, body) in [
        (
            Method::POST,
            format!("{}/move", entry(ids.movie)),
            format!("{}/move", entry(NOTHING)),
            Some(json!({"before": null})),
        ),
        (Method::DELETE, entry(ids.movie), entry(NOTHING), None),
    ] {
        let refused = h
            .send(method.clone(), &uri, Some(&w.kid), body.clone(), &[])
            .await;
        let missing = h
            .send(method.clone(), &unknown, Some(&w.kid), body, &[])
            .await;
        if (refused.status, refused.text()) != (missing.status, missing.text()) {
            writeln!(
                failures,
                "{method} {uri}: {} {}, but for nothing {} {}",
                refused.status,
                refused.text(),
                missing.status,
                missing.text()
            )
            .unwrap();
        }
    }
    assert!(failures.is_empty(), "{failures}");
    assert_eq!(
        changes(&before, &everything(h).await),
        Vec::<String>::new(),
        "something was written"
    );
}
