//! Finding local artwork and NFO files next to media.
//!
//! Every function here reads folders synchronously: call them from a blocking thread
//! (`tokio::task::spawn_blocking`), as the metadata service does.

use std::path::{Path, PathBuf};

use truckbed_core::model::ImageKind;

pub const IMAGE_EXTENSIONS: &[&str] = &["jpg", "jpeg", "png", "webp"];

/// First existing `<dir>/<name>.<ext>` for the given base names (case-insensitive).
pub fn find_image(dir: &Path, names: &[String]) -> Option<PathBuf> {
    let entries: Vec<PathBuf> = std::fs::read_dir(dir)
        .ok()?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .collect();
    for name in names {
        for path in &entries {
            let stem = path
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or_default();
            let ext = path
                .extension()
                .and_then(|e| e.to_str())
                .unwrap_or_default();
            if stem.eq_ignore_ascii_case(name)
                && IMAGE_EXTENSIONS.iter().any(|x| x.eq_ignore_ascii_case(ext))
                && path.is_file()
            {
                return Some(path.clone());
            }
        }
    }
    None
}

fn names(list: &[&str]) -> Vec<String> {
    list.iter().map(|s| (*s).to_owned()).collect()
}

fn with_stem(stem: &str, suffixes: &[&str]) -> Vec<String> {
    suffixes.iter().map(|s| format!("{stem}{s}")).collect()
}

/// Artwork for a movie, a series or an episode. `own_folder` is true when the folder holds
/// just this item, so generic names like `poster.jpg` belong to it.
pub fn item_images(
    dir: &Path,
    stem: Option<&str>,
    own_folder: bool,
    episode: bool,
) -> Vec<(ImageKind, PathBuf)> {
    let mut found = Vec::new();
    let mut candidates: Vec<(ImageKind, Vec<String>)> = Vec::new();
    if episode {
        if let Some(stem) = stem {
            candidates.push((ImageKind::Thumb, {
                let mut n = with_stem(stem, &["-thumb", ""]);
                n.push(format!("{stem}-screenshot"));
                n
            }));
        }
    } else {
        let mut poster = Vec::new();
        let mut backdrop = Vec::new();
        let mut logo = Vec::new();
        let mut thumb = Vec::new();
        if let Some(stem) = stem {
            poster.extend(with_stem(stem, &["-poster", ""]));
            backdrop.extend(with_stem(stem, &["-fanart", "-backdrop"]));
            logo.extend(with_stem(stem, &["-logo", "-clearlogo"]));
            thumb.extend(with_stem(stem, &["-landscape", "-thumb"]));
        }
        if own_folder {
            poster.extend(names(&["poster", "folder", "cover", "movie", "show"]));
            backdrop.extend(names(&["fanart", "backdrop", "background", "art"]));
            logo.extend(names(&["logo", "clearlogo"]));
            thumb.extend(names(&["landscape", "thumb"]));
        }
        candidates.push((ImageKind::Poster, poster));
        candidates.push((ImageKind::Backdrop, backdrop));
        candidates.push((ImageKind::Logo, logo));
        candidates.push((ImageKind::Thumb, thumb));
    }
    for (kind, names) in candidates {
        if let Some(path) = find_image(dir, &names) {
            found.push((kind, path));
        }
    }
    found
}

/// Poster of a season: in its own folder, or `season01-poster.jpg` in the series folder.
pub fn season_poster(
    season_dir: Option<&Path>,
    series_dir: Option<&Path>,
    number: i32,
) -> Option<PathBuf> {
    if let (Some(season_dir), Some(series_dir)) = (season_dir, series_dir)
        && season_dir != series_dir
        && let Some(found) = find_image(season_dir, &names(&["poster", "folder", "cover"]))
    {
        return Some(found);
    }
    let series_dir = series_dir?;
    let mut candidates = vec![
        format!("season{number:02}-poster"),
        format!("season{number}-poster"),
        format!("season{number:02}"),
    ];
    if number == 0 {
        candidates.insert(0, "season-specials-poster".to_owned());
    }
    find_image(series_dir, &candidates)
}

/// First NFO among `<dir>/<name>.nfo` (case-insensitive).
pub fn find_nfo(dir: &Path, names: &[String]) -> Option<PathBuf> {
    let entries: Vec<PathBuf> = std::fs::read_dir(dir)
        .ok()?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .collect();
    names.iter().find_map(|name| {
        entries
            .iter()
            .find(|p| {
                p.extension()
                    .and_then(|e| e.to_str())
                    .is_some_and(|e| e.eq_ignore_ascii_case("nfo"))
                    && p.file_stem()
                        .and_then(|s| s.to_str())
                        .is_some_and(|s| s.eq_ignore_ascii_case(name))
            })
            .cloned()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_artwork_by_convention() {
        let dir = tempfile::tempdir().unwrap();
        let d = dir.path();
        for name in [
            "Poster.JPG",
            "fanart.png",
            "Alien-logo.webp",
            "notes.txt",
            "season01-poster.jpg",
            "season-specials-poster.jpg",
        ] {
            std::fs::write(d.join(name), b"x").unwrap();
        }
        let found = item_images(d, Some("Alien"), true, false);
        let kinds: Vec<_> = found
            .iter()
            .map(|(k, p)| (*k, p.file_name().unwrap().to_str().unwrap().to_owned()))
            .collect();
        assert_eq!(
            kinds,
            vec![
                (ImageKind::Poster, "Poster.JPG".into()),
                (ImageKind::Backdrop, "fanart.png".into()),
                (ImageKind::Logo, "Alien-logo.webp".into()),
            ]
        );
        assert!(
            item_images(d, Some("Other"), false, false).is_empty(),
            "shared folder: only stem matches"
        );
        assert!(season_poster(None, Some(d), 1).is_some());
        assert!(season_poster(None, Some(d), 0).is_some());
        assert!(season_poster(None, Some(d), 2).is_none());
    }

    #[test]
    fn finds_nfo_case_insensitively() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("TVShow.NFO"), b"<tvshow/>").unwrap();
        assert!(find_nfo(dir.path(), &["tvshow".into()]).is_some());
        assert!(find_nfo(dir.path(), &["movie".into()]).is_none());
    }
}
