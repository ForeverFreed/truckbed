//! What a library view asks for (its sort, filter chips, filter builder rules and genre section)
//! and the SQL that compiles to: conditions and an order on the columns of an item summary.

use sqlx::{QueryBuilder, Sqlite};

use crate::items::{like_escape, search_title};
use crate::now_ms;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SortBy {
    #[default]
    Title,
    DateAdded,
    /// The premiere date; a title with only a year counts as that year's 1 January.
    ReleaseDate,
    Rating,
    Runtime,
    Size,
    /// The picture size: the resolution class (as the filter chips and badges count it), then
    /// the width, then the height, of the largest video among the title's files (a series:
    /// among its episodes'). Ascending puts the smallest first.
    Resolution,
}

/// Which titles of a library view a genre section shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GenreSection {
    /// Titles with this genre, compared case-insensitively (ASCII letters, as SQLite's
    /// `NOCASE` does).
    Named(String),
    /// Titles without any genre.
    Without,
}

/// Resolution classes for filtering. Width counts too, so a 1920×800 scope film is 1080p.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Resolution {
    Sd,
    Hd,
    FullHd,
    Uhd,
}

impl Resolution {
    /// SQL condition on `q.video_width`/`q.video_height` (the summary columns).
    fn condition(self) -> &'static str {
        match self {
            Resolution::Uhd => "(q.video_width >= 3200 OR q.video_height >= 2000)",
            Resolution::FullHd => {
                "((q.video_width >= 1800 OR q.video_height >= 1000) AND NOT (q.video_width >= 3200 OR q.video_height >= 2000))"
            }
            Resolution::Hd => {
                "((q.video_width >= 1200 OR q.video_height >= 700) AND NOT (q.video_width >= 1800 OR q.video_height >= 1000))"
            }
            Resolution::Sd => {
                "(q.video_height IS NOT NULL AND q.video_width < 1200 AND q.video_height < 700)"
            }
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct ListQuery {
    pub sort: SortBy,
    pub descending: bool,
    pub search: Option<String>,
    /// Watched (`true`) or not yet watched (`false`); series count as watched when every
    /// episode is.
    pub played: Option<bool>,
    /// Any of these classes.
    pub resolutions: Vec<Resolution>,
    /// Any of these video codecs (ffprobe names, e.g. `hevc`).
    pub video_codecs: Vec<String>,
    pub hdr: Option<bool>,
    pub added_within_days: Option<i64>,
    pub min_size: Option<i64>,
    pub max_size: Option<i64>,
    pub missing_metadata: Option<bool>,
    /// The "More filters" builder's rules (DESIGN.md §10), on top of the chips above.
    pub expr: Option<FilterExpr>,
    /// Only one genre section's titles (grouping by genre).
    pub genre: Option<GenreSection>,
    pub limit: i64,
    pub offset: i64,
}

/// Advanced filters (DESIGN.md §10): rules joined by AND or OR, groups nested inside groups.
#[derive(Debug, Clone, PartialEq)]
pub enum FilterExpr {
    /// Every part matches (an empty list matches everything).
    All(Vec<FilterExpr>),
    /// At least one part matches (an empty list matches everything too: no rule, no limit).
    Any(Vec<FilterExpr>),
    Rule(FilterRule),
}

/// Comparison of a number: equal, not equal, greater than, less than.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Cmp {
    Eq,
    Ne,
    Gt,
    Lt,
}

impl Cmp {
    fn sql(self) -> &'static str {
        match self {
            Cmp::Eq => " = ",
            Cmp::Ne => " != ",
            Cmp::Gt => " > ",
            Cmp::Lt => " < ",
        }
    }
}

/// One rule of the filter builder. `bool`s on text rules mean "doesn't" (negated); a negated
/// rule also matches items with no value at all (no codec, no year...).
#[derive(Debug, Clone, PartialEq)]
pub enum FilterRule {
    /// Title contains, without regard to case and accents.
    Title(String, bool),
    Year(Cmp, i64),
    Rating(Cmp, f64),
    RuntimeMinutes(Cmp, i64),
    Resolution(Resolution, bool),
    /// Video codec (ffprobe name).
    Codec(String, bool),
    Genre(String, bool),
    Hdr(bool),
    /// `Lt`: added less than N days ago; `Gt`: more than N days ago.
    AddedDays(Cmp, i64),
    SizeBytes(Cmp, i64),
    Played(bool),
    MissingMetadata(bool),
}

/// The time `days` days ago in epoch ms; negative counts as zero, and a huge count stops at the
/// smallest time instead of overflowing.
fn days_ago_ms(days: i64) -> i64 {
    now_ms().saturating_sub(days.max(0).saturating_mul(86_400_000))
}

/// Watched (`true`) or not, on the summary columns: a series is watched when every episode is.
pub(crate) fn played_condition(played: bool) -> &'static str {
    if played {
        "((q.kind IN ('series', 'season') AND q.child_count > 0 AND q.unplayed_count = 0)
          OR (q.kind NOT IN ('series', 'season') AND q.played = 1))"
    } else {
        "((q.kind IN ('series', 'season') AND (q.unplayed_count > 0 OR q.child_count = 0))
          OR (q.kind NOT IN ('series', 'season') AND q.played = 0))"
    }
}

impl FilterExpr {
    /// Pushes the expression as one parenthesized SQL condition on the summary columns.
    fn push(&self, qb: &mut QueryBuilder<Sqlite>) {
        match self {
            FilterExpr::All(parts) | FilterExpr::Any(parts) if parts.is_empty() => {
                qb.push("1 = 1");
            }
            FilterExpr::All(parts) | FilterExpr::Any(parts) => {
                let join = if matches!(self, FilterExpr::All(_)) {
                    " AND "
                } else {
                    " OR "
                };
                qb.push("(");
                for (i, p) in parts.iter().enumerate() {
                    if i > 0 {
                        qb.push(join);
                    }
                    p.push(qb);
                }
                qb.push(")");
            }
            FilterExpr::Rule(rule) => rule.push(qb),
        }
    }
}

impl FilterRule {
    fn push(&self, qb: &mut QueryBuilder<Sqlite>) {
        // A number column compared; `!=` also matches items without a value.
        fn number<'a, T>(qb: &mut QueryBuilder<Sqlite>, column: &str, cmp: Cmp, value: T)
        where
            T: 'a + Send + sqlx::Encode<'a, Sqlite> + sqlx::Type<Sqlite>,
        {
            if cmp == Cmp::Ne {
                qb.push(format!("({column} IS NULL OR {column} != "))
                    .push_bind(value)
                    .push(")");
            } else {
                qb.push(format!("({column}{}", cmp.sql()))
                    .push_bind(value)
                    .push(")");
            }
        }
        // A text column equal (or, negated, not equal or missing).
        fn text(qb: &mut QueryBuilder<Sqlite>, column: &str, value: &str, not: bool) {
            if not {
                qb.push(format!("({column} IS NULL OR {column} != "))
                    .push_bind(value.to_owned())
                    .push(")");
            } else {
                qb.push(format!("({column} = "))
                    .push_bind(value.to_owned())
                    .push(")");
            }
        }
        match self {
            FilterRule::Title(t, not) => {
                qb.push(if *not {
                    "(q.search_key NOT LIKE "
                } else {
                    "(q.search_key LIKE "
                })
                .push_bind(format!("%{}%", like_escape(&search_title(t))))
                .push(" ESCAPE '\\')");
            }
            FilterRule::Year(cmp, y) => number(qb, "q.year", *cmp, *y),
            FilterRule::Rating(cmp, r) => number(qb, "q.community_rating", *cmp, *r),
            FilterRule::RuntimeMinutes(cmp, m) => {
                number(qb, "q.runtime_ms", *cmp, m.saturating_mul(60_000))
            }
            FilterRule::Resolution(r, not) => {
                // Items without video have no class: they never match "is", always "is not".
                qb.push(format!(
                    "(COALESCE({}, 0) = {})",
                    r.condition(),
                    if *not { 0 } else { 1 }
                ));
            }
            FilterRule::Codec(c, not) => text(qb, "q.video_codec", c, *not),
            FilterRule::Genre(g, not) => {
                qb.push(if *not { "(NOT EXISTS" } else { "(EXISTS" })
                    .push(" (SELECT 1 FROM items gi, json_each(gi.genres) g WHERE gi.id = q.id AND g.value = ")
                    .push_bind(g.clone())
                    .push(" COLLATE NOCASE))");
            }
            FilterRule::Hdr(hdr) => {
                qb.push(if *hdr {
                    "(q.hdr IS NOT NULL)"
                } else {
                    "(q.hdr IS NULL)"
                });
            }
            FilterRule::AddedDays(cmp, days) => {
                let since = days_ago_ms(*days);
                // Less than N days ago = added after the cut-off.
                let cmp = match cmp {
                    Cmp::Lt => Cmp::Gt,
                    Cmp::Gt => Cmp::Lt,
                    other => *other,
                };
                number(qb, "q.created_at", cmp, since);
            }
            FilterRule::SizeBytes(cmp, bytes) => number(qb, "q.total_size", *cmp, *bytes),
            FilterRule::Played(played) => {
                qb.push(played_condition(*played));
            }
            FilterRule::MissingMetadata(missing) => {
                qb.push("(q.missing_metadata = ")
                    .push_bind(*missing)
                    .push(")");
            }
        }
    }
}

impl ListQuery {
    /// Appends ` AND ...` conditions on the summary columns (aliased `q`).
    pub(crate) fn push_filters(&self, qb: &mut QueryBuilder<Sqlite>) {
        if let Some(played) = self.played {
            qb.push(" AND ").push(played_condition(played));
        }
        if !self.resolutions.is_empty() {
            let any: Vec<&str> = self.resolutions.iter().map(|r| r.condition()).collect();
            qb.push(format!(" AND ({})", any.join(" OR ")));
        }
        if !self.video_codecs.is_empty() {
            qb.push(" AND q.video_codec IN (");
            let mut sep = qb.separated(", ");
            for c in &self.video_codecs {
                sep.push_bind(c.clone());
            }
            qb.push(")");
        }
        if let Some(hdr) = self.hdr {
            qb.push(if hdr {
                " AND q.hdr IS NOT NULL"
            } else {
                " AND q.hdr IS NULL"
            });
        }
        if let Some(days) = self.added_within_days {
            qb.push(" AND q.created_at >= ")
                .push_bind(days_ago_ms(days));
        }
        if let Some(min) = self.min_size {
            qb.push(" AND q.total_size >= ").push_bind(min);
        }
        if let Some(max) = self.max_size {
            qb.push(" AND q.total_size <= ").push_bind(max);
        }
        if let Some(missing) = self.missing_metadata {
            qb.push(" AND q.missing_metadata = ").push_bind(missing);
        }
        if let Some(expr) = &self.expr {
            qb.push(" AND ");
            expr.push(qb);
        }
    }

    /// `ORDER BY` for the sort; missing values sort last in either direction.
    pub(crate) fn order_by(&self) -> String {
        let dir = if self.descending { "DESC" } else { "ASC" };
        let order = match self.sort {
            SortBy::Title => format!("q.sort_key {dir}"),
            SortBy::DateAdded => format!("q.created_at {dir}"),
            SortBy::ReleaseDate => {
                let date = "COALESCE(NULLIF(q.premiere_date, ''),
                    CASE WHEN q.year IS NOT NULL THEN printf('%04d-01-01', q.year) END)";
                format!("{date} IS NULL, {date} {dir}")
            }
            SortBy::Rating => format!("q.community_rating IS NULL, q.community_rating {dir}"),
            SortBy::Runtime => format!("q.runtime_ms IS NULL, q.runtime_ms {dir}"),
            SortBy::Size => format!("q.total_size {dir}"),
            SortBy::Resolution => {
                // The class, 0 (SD) to 3 (4K), from the same thresholds as `Resolution`.
                let (w, h) = ("COALESCE(q.video_width, 0)", "COALESCE(q.video_height, 0)");
                let class = format!(
                    "(({w} >= 3200 OR {h} >= 2000) + ({w} >= 1800 OR {h} >= 1000)
                      + ({w} >= 1200 OR {h} >= 700))"
                );
                format!(
                    "COALESCE(q.video_width, q.video_height) IS NULL, {class} {dir}, {w} {dir}, {h} {dir}"
                )
            }
        };
        format!(" ORDER BY {order}, q.sort_key, q.id")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::items::{
        ItemMetadata, filter_options, genres, list_top_level, list_top_level_ids, set_metadata,
        summary, upsert_scanned,
    };
    use crate::test_support::{self, add_video, movie_with_video, scanned, titles};
    use truckbed_core::model::{BuiltinRole, ItemKind, LibraryKind};

    #[tokio::test]
    async fn library_filters_and_options() {
        let db = test_support::db().await;
        let user = test_support::user(&db, "u", BuiltinRole::Default).await;
        let lib = test_support::library(&db, LibraryKind::Movies).await;
        let scope = movie_with_video(&db, lib, "Scope", 4_000, (1920, 800, "h264", None)).await;
        let uhd =
            movie_with_video(&db, lib, "Uhd", 9_000, (3840, 2160, "hevc", Some("hdr10"))).await;
        let sd = movie_with_video(&db, lib, "Sd", 1_000, (720, 480, "mpeg4", None)).await;
        crate::user_data::set_played(&db, user, sd, true)
            .await
            .unwrap();

        let ids = |q: ListQuery| {
            let db = db.clone();
            async move {
                let (rows, total) = list_top_level(&db, lib, user, &ListQuery { limit: 50, ..q })
                    .await
                    .unwrap();
                assert_eq!(rows.len() as i64, total);
                rows.into_iter().map(|r| r.id).collect::<Vec<_>>()
            }
        };
        assert_eq!(
            ids(ListQuery {
                resolutions: vec![Resolution::FullHd],
                ..Default::default()
            })
            .await,
            vec![scope],
            "scope film is 1080p"
        );
        assert_eq!(
            ids(ListQuery {
                resolutions: vec![Resolution::Uhd, Resolution::Sd],
                ..Default::default()
            })
            .await,
            vec![sd, uhd]
        );
        assert_eq!(
            ids(ListQuery {
                video_codecs: vec!["hevc".into()],
                ..Default::default()
            })
            .await,
            vec![uhd]
        );
        assert_eq!(
            ids(ListQuery {
                hdr: Some(true),
                ..Default::default()
            })
            .await,
            vec![uhd]
        );
        assert_eq!(
            ids(ListQuery {
                played: Some(true),
                ..Default::default()
            })
            .await,
            vec![sd]
        );
        assert_eq!(
            ids(ListQuery {
                played: Some(false),
                ..Default::default()
            })
            .await,
            vec![scope, uhd]
        );
        assert_eq!(
            ids(ListQuery {
                min_size: Some(2_000),
                max_size: Some(5_000),
                ..Default::default()
            })
            .await,
            vec![scope]
        );
        assert_eq!(
            ids(ListQuery {
                missing_metadata: Some(true),
                ..Default::default()
            })
            .await
            .len(),
            3
        );
        assert_eq!(
            ids(ListQuery {
                added_within_days: Some(1),
                ..Default::default()
            })
            .await
            .len(),
            3
        );
        assert_eq!(
            ids(ListQuery {
                sort: SortBy::Size,
                descending: true,
                ..Default::default()
            })
            .await,
            vec![uhd, scope, sd]
        );

        // The "More filters" builder: AND/OR groups of rules, on top of the chips.
        set_metadata(
            &db,
            scope,
            &ItemMetadata {
                year: Some(1999),
                community_rating: Some(8.1),
                genres: Some(vec!["Drama".into(), "Sci-Fi".into()]),
                ..Default::default()
            },
        )
        .await
        .unwrap();
        set_metadata(
            &db,
            uhd,
            &ItemMetadata {
                year: Some(2021),
                genres: Some(vec!["Sci-Fi".into()]),
                ..Default::default()
            },
        )
        .await
        .unwrap();
        let expr = |e: FilterExpr| ListQuery {
            expr: Some(e),
            ..Default::default()
        };
        use FilterRule as R;
        let rule = FilterExpr::Rule;
        assert_eq!(
            ids(expr(rule(R::Genre("sci-fi".into(), false)))).await,
            vec![scope, uhd],
            "genre matches case-insensitively"
        );
        assert_eq!(
            ids(expr(rule(R::Genre("Drama".into(), true)))).await,
            vec![sd, uhd]
        );
        assert_eq!(
            ids(expr(FilterExpr::All(vec![
                rule(R::Genre("Sci-Fi".into(), false)),
                rule(R::Year(Cmp::Lt, 2000)),
            ])))
            .await,
            vec![scope]
        );
        assert_eq!(
            ids(expr(FilterExpr::Any(vec![
                rule(R::Resolution(Resolution::Sd, false)),
                FilterExpr::All(vec![
                    rule(R::Codec("hevc".into(), false)),
                    rule(R::Hdr(true))
                ]),
            ])))
            .await,
            vec![sd, uhd]
        );
        assert_eq!(
            ids(expr(rule(R::Year(Cmp::Ne, 1999)))).await,
            vec![sd, uhd],
            "not equal also matches items without a year"
        );
        assert_eq!(
            ids(expr(rule(R::Resolution(Resolution::Uhd, true)))).await,
            vec![scope, sd]
        );
        assert_eq!(ids(expr(rule(R::Rating(Cmp::Gt, 8.0)))).await, vec![scope]);
        assert_eq!(
            ids(expr(rule(R::Title("c%pe".into(), false)))).await,
            Vec::<i64>::new(),
            "LIKE wildcards in a title rule are literal"
        );
        assert_eq!(
            ids(expr(rule(R::Title("cop".into(), false)))).await,
            vec![scope]
        );
        assert_eq!(
            ids(expr(FilterExpr::All(vec![
                rule(R::Played(false)),
                rule(R::SizeBytes(Cmp::Gt, 5_000)),
                rule(R::AddedDays(Cmp::Lt, 1)),
            ])))
            .await,
            vec![uhd]
        );
        assert_eq!(
            ids(expr(rule(R::AddedDays(Cmp::Gt, 1)))).await,
            Vec::<i64>::new(),
            "nothing was added more than a day ago"
        );
        assert_eq!(ids(expr(FilterExpr::Any(vec![]))).await.len(), 3);
        // Huge client values saturate instead of overflowing.
        assert_eq!(
            ids(expr(rule(R::AddedDays(Cmp::Lt, i64::MAX)))).await.len(),
            3,
            "everything was added less than i64::MAX days ago"
        );
        assert_eq!(
            ids(expr(rule(R::RuntimeMinutes(Cmp::Lt, i64::MAX))))
                .await
                .len(),
            3,
            "every runtime is shorter than i64::MAX minutes"
        );
        assert_eq!(
            ids(ListQuery {
                added_within_days: Some(i64::MAX),
                ..Default::default()
            })
            .await
            .len(),
            3
        );
        // Ids of every match, in the view's order (select all).
        let all = list_top_level_ids(
            &db,
            lib,
            user,
            &ListQuery {
                sort: SortBy::Size,
                descending: true,
                limit: 1,
                ..Default::default()
            },
        )
        .await
        .unwrap();
        assert_eq!(all, vec![uhd, scope, sd]);
        assert_eq!(genres(&db, lib).await.unwrap(), ["Drama", "Sci-Fi"]);

        let summary = summary(&db, uhd, user).await.unwrap().unwrap();
        assert_eq!(
            (summary.video_width, summary.video_height),
            (Some(3840), Some(2160))
        );
        assert_eq!(summary.hdr.as_deref(), Some("hdr10"));
        assert_eq!(summary.total_size, 9_000);

        let (codecs, classes, hdr) = filter_options(&db, lib).await.unwrap();
        assert_eq!(codecs, vec!["h264", "hevc", "mpeg4"]);
        assert_eq!(
            classes,
            vec![Resolution::Sd, Resolution::FullHd, Resolution::Uhd]
        );
        assert!(hdr);
    }

    #[tokio::test]
    async fn sort_by_resolution_takes_the_best_file_and_puts_titles_without_one_last() {
        let db = test_support::db().await;
        let user = test_support::user(&db, "u", BuiltinRole::Default).await;
        let lib = test_support::library(&db, LibraryKind::Movies).await;
        for (title, size) in [
            ("Scope", (1920, 800)),
            ("Wide", (1920, 1080)),
            ("Hd", (1280, 720)),
            ("Uhd", (3840, 2160)),
            // 1080p by its height, narrower than the scope film.
            ("Old", (1440, 1080)),
        ] {
            movie_with_video(&db, lib, title, 1_000, (size.0, size.1, "h264", None)).await;
        }
        // Two versions: the better one counts.
        let versions =
            movie_with_video(&db, lib, "Versions", 1_000, (1280, 720, "h264", None)).await;
        add_video(&db, versions, "/m/Versions 1080p.mkv", (1920, 1080)).await;
        upsert_scanned(
            &db,
            &scanned(lib, ItemKind::Movie, "movie:missing", "Missing"),
        )
        .await
        .unwrap();
        let sorted = |descending| ListQuery {
            sort: SortBy::Resolution,
            descending,
            ..Default::default()
        };
        assert_eq!(
            titles(&db, lib, user, sorted(false)).await,
            ["Hd", "Old", "Scope", "Versions", "Wide", "Uhd", "Missing"],
            "class, then width, then height; equal sizes by title; no file last"
        );
        assert_eq!(
            titles(&db, lib, user, sorted(true)).await,
            ["Uhd", "Versions", "Wide", "Scope", "Old", "Hd", "Missing"],
            "a title without a file is last in both directions"
        );

        // A series sorts by its largest episode.
        let shows = test_support::library(&db, LibraryKind::Shows).await;
        let episode_of = |series: &str, n: i32| {
            let db = db.clone();
            let series = series.to_owned();
            async move {
                let (s, _) = upsert_scanned(
                    &db,
                    &scanned(
                        shows,
                        ItemKind::Series,
                        &format!("series:{series}"),
                        &series,
                    ),
                )
                .await
                .unwrap();
                let identity = format!("season:{series}");
                let mut season = scanned(shows, ItemKind::Season, &identity, "Season 1");
                season.parent_id = Some(s);
                let (season, _) = upsert_scanned(&db, &season).await.unwrap();
                let identity = format!("episode:{series}:{n}");
                let mut ep = scanned(shows, ItemKind::Episode, &identity, "Ep");
                ep.parent_id = Some(season);
                ep.index_number = Some(n);
                upsert_scanned(&db, &ep).await.unwrap().0
            }
        };
        let a1 = episode_of("A", 1).await;
        let a2 = episode_of("A", 2).await;
        let b1 = episode_of("B", 1).await;
        episode_of("C", 1).await;
        add_video(&db, a1, "/tv/a1.mkv", (1280, 720)).await;
        add_video(&db, a2, "/tv/a2.mkv", (3840, 1600)).await;
        add_video(&db, b1, "/tv/b1.mkv", (1920, 1080)).await;
        let sorted = |descending| ListQuery {
            sort: SortBy::Resolution,
            descending,
            ..Default::default()
        };
        assert_eq!(
            titles(&db, shows, user, sorted(true)).await,
            ["A", "B", "C"]
        );
        assert_eq!(
            titles(&db, shows, user, sorted(false)).await,
            ["B", "A", "C"]
        );
    }

    #[tokio::test]
    async fn sort_by_release_date_counts_a_bare_year_as_its_first_of_january() {
        let db = test_support::db().await;
        let user = test_support::user(&db, "u", BuiltinRole::Default).await;
        let lib = test_support::library(&db, LibraryKind::Movies).await;
        for (title, year, date) in [
            ("Dated", Some(1999), Some("1999-05-01")),
            ("Year only", Some(1999), None),
            ("Later", Some(2001), Some("2001-01-01")),
            ("Nothing", None, None),
            ("Early", Some(1999), Some("1999-01-01")),
        ] {
            let identity = format!("movie:{title}");
            let (id, _) = upsert_scanned(&db, &scanned(lib, ItemKind::Movie, &identity, title))
                .await
                .unwrap();
            set_metadata(
                &db,
                id,
                &ItemMetadata {
                    year,
                    premiere_date: date.map(Into::into),
                    ..Default::default()
                },
            )
            .await
            .unwrap();
        }
        let sorted = |descending| ListQuery {
            sort: SortBy::ReleaseDate,
            descending,
            ..Default::default()
        };
        assert_eq!(
            titles(&db, lib, user, sorted(false)).await,
            ["Early", "Year only", "Dated", "Later", "Nothing"],
            "the same day sorts by title; no date and no year last"
        );
        assert_eq!(
            titles(&db, lib, user, sorted(true)).await,
            ["Later", "Dated", "Early", "Year only", "Nothing"]
        );
    }
}
