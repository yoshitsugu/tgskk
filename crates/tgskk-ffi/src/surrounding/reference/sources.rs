//! Source pins for [`super`].
//!
//! Every line number cited in a doc comment above `CppFcitx5` or `CppIbus` is
//! checked against `main` (e7a920e) here, so a wrong citation fails the test
//! instead of silently pointing at the wrong C++.

use std::process::Command;

const MAIN: &str = "e7a920e";
const FCITX5: [&str; 22] = [
    "L135  std::string left;",
    "L136  std::string right;",
    "L143  observedLeft.clear();",
    "L138  bool observed = false;",
    "L140  void forgetContext() {",
    "L393  static std::string suffix(const std::string &text) {",
    "L400  static std::string linePrefix(const std::string &text) {",
    "L407  void updateContext(InputContext *ic) {",
    "L416  tgskk_session_network_allowed(state->session.get(), allowed);",
    "L417  if (!allowed || !*config_.zenzEnabled) {",
    "L422  if (!surrounding.isValid() && state->observed) {",
    "L432  // An unchanged snapshot must not discard our newer local commits.",
    "L433  if (!state->observed || state->observedLeft != left) {",
    "L439  tgskk_session_context(state->session.get(), state->left.c_str(),",
    "L567  void clear(InputContext *ic) {",
    "L271  state->forgetContext();",
    "L608  state->left = suffix(state->left + view->committed);",
    "L270  if (view && !view->consumed) {",
    "L273  tgskk_session_network_allowed(session, 0);",
    "L272  tgskk_session_context(session, nullptr, nullptr, 0);",
    "L201  updateContext(ic);",
    "L596  void render(InputContext *ic, const TgskkView *view, bool showMode = true,",
];

const IBUS: [&str; 23] = [
    "L77  static std::string linePrefix(const char *text) {",
    "L98  void forget() {",
    "L91  std::string left, right, snapshot;",
    "L87  bool focused = false, sensitive = false, selection = false, observed = false;",
    "L130  s.forget();",
    "L207  s.left = s.snapshot;",
    "L212  render(engine, tgskk_session_reset(s.session));",
    "L215  static void context(IBusEngine *engine) {",
    "L217  const bool allowed = s.focused && !s.sensitive && !s.selection;",
    "L219  if (!allowed || !resources->config.ai) {",
    "L223  tgskk_session_context(s.session, s.left.c_str(), s.right.c_str(), 1);",
    "L203  static void reset(IBusEngine *engine) {",
    "L344  static void focusIn(IBusEngine *engine) {",
    "L362  static void focusOut(IBusEngine *engine) {",
    "L367  static void surrounding(IBusEngine *engine, IBusText *text, guint cursor,",
    "L371  if (cursor > count || anchor > count) {",
    "L385  if (!s.observed || s.snapshot != left) {",
    "L393  static void content(IBusEngine *engine, guint purpose, guint hints) {",
    "L395  const bool wasSensitive = s.sensitive;",
    "L135  s.left = suffix(s.left + view->committed);",
    "L338  if (!consumed) {",
    "L445  if (!(caps & IBUS_CAP_SURROUNDING_TEXT)) {",
    "L447  state(e).selection = false;",
];

fn source(path: &str) -> Option<Vec<String>> {
    let root = env!("CARGO_MANIFEST_DIR");
    let output = Command::new("git")
        .arg("-C")
        .arg(root)
        .args(["show", &format!("{MAIN}:{path}")])
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    Some(
        String::from_utf8_lossy(&output.stdout)
            .lines()
            .map(|line| line.trim_end().to_owned())
            .collect(),
    )
}

fn assert_pins(path: &str, pins: &[&str]) {
    let Some(lines) = source(path) else {
        eprintln!("skipping {path}: {MAIN} is not available in this checkout");
        return;
    };
    for pin in pins {
        let (number, text) = pin.split_once(' ').expect("pin has a line number");
        let number: usize = number[1..].parse().expect("pin has a decimal line");
        assert!(
            text.trim_end().len() >= 8,
            "pin text for {number} is too short to identify a line"
        );
        assert_eq!(
            lines
                .get(number - 1)
                .map_or("<past the end>", |line| { line.trim_start() }),
            text.trim_start(),
            "{path}:{number}"
        );
    }
}

#[test]
fn fcitx5_line_numbers_match_main() {
    assert_pins("addons/fcitx5/tgskk.cpp", &FCITX5);
}

#[test]
fn ibus_line_numbers_match_main() {
    assert_pins("addons/ibus/engine.cpp", &IBUS);
}
