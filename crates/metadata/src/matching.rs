//! Which entry at the metadata provider a title is (docs/decisions.md, Fixing a wrong match):
//! what its sources say, and searching and picking by hand.
//!
//! The sources, in the order in which they win: a pick by hand, the NFO file's ids, the ids in
//! the folder or file name, the entry the title has already, and a search by the name on disk.

use std::time::Duration;

use tokio::time::{Instant, timeout, timeout_at};
use truckbed_core::events::Event;
use truckbed_core::model::{ItemKind, MatchSource};
use truckbed_db::DbError;
use truckbed_db::items::{self, Item};
use truckbed_db::matches::{self, Ids, Match, NewMatch, PickChange};
use truckbed_library::naming;

use crate::locks::TitleGuard;
use crate::nfo::Nfo;
use crate::tmdb::{self, TmdbClient, TmdbError};
use crate::{
    Found, LocalFiles, MetadataError, MetadataService, Movie, Series, TmdbTitle, nfo_metadata,
    overlay,
};

/// The built-in provider, as ids name it.
pub const TMDB: &str = "tmdb";

/// The providers whose ids say which entry a title is, in the order in which they count within
/// one source.
const PROVIDERS: [&str; 3] = [TMDB, "imdb", "tvdb"];

/// How long a person's request may take in all: waiting for the title's turn, reading the
/// files beside it and asking the provider.
pub(crate) const REQUEST_LIMIT: Duration = Duration::from_secs(15);

/// How long a search waits for the NFO file beside the title.
const NFO_LIMIT: Duration = Duration::from_secs(5);

const MAX_CANDIDATES: usize = 20;

/// The size of the posters in search results.
const POSTER_SIZE: &str = "w185";

/// Why a search, a pick or taking one back didn't work. Nothing was changed.
#[derive(Debug, thiserror::Error)]
pub enum MatchError {
    #[error("only movies and series are matched")]
    NotATitle,
    /// Deleted, or missing from disk.
    #[error("the title is gone")]
    Gone,
    #[error("the built-in provider is turned off")]
    Off,
    #[error("the provider has no such entry")]
    NoSuchEntry,
    #[error("the provider refuses the API key")]
    KeyRefused,
    /// Unreachable, limiting requests or failing.
    #[error("the provider doesn't answer")]
    Unavailable,
    /// The title is being refreshed, or the files beside it can't be read, for too long.
    #[error("the title is busy")]
    Busy,
    #[error(transparent)]
    Db(#[from] DbError),
}

impl From<TmdbError> for MatchError {
    fn from(e: TmdbError) -> Self {
        tracing::warn!("a lookup someone asked for failed: {e}");
        match e {
            TmdbError::Unauthorized => Self::KeyRefused,
            TmdbError::Http(_) | TmdbError::Status(_) => Self::Unavailable,
        }
    }
}

/// What a search for a title's entry found.
#[derive(Debug, Clone, PartialEq)]
pub struct Candidates {
    /// What was searched for.
    pub query: String,
    pub year: Option<i32>,
    /// In the provider's order.
    pub found: Vec<Candidate>,
    /// The title an NFO file without ids gives, which stays whatever is picked.
    pub nfo_title: Option<String>,
}

/// An entry someone can pick.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Candidate {
    pub provider: &'static str,
    pub id: String,
    pub title: String,
    /// When it differs from the title.
    pub original_title: Option<String>,
    pub year: Option<i32>,
    pub overview: Option<String>,
    pub poster_url: Option<String>,
    /// The title shows this entry.
    pub current: bool,
}

/// An entry as a search result or its details describe it.
pub(crate) struct Listed {
    pub id: i64,
    pub title: Option<String>,
    pub original_title: Option<String>,
    pub year: Option<i32>,
    pub overview: Option<String>,
    pub poster: Option<String>,
}

/// What can say which entry a title is.
struct Sources<'a> {
    /// The picked entry's id.
    pick: Option<Ids>,
    nfo: Ids,
    /// The ids in the folder or file name.
    name: &'a Ids,
    /// The entry the title shows; `None` when that one doesn't count.
    shown: Option<&'a Match>,
    /// What a search looks for.
    title: String,
    year: Option<i32>,
}

/// What the sources came to.
struct Outcome {
    /// The source that decided; `None` when none did.
    source: Option<MatchSource>,
    /// The entry's ids, or those of the source when the provider wasn't asked or doesn't know
    /// them.
    ids: Ids,
    entry: Option<Found>,
}

/// A title whose turn a request holds, and what is stored about it and beside it.
struct Claim {
    _turn: TitleGuard,
    item: Item,
    stored: Match,
    local: LocalFiles,
    deadline: Instant,
}

impl MetadataService {
    /// Bounds a person's requests to this instead of [`REQUEST_LIMIT`].
    pub fn with_request_limit(mut self, limit: Duration) -> Self {
        self.request_limit = limit;
        self
    }

    // ---- by hand --------------------------------------------------------------------------

    /// Searches the provider for the entry a title really is: by `query`, a text (with `year`,
    /// when there are entries of that year) or an id as a folder name carries it. Without a
    /// query the search starts from the name on disk.
    pub async fn candidates(
        &self,
        item: &Item,
        query: Option<&str>,
        year: Option<i32>,
    ) -> Result<Candidates, MatchError> {
        match item.kind {
            ItemKind::Movie => self.candidates_as::<Movie>(item, query, year).await,
            ItemKind::Series => self.candidates_as::<Series>(item, query, year).await,
            ItemKind::Season | ItemKind::Episode => Err(MatchError::NotATitle),
        }
    }

    async fn candidates_as<K: TmdbTitle>(
        &self,
        item: &Item,
        query: Option<&str>,
        year: Option<i32>,
    ) -> Result<Candidates, MatchError> {
        let tmdb = self.tmdb.as_ref().ok_or(MatchError::Off)?;
        let deadline = Instant::now() + self.request_limit;
        let stored = matches::get(&self.db, item.id)
            .await?
            .ok_or(MatchError::Gone)?;
        let query = query.map(str::trim).filter(|q| !q.is_empty());
        let typed: Ids = query
            .map(naming::typed_ids)
            .unwrap_or_default()
            .iter()
            .map(|(provider, id)| (provider.to_owned(), id.to_owned()))
            .collect();
        let (text, year) = match query {
            Some(text) if typed.is_empty() => (text, year),
            Some(id) => (id, None),
            None => (stored.scan_title.as_str(), stored.scan_year),
        };
        let ask = async {
            if typed.is_empty() {
                let hits = search::<K>(tmdb, text, year).await?;
                return Ok(hits.into_iter().map(K::listed).collect());
            }
            let Some(id) = entry_id::<K>(tmdb, &typed, None).await? else {
                return Ok(vec![]);
            };
            let found = details::<K>(tmdb, id).await?;
            Ok(found.map(|f| f.listed(id)).into_iter().collect())
        };
        let nfo_limit = NFO_LIMIT.min(self.request_limit);
        let (listed, local) = tokio::join!(
            within::<Vec<Listed>>(deadline, ask),
            timeout(nfo_limit, self.local_files(item)),
        );
        let shown = stored.ids.get(TMDB);
        Ok(Candidates {
            query: text.to_owned(),
            year,
            found: listed?
                .into_iter()
                .take(MAX_CANDIDATES)
                .map(|entry| candidate(tmdb, entry, shown))
                .collect(),
            nfo_title: match local {
                Ok(Ok(local)) if nfo_ids(&local.nfo).is_empty() => local.nfo.title,
                Ok(Ok(_)) => None,
                Ok(Err(e)) => {
                    tracing::warn!(item_id = item.id, "cannot read the files beside it: {e}");
                    None
                }
                Err(_) => {
                    tracing::warn!(item_id = item.id, "the files beside it can't be read");
                    None
                }
            },
        })
    }

    /// Matches a title with the entry someone picked and keeps the pick. Returns the items to
    /// refresh, for what follows its texts: artwork, plugin details, seasons and episodes. None
    /// when the title shows that entry already.
    pub async fn pick(&self, item_id: i64, entry: i64) -> Result<Vec<i64>, MatchError> {
        let tmdb = self.tmdb.as_ref().ok_or(MatchError::Off)?;
        let claim = self.claim(item_id).await?;
        match claim.item.kind {
            ItemKind::Movie => self.pick_as::<Movie>(tmdb, claim, entry).await,
            ItemKind::Series => self.pick_as::<Series>(tmdb, claim, entry).await,
            ItemKind::Season | ItemKind::Episode => Err(MatchError::NotATitle),
        }
    }

    async fn pick_as<K: TmdbTitle>(
        &self,
        tmdb: &TmdbClient,
        claim: Claim,
        entry: i64,
    ) -> Result<Vec<i64>, MatchError> {
        let value = entry.to_string();
        let picked = NewMatch {
            pick: PickChange::Set {
                provider: TMDB,
                value: &value,
            },
            source: Some(MatchSource::Hand),
            ids: &Ids::new(),
            another: false,
            metadata: None,
        };
        let shown = &claim.stored.ids;
        let named = nfo_ids(&claim.local.nfo);
        // Only then does the title surely show what the id stands for: with the provider off,
        // the ids of an NFO file and of a name are stored without an entry.
        let shows_an_entry = matches!(
            claim.stored.source,
            Some(MatchSource::Hand | MatchSource::Search)
        );
        if shows_an_entry && shown.get(TMDB) == Some(&value) && !names_another(&named, shown) {
            return self.store_request(claim.item.id, &picked).await;
        }
        let found = within(claim.deadline, details::<K>(tmdb, entry))
            .await?
            .ok_or(MatchError::NoSuchEntry)?;
        let ids = found.all_ids(entry);
        let nfo = nfo_beside_pick(claim.item.id, claim.local.nfo, &ids);
        let new = NewMatch {
            ids: &ids,
            another: true,
            metadata: Some(&overlay(found.metadata, nfo_metadata(&nfo))),
            ..picked
        };
        self.store_request(claim.item.id, &new).await
    }

    /// Takes a title's pick back: it is matched as if it had just been found, by its NFO file,
    /// its name and a search. Returns the items to refresh, like [`Self::pick`]. A title
    /// without a pick stays as it is.
    pub async fn take_back(&self, item_id: i64) -> Result<Vec<i64>, MatchError> {
        let picked = async || -> Result<bool, MatchError> {
            let stored = matches::get(&self.db, item_id).await?;
            Ok(stored.ok_or(MatchError::Gone)?.pick.is_some())
        };
        if !picked().await? {
            return Ok(vec![]);
        }
        let claim = self.claim(item_id).await?;
        if claim.stored.pick.is_none() {
            return Ok(vec![]);
        }
        match claim.item.kind {
            ItemKind::Movie => self.take_back_as::<Movie>(claim).await,
            ItemKind::Series => self.take_back_as::<Series>(claim).await,
            ItemKind::Season | ItemKind::Episode => Err(MatchError::NotATitle),
        }
    }

    async fn take_back_as<K: TmdbTitle>(&self, claim: Claim) -> Result<Vec<i64>, MatchError> {
        let ours = nfo_metadata(&claim.local.nfo);
        let sources = Sources {
            pick: None,
            nfo: nfo_ids(&claim.local.nfo),
            name: &claim.stored.name_ids,
            shown: None,
            title: ours.title.clone().unwrap_or(claim.stored.scan_title),
            year: ours.year.or(claim.stored.scan_year),
        };
        let outcome = within(claim.deadline, self.find::<K>(&sources)).await?;
        let theirs = outcome.entry.map(|e| e.metadata).unwrap_or_default();
        let new = NewMatch {
            pick: PickChange::Clear,
            source: outcome.source,
            ids: &outcome.ids,
            another: !same_entry(&claim.stored.ids, &outcome.ids),
            metadata: Some(&overlay(theirs, ours)),
        };
        self.store_request(claim.item.id, &new).await
    }

    /// Waits for a title's turn and reads what a request about its match needs.
    async fn claim(&self, item_id: i64) -> Result<Claim, MatchError> {
        let deadline = Instant::now() + self.request_limit;
        let turn = timeout_at(deadline, self.locks.lock(item_id))
            .await
            .map_err(|_| MatchError::Busy)?;
        let item = items::get(&self.db, item_id)
            .await?
            .filter(|i| i.missing_since.is_none())
            .ok_or(MatchError::Gone)?;
        let stored = matches::get(&self.db, item_id)
            .await?
            .ok_or(MatchError::Gone)?;
        let local = match timeout_at(deadline, self.local_files(&item)).await {
            Ok(Ok(local)) => local,
            Ok(Err(MetadataError::Db(e))) => return Err(e.into()),
            Ok(Err(e)) => {
                tracing::warn!(item_id, "cannot read the files beside it: {e}");
                return Err(MatchError::Busy);
            }
            Err(_) => return Err(MatchError::Busy),
        };
        Ok(Claim {
            _turn: turn,
            item,
            stored,
            local,
            deadline,
        })
    }

    /// Stores what a request made of a title's match, and says so. Returns what to refresh.
    async fn store_request(
        &self,
        item_id: i64,
        new: &NewMatch<'_>,
    ) -> Result<Vec<i64>, MatchError> {
        let stored = matches::set(&self.db, item_id, new)
            .await?
            .ok_or(MatchError::Gone)?;
        self.remove_artwork(stored.artwork).await;
        self.bus.publish(Event::ItemUpdated { item_id });
        if new.metadata.is_none() {
            return Ok(vec![]);
        }
        let mut refresh = vec![item_id];
        refresh.extend(stored.below);
        Ok(refresh)
    }

    // ---- in a refresh ---------------------------------------------------------------------

    /// Refreshes a movie or a series: finds its entry, stores its texts with the NFO file's
    /// over them, and then its artwork and what the plugins add. Returns the seasons and
    /// episodes that have to be refreshed too, because it is another entry than before.
    pub(crate) async fn title<K: TmdbTitle>(
        &self,
        item: &Item,
        local: LocalFiles,
    ) -> Result<Vec<i64>, MetadataError> {
        let Some(stored) = matches::get(&self.db, item.id).await? else {
            return Ok(vec![]);
        };
        let pick = stored
            .pick
            .clone()
            .map(|(provider, id)| Ids::from([(provider, id)]));
        let picked = pick.is_some();
        let sources = Sources {
            pick,
            nfo: nfo_ids(&local.nfo),
            name: &stored.name_ids,
            shown: Some(&stored),
            title: local
                .nfo
                .title
                .clone()
                .unwrap_or_else(|| stored.scan_title.clone()),
            year: nfo_metadata(&local.nfo).year.or(stored.scan_year),
        };
        let outcome = self.find::<K>(&sources).await?;
        if outcome.entry.is_none() && self.tmdb.is_some() {
            if picked {
                tracing::warn!(item_id = item.id, "TMDB no longer has the picked entry");
            } else {
                let (title, year) = (&sources.title, sources.year);
                tracing::info!(item_id = item.id, %title, ?year, "no TMDB match");
            }
        }
        let (outcome, another) = settle(&stored, outcome, self.tmdb.is_some());
        let nfo = if picked {
            nfo_beside_pick(item.id, local.nfo, &outcome.ids)
        } else {
            local.nfo
        };
        let (theirs, artwork) = match (outcome.entry, &self.tmdb) {
            (Some(found), Some(tmdb)) => {
                let artwork = found.artwork(tmdb);
                (found.metadata, artwork)
            }
            _ => Default::default(),
        };
        let texts = overlay(theirs, nfo_metadata(&nfo));
        let new = NewMatch {
            pick: PickChange::Keep,
            source: outcome.source,
            ids: &outcome.ids,
            another,
            metadata: Some(&texts),
        };
        let Some(changed) = matches::set(&self.db, item.id, &new).await? else {
            return Ok(vec![]);
        };
        self.remove_artwork(changed.artwork).await;
        // Its title may be the one on disk again.
        if let Some(item) = items::get(&self.db, item.id).await? {
            self.save(&item, local.images, artwork, texts).await?;
        }
        Ok(changed.below)
    }

    /// The entry the first source that says anything names. The provider is asked as little as
    /// possible: once for a title whose sources say nothing new.
    ///
    /// An id the provider has no entry for ends it, like a pick whose entry is gone: it is "no
    /// match", not a failure. An IMDb or TheTVDB id it can't place is passed over, and kept
    /// beside the ids of the entry that is found: a plugin may know it.
    async fn find<K: TmdbTitle>(&self, sources: &Sources<'_>) -> Result<Outcome, TmdbError> {
        let says = [
            (Some(MatchSource::Hand), sources.pick.as_ref()),
            (Some(MatchSource::Nfo), Some(&sources.nfo)),
            (Some(MatchSource::Name), Some(sources.name)),
            (
                sources.shown.and_then(|s| s.source),
                sources.shown.map(|s| &s.ids),
            ),
        ];
        let mut first: Option<Outcome> = None;
        let mut unplaced = Ids::new();
        for (source, ids) in says {
            let Some(ids) = ids.filter(|ids| PROVIDERS.iter().any(|p| ids.contains_key(*p))) else {
                continue;
            };
            let unanswered = Outcome {
                source,
                ids: ids.clone(),
                entry: None,
            };
            let Some(tmdb) = &self.tmdb else {
                return Ok(unanswered);
            };
            // The ids this very source gave the title belong to the entry it shows. Any other
            // may be there only because it couldn't be placed.
            let shown = sources.shown.filter(|s| s.source == source);
            match entry_id::<K>(tmdb, ids, shown.map(|s| &s.ids)).await? {
                Some(id) => {
                    let Some(found) = details::<K>(tmdb, id).await? else {
                        return Ok(unanswered);
                    };
                    unplaced.extend(ids.clone());
                    unplaced.extend(found.all_ids(id));
                    return Ok(Outcome {
                        source: source.or(Some(MatchSource::Search)),
                        ids: unplaced,
                        entry: Some(found),
                    });
                }
                None if source == Some(MatchSource::Hand) => return Ok(unanswered),
                None => {
                    let known = std::mem::replace(&mut unplaced, ids.clone());
                    unplaced.extend(known);
                    first = first.or(Some(unanswered));
                }
            }
        }
        if let Some(tmdb) = &self.tmdb {
            let hits = search::<K>(tmdb, &sources.title, sources.year).await?;
            let best = tmdb::best_match(&hits, &sources.title, sources.year, K::hit_fields);
            if let Some(id) = best.map(K::hit_id)
                && let Some(found) = details::<K>(tmdb, id).await?
            {
                unplaced.extend(found.all_ids(id));
                return Ok(Outcome {
                    source: Some(MatchSource::Search),
                    ids: unplaced,
                    entry: Some(found),
                });
            }
        }
        Ok(first.unwrap_or(Outcome {
            source: None,
            ids: Ids::new(),
            entry: None,
        }))
    }
}

/// What a refresh makes of a title: the source and all the ids it has from then on, and
/// whether that is another entry than the one it shows.
///
/// Ids the provider has no entry for never replace an entry the title has. With the provider
/// off nothing better can be known, so there the ids count alone.
fn settle(stored: &Match, outcome: Outcome, provider_on: bool) -> (Outcome, bool) {
    let another = match &outcome.entry {
        Some(_) => !same_entry(&stored.ids, &outcome.ids),
        None => contradict(&stored.ids, &outcome.ids),
    };
    if another && (outcome.entry.is_some() || !provider_on) {
        return (outcome, true);
    }
    let says_nothing = another || outcome.ids.is_empty();
    let mut ids = stored.ids.clone();
    if !says_nothing {
        ids.extend(outcome.ids);
    }
    let kept = Outcome {
        source: if says_nothing {
            stored.source
        } else {
            outcome.source
        },
        ids,
        entry: outcome.entry,
    };
    (kept, false)
}

/// Whether ids are known to belong to one entry. TMDB's decide when both have one: an entry's
/// ids elsewhere can change.
fn same_entry(a: &Ids, b: &Ids) -> bool {
    if let (Some(a), Some(b)) = (a.get(TMDB), b.get(TMDB)) {
        return a == b;
    }
    let mut both = in_both(a, b).peekable();
    both.peek().is_some() && both.all(|(a, b)| a.eq_ignore_ascii_case(b))
}

/// Whether ids are known to belong to different entries.
fn contradict(a: &Ids, b: &Ids) -> bool {
    in_both(a, b).next().is_some() && !same_entry(a, b)
}

/// The ids two sets have for the same provider.
fn in_both<'a>(a: &'a Ids, b: &'a Ids) -> impl Iterator<Item = (&'a String, &'a String)> {
    PROVIDERS
        .iter()
        .filter_map(|provider| Some((a.get(*provider)?, b.get(*provider)?)))
}

/// Whether an NFO file with these ids describes another entry than the one that was picked:
/// one of them isn't the entry's, or the entry has none to compare them with.
fn names_another(nfo: &Ids, picked: &Ids) -> bool {
    let mut both = in_both(nfo, picked).peekable();
    !nfo.is_empty()
        && (both.peek().is_none() || both.any(|(nfo, picked)| !nfo.eq_ignore_ascii_case(picked)))
}

/// The NFO file as far as it counts for a picked title: nothing of one that describes another
/// entry than the pick does.
fn nfo_beside_pick(item_id: i64, nfo: Nfo, picked: &Ids) -> Nfo {
    if names_another(&nfo_ids(&nfo), picked) {
        tracing::debug!(
            item_id,
            "the NFO file is about another entry than the picked one; left out"
        );
        return Nfo::default();
    }
    nfo
}

/// The ids in an NFO file.
pub(crate) fn nfo_ids(nfo: &Nfo) -> Ids {
    [
        (TMDB, &nfo.tmdb_id),
        ("imdb", &nfo.imdb_id),
        ("tvdb", &nfo.tvdb_id),
    ]
    .into_iter()
    .filter_map(|(provider, id)| Some((provider.to_owned(), id.clone()?)))
    .collect()
}

/// The TMDB id of the entry with these ids: the TMDB id itself, or else the one TMDB has for
/// an IMDb id or, for a series, a TheTVDB id. `shown` is the entry the title shows: an id
/// that one has doesn't have to be looked up.
async fn entry_id<K: TmdbTitle>(
    tmdb: &TmdbClient,
    ids: &Ids,
    shown: Option<&Ids>,
) -> Result<Option<i64>, TmdbError> {
    let tmdb_id = |ids: &Ids| ids.get(TMDB).and_then(|id| id.parse().ok());
    if let Some(id) = tmdb_id(ids) {
        return Ok(Some(id));
    }
    for (provider, source) in K::FOUND_BY {
        let Some(id) = ids.get(*provider) else {
            continue;
        };
        if let Some(shown) = shown.filter(|shown| shown.get(*provider) == Some(id))
            && let Some(id) = tmdb_id(shown)
        {
            return Ok(Some(id));
        }
        // It becomes part of the address.
        if !id.chars().all(|c| c.is_ascii_alphanumeric()) {
            continue;
        }
        match tmdb.find(id, source).await {
            Ok(found) => {
                if let Some(id) = K::first_found(&found) {
                    return Ok(Some(id));
                }
            }
            Err(TmdbError::Status(404)) => {}
            Err(e) => return Err(e),
        }
    }
    Ok(None)
}

/// An entry's details; `None` when TMDB has no such entry.
async fn details<K: TmdbTitle>(tmdb: &TmdbClient, id: i64) -> Result<Option<Found>, TmdbError> {
    match K::details(tmdb, id).await {
        Ok(details) => Ok(Some(K::read(details, tmdb.country()))),
        Err(TmdbError::Status(404)) => Ok(None),
        Err(e) => Err(e),
    }
}

/// Entries by title: those of `year`, or when there are none, those of any year.
async fn search<K: TmdbTitle>(
    tmdb: &TmdbClient,
    title: &str,
    year: Option<i32>,
) -> Result<Vec<K::Hit>, TmdbError> {
    let hits = K::search(tmdb, title, year).await?;
    if hits.is_empty() && year.is_some() {
        return K::search(tmdb, title, None).await;
    }
    Ok(hits)
}

/// Asks the provider for a person who is waiting.
async fn within<T>(
    deadline: Instant,
    ask: impl Future<Output = Result<T, TmdbError>>,
) -> Result<T, MatchError> {
    match timeout_at(deadline, ask).await {
        Ok(answer) => Ok(answer?),
        Err(_) => {
            tracing::warn!("TMDB took too long to answer a lookup someone asked for");
            Err(MatchError::Unavailable)
        }
    }
}

fn candidate(tmdb: &TmdbClient, entry: Listed, shown: Option<&String>) -> Candidate {
    let text = |s: Option<String>| s.filter(|s| !s.trim().is_empty());
    let original_title = text(entry.original_title);
    let title = text(entry.title)
        .or_else(|| original_title.clone())
        .unwrap_or_default();
    let id = entry.id.to_string();
    Candidate {
        provider: TMDB,
        current: shown == Some(&id),
        id,
        original_title: original_title.filter(|o| *o != title),
        title,
        year: entry.year,
        overview: text(entry.overview),
        poster_url: entry
            .poster
            .filter(|path| path.starts_with('/'))
            .map(|path| tmdb.image_url(&path, POSTER_SIZE)),
    }
}

#[cfg(test)]
mod tests;
