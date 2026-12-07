//! Tests for real-time push notifications system
use syncify_tauri_lib::commands::{AppNotification, NotificationCategory, NotificationKind};

#[test]
fn test_notification_serialization_roundtrip() {
    let notif = AppNotification::new(
        NotificationKind::Warning,
        "Rate Limit Warning",
        "MusicBrainz quota reached, throttling requests",
        NotificationCategory::Enrichment,
        None,
    );

    let json_str = serde_json::to_string(&notif).expect("Must serialize to JSON");
    assert!(json_str.contains("\"kind\":\"warning\""));
    assert!(json_str.contains("\"category\":\"enrichment\""));

    let deserialized: AppNotification =
        serde_json::from_str(&json_str).expect("Must deserialize from JSON");
    assert_eq!(deserialized.id, notif.id);
    assert_eq!(deserialized.kind, NotificationKind::Warning);
    assert_eq!(deserialized.category, NotificationCategory::Enrichment);
    assert_eq!(deserialized.title, "Rate Limit Warning");
}
