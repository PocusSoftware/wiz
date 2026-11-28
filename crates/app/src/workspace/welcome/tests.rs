use super::*;

#[test]
fn new_users_get_the_tour_and_updated_users_get_whats_new() {
    assert_eq!(intro(None, false, true, "0.32.0"), Some(Intro::Welcome));
    assert_eq!(intro(None, false, false, "0.32.0"), Some(Intro::Welcome));
    assert_eq!(intro(None, true, true, "0.32.0"), Some(Intro::WhatsNew));
    assert_eq!(
        intro(Some("0.31.2"), true, true, "0.32.0"),
        Some(Intro::WhatsNew)
    );
    assert_eq!(
        intro(Some("0.31.2"), false, true, "0.32.0"),
        Some(Intro::WhatsNew)
    );
}

#[test]
fn whats_new_stays_hidden_when_turned_off_or_already_seen() {
    assert_eq!(intro(None, true, false, "0.32.0"), None);
    assert_eq!(intro(Some("0.31.2"), true, false, "0.32.0"), None);
    assert_eq!(intro(Some("0.32.0"), true, true, "0.32.0"), None);
    assert_eq!(intro(Some("0.33.0"), true, true, "0.32.0"), None);
}
