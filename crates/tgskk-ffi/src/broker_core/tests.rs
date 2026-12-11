//! The broker core driven through its C ABI the way `addons/windows/broker.cpp`
//! drives it, so the broker runs under `cargo test` on every platform. The
//! tests call the core only through its `extern "C"` functions and never read
//! its structs, so they keep pinning the behavior while its internals change.

use std::ffi::{CStr, CString, c_char};
use std::ptr;
use std::time::{Duration, Instant};

use tgskk_frontend::broker_protocol::{ACTIVE, AI, NETWORK, Op, Request, Snapshot, is_eligible};

use super::{
    KeyResult, PreparedEngine, TgskkBrokerCore, tgskk_broker_core_add_store,
    tgskk_broker_core_begin_key, tgskk_broker_core_check_reload, tgskk_broker_core_connect,
    tgskk_broker_core_deferred, tgskk_broker_core_failure, tgskk_broker_core_flush,
    tgskk_broker_core_free, tgskk_broker_core_has_engine, tgskk_broker_core_has_services,
    tgskk_broker_core_has_store, tgskk_broker_core_key, tgskk_broker_core_new,
    tgskk_broker_core_prepare_engine, tgskk_broker_core_publish, tgskk_broker_core_reload_error,
    tgskk_broker_core_reload_failed, tgskk_broker_core_remove, tgskk_broker_core_reply,
    tgskk_broker_core_tick, tgskk_broker_core_validate_hello,
};
use crate::broker_dictionaries::{
    TgskkBrokerDictionaries, tgskk_broker_dictionaries_new, tgskk_broker_dictionaries_saver,
};
use crate::broker_protocol::{Bytes, Frame, RequestView};
use crate::broker_services::{
    ServerConfig, TgskkBrokerServices, tgskk_broker_services_new, tgskk_broker_services_open_server,
};
use crate::tgskk_string_free;

const INLINE_CANDIDATES: u32 = 4;
const CONSUMED: u32 = 1;
const MODE_CHANGED: u32 = 2;
const SELECTING: u32 = 4;
const LOOKUP_PENDING: u32 = 16;
const BACK_SPACE: u32 = 0xff08;
const RELOAD_DEFERRED: u32 = 32;
// `TGSKK_BROKER_RELOAD_*` in crates/tgskk-ffi/include/tgskk-broker-core.h.
const RELOAD_WITHOUT_PAUSE: u32 = 0;
const RELOAD_MISMATCH: u32 = 1;
const RELOAD_WAITING: u32 = 2;
const RELOAD_PAUSE: u32 = 3;
/// `begin_key` runs at this time in every exchange, `key` and `reply` just
/// after. Over a second, so only the last key, not the first save attempt,
/// keeps a `tick` right after it from saving.
const KEY_TIME: u64 = 5_000;
/// Snapshot persistence values.
const SAVED: u32 = 2;
const READ_ONLY: u32 = 3;
/// The snapshot AI status of services without a worker.
const AI_OFF: u32 = 3;

fn dictionary() -> CString {
    CString::new(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../examples/SKK-JISYO.demo.utf8"
    ))
    .unwrap()
}

/// Takes an error string the C ABI allocated.
fn take_error(error: *mut c_char) -> Option<String> {
    if error.is_null() {
        return None;
    }
    let text = unsafe { CStr::from_ptr(error) }
        .to_string_lossy()
        .into_owned();
    unsafe { tgskk_string_free(error) };
    Some(text)
}

fn text(pointer: *const c_char) -> String {
    unsafe { CStr::from_ptr(pointer) }
        .to_string_lossy()
        .into_owned()
}

#[derive(Debug)]
struct Reply {
    sequence: u64,
    epoch: u64,
    generation: u64,
    processed_keys: u64,
    failed: bool,
    flags: u32,
    mode: u32,
    persistence: u32,
    ai: u32,
    selected: u32,
    count: u32,
    committed: String,
    preedit: String,
    error: String,
    candidates: Vec<String>,
    eligibility: [u8; 32],
}

fn decode(frame: Frame) -> Reply {
    let bytes = frame.into_bytes();
    let snapshot = Snapshot::decode(&bytes, INLINE_CANDIDATES).expect("broker reply decodes");
    Reply {
        sequence: snapshot.sequence,
        epoch: snapshot.epoch,
        generation: snapshot.generation,
        processed_keys: snapshot.processed_keys,
        failed: snapshot.failed,
        flags: snapshot.flags,
        mode: snapshot.mode,
        persistence: snapshot.persistence,
        ai: snapshot.ai,
        selected: snapshot.selected,
        count: snapshot.count,
        committed: snapshot.committed.to_owned(),
        preedit: snapshot.preedit.to_owned(),
        error: snapshot.error.to_owned(),
        candidates: snapshot
            .candidates
            .iter()
            .map(|candidate| candidate.text.to_owned())
            .collect(),
        eligibility: snapshot.eligibility,
    }
}

fn open_store(path: &CStr, writable: Option<&CStr>) -> *mut TgskkBrokerDictionaries {
    let mut error = ptr::null_mut();
    let store = unsafe {
        tgskk_broker_dictionaries_new(
            path.as_ptr(),
            c"utf-8".as_ptr(),
            writable.map_or(ptr::null(), CStr::as_ptr),
            &raw mut error,
        )
    };
    assert!(!store.is_null(), "{:?}", take_error(error));
    assert!(error.is_null());
    store
}

fn disabled_services() -> *mut TgskkBrokerServices {
    let services = unsafe { tgskk_broker_services_new(0, ptr::null(), ptr::null()) };
    assert!(!services.is_null());
    services
}

/// One broker core and one connected input, as `broker.cpp` runs them.
struct Broker {
    core: *mut TgskkBrokerCore,
    request: Request<'static>,
}

impl Broker {
    fn new(epoch: u64) -> Self {
        Self {
            core: tgskk_broker_core_new(epoch),
            request: Request {
                op: Op::Hello,
                sequence: 1,
                deadline: 0,
                fingerprint: 11,
                generation: 0,
                argument: 0,
                modifiers: 0,
                permissions: 0,
                context: "",
                right: "",
            },
        }
    }

    fn core(&self) -> &TgskkBrokerCore {
        unsafe { &*self.core }
    }

    fn core_mut(&mut self) -> &mut TgskkBrokerCore {
        unsafe { &mut *self.core }
    }

    fn add_store(&mut self, store: *mut TgskkBrokerDictionaries) -> *const TgskkBrokerDictionaries {
        unsafe { tgskk_broker_core_add_store(self.core_mut(), store) }
    }

    fn prepare(
        &self,
        fingerprint: u64,
        store: *const TgskkBrokerDictionaries,
        alternate: Option<&CStr>,
        encoding: &CStr,
    ) -> Result<*mut PreparedEngine, Option<String>> {
        let mut error = ptr::null_mut();
        let prepared = unsafe {
            tgskk_broker_core_prepare_engine(
                self.core(),
                fingerprint,
                INLINE_CANDIDATES,
                store,
                alternate.map_or(ptr::null(), CStr::as_ptr),
                encoding.as_ptr(),
                &raw mut error,
            )
        };
        if prepared.is_null() {
            Err(take_error(error))
        } else {
            assert!(error.is_null());
            Ok(prepared)
        }
    }

    fn publish(
        &mut self,
        prepared: *mut PreparedEngine,
        key: &str,
        services: *mut TgskkBrokerServices,
    ) -> bool {
        let published = unsafe {
            tgskk_broker_core_publish(self.core_mut(), prepared, Bytes::from(key), services)
        };
        published != 0
    }

    fn publish_store(
        &mut self,
        fingerprint: u64,
        store: *const TgskkBrokerDictionaries,
        services: *mut TgskkBrokerServices,
    ) {
        let prepared = self.prepare(fingerprint, store, None, c"utf-8").unwrap();
        assert!(self.publish(prepared, "disabled", services));
    }

    fn hello(&self, id: u64) -> bool {
        let view = RequestView::from(&self.request);
        unsafe { tgskk_broker_core_validate_hello(self.core(), id, &view) != 0 }
    }

    fn connect(&mut self, id: u64, fingerprint: u64) -> Result<(), Option<String>> {
        let mut error = ptr::null_mut();
        if unsafe { tgskk_broker_core_connect(self.core_mut(), id, fingerprint, &raw mut error) }
            == 0
        {
            return Err(take_error(error));
        }
        assert!(error.is_null());
        Ok(())
    }

    fn exchange_with(&mut self, id: u64, op: Op, argument: u32, generation: u64) -> Reply {
        self.request.op = op;
        self.request.argument = argument;
        self.request.generation = generation;
        let view = RequestView::from(&self.request);
        let mut key = KeyResult {
            succeeded: 0,
            network: 0,
            continues_lookup: 0,
        };
        if op == Op::Key {
            let error = self.begin_key(id);
            assert!(error.is_none(), "{error:?}");
            key = unsafe { tgskk_broker_core_key(self.core_mut(), id, &view, KEY_TIME + 1) };
        }
        let frame =
            unsafe { tgskk_broker_core_reply(self.core_mut(), id, &view, key, KEY_TIME + 2) };
        self.request.sequence += 1;
        decode(frame)
    }

    fn begin_key(&mut self, id: u64) -> Option<String> {
        self.request.op = Op::Key;
        let view = RequestView::from(&self.request);
        let error = unsafe { tgskk_broker_core_begin_key(self.core_mut(), id, &view, KEY_TIME) };
        (!error.is_null()).then(|| text(error))
    }

    fn exchange(&mut self, op: Op) -> Reply {
        self.exchange_with(1, op, 0, 0)
    }

    fn keys(&mut self, keys: &str) -> Reply {
        let mut reply = None;
        for key in keys.bytes() {
            let next = self.exchange_with(1, Op::Key, u32::from(key), 0);
            assert!(!next.failed, "broker did not process {key}: {}", next.error);
            reply = Some(next);
        }
        reply.unwrap()
    }

    fn check_reload(&self, requested: u64, actual: u64) -> u32 {
        unsafe { tgskk_broker_core_check_reload(self.core(), requested, actual, 1) }
    }
}

impl Drop for Broker {
    fn drop(&mut self) {
        unsafe { tgskk_broker_core_free(self.core) };
    }
}

/// Publishes `store` as fingerprint 11 with `services` and connects input 1.
fn connect_store(
    broker: &mut Broker,
    store: *mut TgskkBrokerDictionaries,
    services: *mut TgskkBrokerServices,
) -> *const TgskkBrokerDictionaries {
    assert!(!services.is_null());
    let store = broker.add_store(store);
    broker.publish_store(11, store, services);
    assert!(broker.hello(1));
    broker.connect(1, 11).unwrap();
    store
}

/// A broker with one read-only store, disabled services and input 1 connected.
fn connected() -> Broker {
    let mut broker = Broker::new(91);
    connect_store(
        &mut broker,
        open_store(&dictionary(), None),
        disabled_services(),
    );
    broker
}

/// A broker with a store that saves to `user` and input 1 connected.
fn writable(user: &CStr) -> (Broker, *const TgskkBrokerDictionaries) {
    let mut broker = Broker::new(1);
    let store = open_store(&dictionary(), Some(user));
    assert!(!unsafe { tgskk_broker_dictionaries_saver(store) }.is_null());
    let store = connect_store(&mut broker, store, disabled_services());
    (broker, store)
}

fn user_dictionary(directory: &tempfile::TempDir) -> (std::path::PathBuf, CString) {
    let path = directory.path().join("user.utf8");
    let user = CString::new(path.to_str().unwrap()).unwrap();
    (path, user)
}

fn learned(path: &std::path::Path) -> bool {
    std::fs::read_to_string(path).is_ok_and(|text| text.contains("漢字"))
}

/// Converts and commits かんじ so the store has learning to save.
fn learn(broker: &mut Broker) {
    broker.keys("Kanji");
    let selecting = broker.exchange_with(1, Op::Key, u32::from(b' '), 0);
    let committed = broker.exchange_with(1, Op::Select, 0, selecting.generation);
    assert_eq!(committed.committed, "漢字");
}

/// Flushes until the writer is idle.
fn flush(broker: &Broker, now: u64) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while unsafe { tgskk_broker_core_flush(broker.core(), now) } == 0 {
        assert!(Instant::now() < deadline, "the writer did not become idle");
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn core_converts_commits_and_releases_old_engines() {
    let mut broker = Broker::new(91);
    let first = connect_store(
        &mut broker,
        open_store(&dictionary(), None),
        disabled_services(),
    );
    assert!(!broker.hello(1), "broker accepted a duplicate Hello");
    assert_eq!(broker.connect(1, 11), Err(None), "connected input 1 twice");

    let ready = broker.exchange(Op::Hello);
    assert!(!ready.failed);
    assert_eq!(
        (ready.sequence, ready.epoch, ready.persistence, ready.ai),
        (1, 91, READ_ONLY, AI_OFF)
    );
    assert!(ready.error.contains("read-only"), "{}", ready.error);

    broker.keys("Kanji");
    assert_eq!(broker.check_reload(12, 12), RELOAD_WAITING);

    let selecting = broker.exchange_with(1, Op::Key, u32::from(b' '), 0);
    let passive = broker.exchange(Op::Status);
    assert!(!passive.failed);
    assert_ne!(passive.flags & SELECTING, 0);
    assert_eq!(passive.processed_keys, 6);
    assert_eq!(passive.committed, "");
    assert_eq!(passive.candidates.first().map(String::as_str), Some("漢字"));

    let stale = broker.exchange_with(1, Op::Select, 0, selecting.generation - 1);
    assert!(stale.failed);
    assert_eq!(stale.error, "Stale candidate selection");
    let committed = broker.exchange_with(1, Op::Select, 0, selecting.generation);
    assert!(!committed.failed);
    assert_ne!(committed.flags & CONSUMED, 0);
    assert_eq!(committed.committed, "漢字");
    for op in [Op::Status, Op::Flush] {
        let after = broker.exchange(op);
        assert!(!after.failed);
        assert!(after.committed.is_empty(), "{op:?} replayed the commit");
        assert_eq!(after.flags & (CONSUMED | MODE_CHANGED), 0);
    }

    assert_eq!(broker.check_reload(12, 13), RELOAD_MISMATCH);
    assert_eq!(broker.check_reload(12, 12), RELOAD_PAUSE);
    assert_eq!(
        unsafe { tgskk_broker_core_check_reload(broker.core(), 12, 12, 0) },
        RELOAD_WITHOUT_PAUSE,
        "a reload without dictionaries does not pause"
    );
    let second = broker.add_store(open_store(&dictionary(), None));
    assert_ne!(
        unsafe { tgskk_broker_core_has_services(broker.core(), Bytes::from("disabled")) },
        0
    );
    broker.publish_store(12, second, ptr::null_mut());
    unsafe { tgskk_broker_core_tick(broker.core_mut(), 1_000) };
    unsafe {
        assert_ne!(tgskk_broker_core_has_store(broker.core(), first), 0);
        assert_ne!(tgskk_broker_core_has_engine(broker.core(), 11), 0);
    }
    assert!(!broker.exchange(Op::Status).failed);
    // A new input gets the warm engine 12.
    broker.request.fingerprint = 12;
    broker.connect(2, 12).unwrap();
    assert!(!broker.exchange_with(2, Op::Status, 0, 0).failed);
    broker.request.fingerprint = 11;

    unsafe {
        tgskk_broker_core_remove(broker.core_mut(), 1);
        tgskk_broker_core_tick(broker.core_mut(), 1_001);
        assert_eq!(tgskk_broker_core_has_store(broker.core(), first), 0);
        assert_eq!(tgskk_broker_core_has_engine(broker.core(), 11), 0);
        assert_ne!(tgskk_broker_core_has_store(broker.core(), second), 0);
        assert_ne!(tgskk_broker_core_has_engine(broker.core(), 12), 0);
    }
    let gone = broker.exchange(Op::Status);
    assert!(gone.failed);
    assert_eq!(gone.error, "Session is not initialized");
}

#[test]
fn hello_accepts_only_an_empty_first_request() {
    let tweaks: [fn(&mut Request<'static>); 4] = [
        |request| request.sequence = 2,
        |request| request.permissions = ACTIVE,
        |request| request.context = "x",
        |request| request.right = "x",
    ];
    for tweak in tweaks {
        let mut broker = Broker::new(1);
        assert!(broker.hello(1));
        tweak(&mut broker.request);
        assert!(!broker.hello(1));
    }
    let mut broker = Broker::new(1);
    broker.request.op = Op::Status;
    assert!(!broker.hello(1));
}

#[test]
fn choose_moves_the_selection_without_committing() {
    let mut broker = connected();
    broker.keys("Kanji");
    let selecting = broker.exchange_with(1, Op::Key, u32::from(b' '), 0);
    assert!(selecting.count > 1);
    assert_eq!(selecting.selected, 0);

    let chosen = broker.exchange_with(1, Op::Choose, 1, selecting.generation);
    assert!(!chosen.failed, "{}", chosen.error);
    assert_eq!(chosen.selected, 1);
    assert_eq!(chosen.committed, "");
    assert_ne!(chosen.flags & SELECTING, 0);
    assert!(chosen.generation > selecting.generation);

    // The generation moved, so the old one no longer selects.
    let stale = broker.exchange_with(1, Op::Select, 1, selecting.generation);
    assert!(stale.failed);
    let out_of_range = broker.exchange_with(1, Op::Select, 999, chosen.generation);
    assert_eq!(out_of_range.error, "Stale candidate selection");
}

#[test]
fn reset_and_mode_clear_the_composition() {
    let mut broker = connected();
    let composing = broker.keys("Ka");
    assert_ne!(composing.preedit, "");
    // The reply tells the client which keys to hand over: BackSpace edits
    // the composition, and does nothing once it is gone.
    let back_space = |reply: &Reply| is_eligible(reply.mode, &reply.eligibility, BACK_SPACE, 0);
    assert!(back_space(&composing));
    let reset = broker.exchange(Op::Reset);
    assert!(!reset.failed);
    assert_eq!(reset.preedit, "");
    assert_eq!(reset.committed, "");
    assert!(!back_space(&reset));

    assert_ne!(broker.keys("Ka").preedit, "");
    let katakana = broker.exchange_with(1, Op::Mode, 1, 0);
    assert!(!katakana.failed, "{}", katakana.error);
    assert_eq!((katakana.mode, katakana.preedit.as_str()), (1, ""));

    for mode in 0..=4 {
        let changed = broker.exchange_with(1, Op::Mode, mode, 0);
        assert!(!changed.failed, "{}", changed.error);
        assert_eq!(changed.mode, mode);
    }
    let invalid = broker.exchange_with(1, Op::Mode, 5, 0);
    assert!(invalid.failed);
    assert_eq!(invalid.error, "Invalid input mode");
    assert_eq!(broker.exchange(Op::Status).mode, 4);
}

#[test]
fn requests_for_other_settings_or_inputs_fail() {
    let mut broker = connected();
    broker.request.fingerprint = 12;
    let mismatch = broker.exchange(Op::Status);
    assert!(mismatch.failed);
    assert_eq!(mismatch.error, "Session configuration mismatch");
    assert_eq!(
        broker.begin_key(1).as_deref(),
        Some("Session configuration mismatch")
    );

    broker.request.fingerprint = 11;
    let unknown = broker.exchange_with(2, Op::Status, 0, 0);
    assert_eq!(unknown.error, "Session is not initialized");
    assert_eq!(
        broker.begin_key(2).as_deref(),
        Some("Session is not initialized")
    );
    assert_eq!(
        broker.connect(2, 99),
        Err(None),
        "connected to an unpublished engine"
    );
}

#[test]
fn begin_key_rejects_nul_context_for_the_active_input() {
    let mut broker = connected();
    broker.request.permissions = ACTIVE | AI;
    broker.request.context = "左";
    broker.request.right = "右";
    assert_eq!(broker.begin_key(1), None);

    broker.request.context = "\0";
    assert_eq!(
        broker.begin_key(1).as_deref(),
        Some("Invalid broker context")
    );
    broker.request.context = "左";
    broker.request.right = "\0";
    assert_eq!(
        broker.begin_key(1).as_deref(),
        Some("Invalid broker context")
    );
    // An inactive request carries no context, so the NUL is not read.
    broker.request.permissions = 0;
    assert_eq!(broker.begin_key(1), None);
}

#[test]
fn an_alternate_dictionary_replaces_the_store_runtime() {
    let directory = tempfile::tempdir().unwrap();
    let empty = directory.path().join("empty.utf8");
    std::fs::write(&empty, "").unwrap();
    let empty = CString::new(empty.to_str().unwrap()).unwrap();
    let mut broker = Broker::new(1);
    let store = broker.add_store(open_store(&empty, None));
    let prepared = broker
        .prepare(11, store, Some(&dictionary()), c"utf-8")
        .unwrap();
    assert!(broker.publish(prepared, "disabled", disabled_services()));
    assert!(broker.hello(1));
    broker.connect(1, 11).unwrap();
    broker.keys("Kanji");
    let selecting = broker.exchange_with(1, Op::Key, u32::from(b' '), 0);
    assert_eq!(
        selecting.candidates.first().map(String::as_str),
        Some("漢字")
    );

    let failure = broker.prepare(12, store, Some(&dictionary()), c"bad");
    assert!(matches!(failure, Err(Some(error)) if !error.is_empty()));
    let unknown_store = broker.prepare(12, ptr::null(), None, c"utf-8");
    assert_eq!(unknown_store, Err(None));
}

#[test]
fn publish_without_services_needs_an_existing_key() {
    let mut broker = Broker::new(1);
    let store = broker.add_store(open_store(&dictionary(), None));
    let prepared = broker.prepare(11, store, None, c"utf-8").unwrap();
    assert!(!broker.publish(prepared, "unknown", ptr::null_mut()));
    unsafe {
        assert_eq!(
            tgskk_broker_core_has_services(broker.core(), Bytes::from("unknown")),
            0
        );
        assert_eq!(tgskk_broker_core_has_engine(broker.core(), 11), 0);
    }
}

#[test]
fn flush_requests_save_the_learning() {
    let directory = tempfile::tempdir().unwrap();
    let (path, user) = user_dictionary(&directory);
    let (mut broker, _) = writable(&user);

    let ready = broker.exchange(Op::Hello);
    assert_eq!((ready.persistence, ready.error.as_str()), (SAVED, ""));
    learn(&mut broker);
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let flushed = broker.exchange(Op::Flush);
        assert_eq!(flushed.error, "");
        if flushed.persistence == SAVED {
            break;
        }
        assert!(Instant::now() < deadline, "Flush did not save the learning");
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(learned(&path));
}

#[test]
fn tick_saves_the_learning_a_second_after_the_last_key() {
    let directory = tempfile::tempdir().unwrap();
    let (path, user) = user_dictionary(&directory);
    let (mut broker, _) = writable(&user);
    learn(&mut broker);

    let deadline = Instant::now() + Duration::from_secs(10);
    let mut now = KEY_TIME + 1_000;
    loop {
        unsafe { tgskk_broker_core_tick(broker.core_mut(), now) };
        if broker.exchange(Op::Status).persistence == SAVED {
            break;
        }
        assert!(Instant::now() < deadline, "tick did not save the learning");
        std::thread::sleep(Duration::from_millis(10));
        now += 1_000;
    }
    assert!(learned(&path));
}

#[test]
fn a_store_with_unsaved_learning_outlives_its_last_engine() {
    let directory = tempfile::tempdir().unwrap();
    let (path, user) = user_dictionary(&directory);
    let (mut broker, first) = writable(&user);
    learn(&mut broker);
    let second = broker.add_store(open_store(&dictionary(), None));
    broker.publish_store(12, second, ptr::null_mut());
    unsafe {
        tgskk_broker_core_remove(broker.core_mut(), 1);
        // Within a second of the last key, so the save has not started.
        tgskk_broker_core_tick(broker.core_mut(), KEY_TIME + 500);
        assert_ne!(
            tgskk_broker_core_has_store(broker.core(), first),
            0,
            "unsaved learning was dropped"
        );
    }
    // A started save writes on another thread; give one a moment to show.
    std::thread::sleep(Duration::from_millis(200));
    assert!(!learned(&path), "saved within a second of the last key");

    flush(&broker, KEY_TIME + 600);
    unsafe {
        tgskk_broker_core_tick(broker.core_mut(), KEY_TIME + 700);
        assert_eq!(tgskk_broker_core_has_store(broker.core(), first), 0);
    }
    assert!(learned(&path));
}

#[test]
fn the_service_diagnostic_comes_before_the_dictionary_one() {
    let services = unsafe { tgskk_broker_services_new(1, ptr::null(), ptr::null()) };
    let mut broker = Broker::new(1);
    connect_store(&mut broker, open_store(&dictionary(), None), services);
    let ready = broker.exchange(Op::Hello);
    assert!(!ready.failed);
    assert!(
        ready.error.contains("AI worker or model is unavailable"),
        "{}",
        ready.error
    );
}

#[test]
fn a_connected_input_looks_up_missing_words_on_the_services_server() {
    // The server never answers, so the lookup is left pending.
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let services = disabled_services();
    let config = ServerConfig {
        helper: ptr::null(),
        host: c"127.0.0.1".as_ptr(),
        encoding: c"utf-8".as_ptr(),
        server_kind: 2,
        port: listener.local_addr().unwrap().port(),
    };
    assert_ne!(
        unsafe { tgskk_broker_services_open_server(services, &raw const config) },
        0
    );
    let mut broker = Broker::new(1);
    connect_store(&mut broker, open_store(&dictionary(), None), services);
    broker.request.permissions = ACTIVE | NETWORK;
    broker.keys("Hoge");
    let lookup = broker.exchange_with(1, Op::Key, u32::from(b' '), 0);
    assert!(!lookup.failed, "{}", lookup.error);
    assert_ne!(lookup.flags & LOOKUP_PENDING, 0, "{lookup:?}");
}

#[test]
fn reload_errors_are_kept_per_fingerprint() {
    let mut broker = Broker::new(1);
    unsafe {
        assert!(tgskk_broker_core_reload_error(broker.core(), 11, 0).is_null());
        tgskk_broker_core_reload_failed(broker.core_mut(), 11, 0, c"broken".as_ptr());
        assert_eq!(
            text(tgskk_broker_core_reload_error(broker.core(), 11, 1)),
            "broken"
        );
        assert!(tgskk_broker_core_reload_error(broker.core(), 12, 1).is_null());
    }
}

#[test]
fn failure_and_deferred_frames_carry_their_sequence() {
    let failure = decode(unsafe { tgskk_broker_core_failure(7, 3, c"broken".as_ptr()) });
    assert!(failure.failed);
    assert_eq!((failure.epoch, failure.sequence), (7, 3));
    assert_eq!(failure.error, "broken");
    let deferred = decode(tgskk_broker_core_deferred(7, 4));
    assert_eq!(deferred.flags, RELOAD_DEFERRED);
    assert_eq!(deferred.sequence, 4);
}
