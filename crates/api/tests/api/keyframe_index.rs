//! The stored keyframe indexes that are made again because they may still count from the wrong
//! time (migration 0028).

use crate::common::{Harness, movie};
use truckbed_db::{items, sqlx};

#[tokio::test]
async fn indexes_that_may_be_off_are_made_again_and_the_others_kept() {
    let h = Harness::new().await;
    let db = &h.state.db;
    let cases: [(&str, &[i64], bool); 8] = [
        ("From zero", &[0, 2000, 4000], true),
        ("Reordered frames", &[83, 2085], true),
        ("The limit", &[100, 2100], true),
        ("Just over", &[101, 2101], false),
        ("A stream file", &[1423, 3423], false),
        ("A long start", &[65_536, 67_536], false),
        ("A negative start", &[-80, 1920], false),
        ("No keyframes found", &[], true),
    ];
    let mut files = Vec::new();
    for (title, keyframes, _) in &cases {
        let (_, item) = movie(&h, title).await;
        let file = items::files_for_item(db, item).await.unwrap()[0].id;
        items::set_keyframes(db, file, keyframes).await.unwrap();
        files.push(file);
    }
    let migration = include_str!("../../../db/migrations/0028_keyframes_from_start.sql");
    sqlx::raw_sql(migration).execute(db.pool()).await.unwrap();
    for ((title, keyframes, kept), file) in cases.iter().zip(files) {
        let stored = items::keyframes(db, file).await.unwrap();
        let expected = kept.then(|| keyframes.to_vec());
        assert_eq!(stored, expected, "{title}");
        let at = items::file(db, file).await.unwrap().unwrap().keyframes_at;
        assert_eq!(at.is_some(), *kept, "{title}: waits for the index");
    }
}
