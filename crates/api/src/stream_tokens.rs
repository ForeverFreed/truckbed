//! Stream tokens: short-lived, narrowly scoped credentials for native players (mpv, Media3,
//! AVPlayer, AVPlay) that can't send the browser's HttpOnly session cookie (docs/decisions.md,
//! "No sign-in tokens in URLs").
//!
//! `POST /items/{id}/playback` with `streamToken: true` returns one. It's valid only as
//! `?st=<token>` on GET/HEAD requests for that playback's own URLs: the HLS session's master
//! and rendition playlists and segments (or, for direct play, the item's file), and the
//! file's subtitles. It ends with its playback, and after [`TTL`] at the latest. Tokens live
//! in memory only, like playbacks, so a restart ends them too.

use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// Hard cap on a token's life, however long its session runs.
pub const TTL: Duration = Duration::from_secs(24 * 60 * 60);

/// The query parameter that carries a stream token.
pub const PARAM: &str = "st";

/// What a stream token allows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StreamGrant {
    pub user_id: i64,
    pub item_id: i64,
    pub file_id: i64,
    /// The playback (`sessionId`).
    pub session_id: String,
    /// The playback is the file itself, not an HLS session.
    pub direct: bool,
    expires: Instant,
}

impl StreamGrant {
    /// Whether this grant covers a GET of `path` (below `/api/v1`) with query `file_id`.
    pub fn allows(&self, path: &str, file_id_param: Option<i64>) -> bool {
        let path = path.strip_prefix(truckbed_core::API_PREFIX).unwrap_or(path);
        let parts: Vec<&str> = path.trim_start_matches('/').split('/').collect();
        let item = self.item_id.to_string();
        let file = self.file_id.to_string();
        match parts.as_slice() {
            // The direct-play file, only the version this grant was issued for.
            ["items", i, "stream"] => {
                self.direct && *i == item && file_id_param == Some(self.file_id)
            }
            ["items", i, "files", f, "subtitles", name] => {
                *i == item && *f == file && !name.is_empty()
            }
            ["playback", s, "master.m3u8"] | ["playback", s, _, _] => {
                !self.direct && self.session_id == *s
            }
            _ => false,
        }
    }
}

/// The live stream tokens.
#[derive(Debug, Default)]
pub struct StreamTokens {
    grants: Mutex<HashMap<String, StreamGrant>>,
}

impl StreamTokens {
    /// A new token for one playback.
    pub fn issue(
        &self,
        user_id: i64,
        item_id: i64,
        file_id: i64,
        session_id: String,
        direct: bool,
    ) -> String {
        let token = truckbed_auth::new_token();
        let now = Instant::now();
        let mut grants = self.grants.lock().expect("stream tokens lock");
        grants.retain(|_, g| g.expires > now);
        grants.insert(
            token.clone(),
            StreamGrant {
                user_id,
                item_id,
                file_id,
                session_id,
                direct,
                expires: now + TTL,
            },
        );
        token
    }

    /// The grant for `token`, if it hasn't expired. `session_alive` says whether a playback
    /// is still live; a grant whose playback ended is dropped.
    pub fn get(&self, token: &str, session_alive: impl Fn(&str) -> bool) -> Option<StreamGrant> {
        let mut grants = self.grants.lock().expect("stream tokens lock");
        let grant = grants.get(token)?;
        let alive = grant.expires > Instant::now() && session_alive(&grant.session_id);
        if !alive {
            grants.remove(token);
            return None;
        }
        Some(grant.clone())
    }

    #[cfg(test)]
    fn expire_all(&self) {
        for g in self.grants.lock().unwrap().values_mut() {
            g.expires = Instant::now() - Duration::from_secs(1);
        }
    }
}

/// The `st` value of a query string.
pub fn from_query(query: Option<&str>) -> Option<&str> {
    query?.split('&').find_map(|pair| {
        let (k, v) = pair.split_once('=')?;
        (k == PARAM && !v.is_empty()).then_some(v)
    })
}

/// Adds `?st=<token>` to every URI in an HLS playlist (URI lines and `URI="..."`
/// attributes), so a player that loaded the playlist with a token keeps sending it. The
/// server's playlists use relative URIs without a query.
pub fn tag_playlist(body: &str, token: &str) -> String {
    let suffix = format!("?{PARAM}={token}");
    let mut out = String::with_capacity(body.len() + 64);
    for line in body.lines() {
        if !line.is_empty() && !line.starts_with('#') {
            out.push_str(line);
            out.push_str(&suffix);
        } else if let Some(start) = line.find("URI=\"") {
            let start = start + 5;
            match line[start..].find('"') {
                Some(len) => {
                    out.push_str(&line[..start + len]);
                    out.push_str(&suffix);
                    out.push_str(&line[start + len..]);
                }
                None => out.push_str(line),
            }
        } else {
            out.push_str(line);
        }
        out.push('\n');
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn grant(session: &str, direct: bool) -> StreamGrant {
        StreamGrant {
            user_id: 1,
            item_id: 7,
            file_id: 9,
            session_id: session.to_owned(),
            direct,
            expires: Instant::now() + TTL,
        }
    }

    #[test]
    fn scope_is_one_playback() {
        let hls = grant("abc", false);
        assert!(hls.allows("/api/v1/playback/abc/master.m3u8", None));
        assert!(hls.allows("/api/v1/playback/abc/h264-720p/index.m3u8", None));
        assert!(hls.allows("/api/v1/playback/abc/h264-720p/3.m4s", None));
        assert!(hls.allows("/api/v1/items/7/files/9/subtitles/s3.vtt", None));
        // Another session, the session's info, other items/files, other routes.
        assert!(!hls.allows("/api/v1/playback/abd/master.m3u8", None));
        assert!(!hls.allows("/api/v1/playback/abc", None));
        assert!(!hls.allows("/api/v1/items/8/files/9/subtitles/s3.vtt", None));
        assert!(!hls.allows("/api/v1/items/7/files/10/subtitles/s3.vtt", None));
        assert!(!hls.allows("/api/v1/items/7/stream", Some(9)));
        assert!(!hls.allows("/api/v1/items/7", None));
        assert!(!hls.allows("/api/v1/me", None));

        let direct = grant("abc", true);
        assert!(direct.allows("/api/v1/items/7/stream", Some(9)));
        assert!(!direct.allows("/api/v1/items/7/stream", None));
        assert!(!direct.allows("/api/v1/items/7/stream", Some(10)));
        assert!(!direct.allows("/api/v1/playback/abc/master.m3u8", None));
    }

    #[test]
    fn ends_with_its_session_or_the_cap() {
        let tokens = StreamTokens::default();
        let t = tokens.issue(1, 7, 9, "abc".into(), false);
        assert!(tokens.get(&t, |_| true).is_some());
        assert!(tokens.get("nope", |_| true).is_none());
        assert!(tokens.get(&t, |_| false).is_none());
        // Dropped for good once its session is gone.
        assert!(tokens.get(&t, |_| true).is_none());

        let d = tokens.issue(1, 7, 9, "def".into(), true);
        assert!(tokens.get(&d, |id| id == "def").is_some());
        tokens.expire_all();
        assert!(tokens.get(&d, |_| true).is_none());
    }

    #[test]
    fn query_and_playlist_tagging() {
        assert_eq!(from_query(Some("fileId=3&st=xyz")), Some("xyz"));
        assert_eq!(from_query(Some("st=")), None);
        assert_eq!(from_query(None), None);
        let master =
            "#EXTM3U\n#EXT-X-STREAM-INF:BANDWIDTH=1,CODECS=\"avc1\"\nh264-720p/index.m3u8\n";
        assert_eq!(
            tag_playlist(master, "T"),
            "#EXTM3U\n#EXT-X-STREAM-INF:BANDWIDTH=1,CODECS=\"avc1\"\nh264-720p/index.m3u8?st=T\n"
        );
        let media = "#EXTM3U\n#EXT-X-MAP:URI=\"init.mp4\"\n#EXTINF:6.000,\n0.m4s\n#EXT-X-ENDLIST\n";
        assert_eq!(
            tag_playlist(media, "T"),
            "#EXTM3U\n#EXT-X-MAP:URI=\"init.mp4?st=T\"\n#EXTINF:6.000,\n0.m4s?st=T\n#EXT-X-ENDLIST\n"
        );
    }
}
