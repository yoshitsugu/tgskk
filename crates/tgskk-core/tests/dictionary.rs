use tgskk_core::Dictionary;

#[test]
fn parses_annotations_okuri_keys_and_merges_duplicate_readings() {
    let dictionary =
        Dictionary::parse_utf8(";; header\r\n\nかk /書;write/描/書/\r\nかk /欠/\n").unwrap();
    let candidates = dictionary.lookup("かk");
    assert_eq!(
        candidates
            .iter()
            .map(|c| c.text.as_str())
            .collect::<Vec<_>>(),
        ["書", "描", "欠"]
    );
    assert_eq!(candidates[0].annotation.as_deref(), Some("write"));
    assert_eq!(dictionary.lookup("missing"), []);
}

#[test]
fn rejects_malformed_and_unsupported_dictionary_entries() {
    for entry in [
        "bad",
        "bad 候補",
        "bad //",
        "bad /;note/",
        "bad /a//",
        "bad /[く/書/]/",
        "bad /(concat x)/",
    ] {
        let error = Dictionary::parse_utf8(&format!(";; header\n{entry}"))
            .err()
            .unwrap();
        assert_eq!(error.line, 2, "{entry}");
    }
}
