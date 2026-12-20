//! Engine headless QA integration tests: synthetic clicks, navigation and
//! offscreen snapshot baseline comparison.
#![cfg(all(windows, feature = "engine"))]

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
    check_baseline("engine-qa-main", &snap).expect("baseline matches");
}
