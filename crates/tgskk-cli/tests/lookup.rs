use std::process::Command;

fn lookup(reading: &str) -> String {
    let output = Command::new(env!("CARGO_BIN_EXE_tgskk"))
        .arg(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../examples/SKK-JISYO.demo.utf8"
        ))
        .arg(reading)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}: {}",
        output.status,
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(String::from_utf8_lossy(&output.stderr), "");
    String::from_utf8(output.stdout).unwrap()
}

#[test]
fn prints_candidates_in_dictionary_order_with_annotations() {
    assert_eq!(lookup("かんじ"), "漢字\t文字\n感じ\t感覚\n幹事\n");
}

#[test]
fn prints_nothing_for_a_missing_reading() {
    assert_eq!(lookup("ないよみ"), "");
}
