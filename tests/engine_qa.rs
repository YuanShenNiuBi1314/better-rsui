//! Engine headless QA integration tests: synthetic clicks, navigation and
//! offscreen snapshot baseline comparison.
#![cfg(feature = "engine")]

use better_rsui::engine::qa::QaSession;
use better_rsui::engine::snapshot::check_baseline;

#[test]
fn headless_session_clicks_and_navigates() {
    let mut session = QaSession::new(480, 320);
    session
        .page(
            "home",
            "<Ui><Column><Button on_click=\"increment:clicks\">Go</Button></Column></Ui>",
        )
        .unwrap();
    session
        .page("other", "<Ui><Column><Text>other page</Text></Column></Ui>")
        .unwrap();
    if session.gpu_available() {
        session.click(62.0, 33.0);
        assert_eq!(session.var("clicks"), Some("1"));
    }
    session.navigate("other");
    assert_eq!(session.current_page(), "other");
}

#[test]
fn headless_snapshot_matches_baseline() {
    let mut session = QaSession::new(480, 320);
    session
        .page(
            "main",
            "<Ui><Column><Card><Text>integration snapshot</Text></Card></Column></Ui>",
        )
        .unwrap();
    session.pin_time(Some(0.0));
    let Some(snap) = session.snapshot() else {
        return;
    };
    // Pixel baselines are font-backend / machine specific. Windows keeps the
    // strict comparison; other hosts (CI) verify the offscreen path rendered a
    // real multi-colour frame, and can opt into strict mode with
    // RSUI_SNAP_STRICT=1 where a matching baseline exists.
    if cfg!(windows) || std::env::var("RSUI_SNAP_STRICT").is_ok() {
        check_baseline("engine-qa-main", &snap).expect("baseline matches");
    } else {
        assert_eq!((snap.width, snap.height), (480, 320));
        let first = &snap.pixels[..4];
        assert!(
            snap.pixels.chunks_exact(4).any(|px| px != first),
            "offscreen snapshot is blank"
        );
    }
}
