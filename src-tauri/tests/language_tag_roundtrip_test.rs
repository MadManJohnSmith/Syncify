//! Language normalization to ISO 639-2 (domain rules, including rejection of invalid input).

use syncify_metadata_domain::resolve_language;

#[test]
fn test_language_normalization_domain_rules() {
    assert_eq!(resolve_language("English"), Some("eng".to_string()));
    assert_eq!(resolve_language("english"), Some("eng".to_string()));
    assert_eq!(resolve_language("en"), Some("eng".to_string()));
    assert_eq!(resolve_language("eng"), Some("eng".to_string()));

    assert_eq!(resolve_language("Spanish"), Some("spa".to_string()));
    assert_eq!(resolve_language("Español"), Some("spa".to_string()));
    assert_eq!(resolve_language("es"), Some("spa".to_string()));
    assert_eq!(resolve_language("spa"), Some("spa".to_string()));

    assert_eq!(resolve_language("German"), Some("deu".to_string()));
    assert_eq!(resolve_language("deutsch"), Some("deu".to_string()));
    assert_eq!(resolve_language("de"), Some("deu".to_string()));
    assert_eq!(resolve_language("deu"), Some("deu".to_string()));
    assert_eq!(resolve_language("ger"), Some("deu".to_string()));

    assert_eq!(resolve_language("French"), Some("fra".to_string()));
    assert_eq!(resolve_language("français"), Some("fra".to_string()));
    assert_eq!(resolve_language("fr"), Some("fra".to_string()));
    assert_eq!(resolve_language("fra"), Some("fra".to_string()));
    assert_eq!(resolve_language("fre"), Some("fra".to_string()));

    assert_eq!(resolve_language("Japanese"), Some("jpn".to_string()));
    assert_eq!(resolve_language("japones"), Some("jpn".to_string()));
    assert_eq!(resolve_language("ja"), Some("jpn".to_string()));
    assert_eq!(resolve_language("jpn"), Some("jpn".to_string()));
    assert_eq!(resolve_language("nihongo"), Some("jpn".to_string()));

    assert_eq!(resolve_language("Korean"), Some("kor".to_string()));
    assert_eq!(resolve_language("ko"), Some("kor".to_string()));
    assert_eq!(resolve_language("kor"), Some("kor".to_string()));

    assert_eq!(resolve_language("Instrumental"), Some("zxx".to_string()));
    assert_eq!(resolve_language("zxx"), Some("zxx".to_string()));

    assert_eq!(resolve_language(""), None);
    assert_eq!(resolve_language("   "), None);
    assert_eq!(resolve_language("invalid_long_string_not_a_language"), None);
    assert_eq!(resolve_language("123"), None);
    assert_eq!(resolve_language("xx"), None);
}
