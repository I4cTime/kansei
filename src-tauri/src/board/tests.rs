//! Tests that span the sections (no test runs the real gh).

use std::sync::Mutex;

use super::schedule_md::render_schedule_md;
use super::*;

/// Reads the configured board (prefs.json `board`) through the real gh
/// (read only). Run by hand:
/// `cargo test live_board_read -- --ignored --nocapture`.
#[test]
#[ignore]
fn live_board_read() {
    let tmp = tempfile::tempdir().unwrap();
    let cache = Mutex::new(None);
    let Some(config) = read_config(&app_data_dir().unwrap()) else {
        println!("no board configured in prefs.json; nothing to read");
        return;
    };
    let ctx = Ctx {
        gh: &real_gh,
        dir: tmp.path(),
        fields: &cache,
        config: &config,
    };
    println!("{:?}", status_with(&real_gh));
    let snap = fetch(&ctx, true, now_secs());
    assert_eq!(snap.error, None);
    println!("{} items, areas {:?}", snap.items.len(), snap.areas);
    let epics = snap.items.iter().filter(|i| i.is_epic()).count();
    println!("{epics} epics; first: {:?}", snap.items.first());
    let md = render_schedule_md(
        Some(&snap),
        Some(&config),
        &Schedule::default(),
        local_today(),
    );
    println!("{md}");
}
