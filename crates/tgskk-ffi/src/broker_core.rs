use std::{
    cell::RefCell,
    ffi::{CStr, CString, c_char},
    panic::{AssertUnwindSafe, catch_unwind},
    ptr,
    rc::{Rc, Weak},
};

use tgskk_frontend::{
    broker_inputs::BrokerInputs,
    broker_protocol::{ACTIVE, AI, MODE_COUNT, Op, Request, Snapshot},
    broker_settings::{ReloadBackoff, fingerprint},
};

use super::{
    Contained, TgskkRuntime, TgskkSession,
    broker_dictionaries::TgskkBrokerDictionaries,
    broker_protocol::{
        Bytes, FAILED_FRAME, Frame, RequestView, candidate_page, input_snapshot, own_frame,
    },
    broker_services::TgskkBrokerServices,
    persistence::TgskkSaver,
    report, runtime_with_dictionary,
};

struct PreparedEngine {
    alternate: Option<Contained<TgskkRuntime>>,
    store: Rc<TgskkBrokerDictionaries>,
    fingerprint: u64,
    inline_candidates: u32,
}

struct Services {
    key: Vec<u8>,
    resources: RefCell<Box<TgskkBrokerServices>>,
}

struct Engine {
    dictionary: PreparedEngine,
    services: Rc<Services>,
}

struct Session {
    input: Contained<TgskkSession>,
    engine: Rc<Engine>,
}

struct TgskkBrokerCore {
    inputs: BrokerInputs<Session>,
    warm_engine: Option<Rc<Engine>>,
    engines: Vec<Weak<Engine>>,
    stores: Vec<Rc<TgskkBrokerDictionaries>>,
    backoff: ReloadBackoff,
    epoch: u64,
    last_key: u64,
}

impl TgskkBrokerCore {
    fn engine(&self, fingerprint: u64) -> Option<Rc<Engine>> {
        self.engines
            .iter()
            .filter_map(Weak::upgrade)
            .find(|engine| engine.dictionary.fingerprint == fingerprint)
    }

    fn services(&self, key: &[u8]) -> Option<Rc<Services>> {
        self.engines
            .iter()
            .filter_map(Weak::upgrade)
            .find(|engine| engine.services.key == key)
            .map(|engine| engine.services.clone())
    }

    fn store(&self, token: *const TgskkBrokerDictionaries) -> Option<&Rc<TgskkBrokerDictionaries>> {
        self.stores.iter().find(|store| Rc::as_ptr(store) == token)
    }
}

fn save(stores: &[Rc<TgskkBrokerDictionaries>], force: bool, last_key: u64, now: u64) {
    for store in stores {
        store.save(force, last_key, now);
    }
}

/// The input `id` when it was built for the request's configuration and is
/// not poisoned.
fn usable_session<'a>(
    inputs: &'a mut BrokerInputs<Session>,
    id: u64,
    request: &Request<'_>,
) -> Result<&'a mut Session, &'static CStr> {
    let session = inputs.get_mut(id).ok_or(c"Session is not initialized")?;
    if session.engine.dictionary.fingerprint != request.fingerprint {
        return Err(c"Session configuration mismatch");
    }
    if session.input.poisoned {
        return Err(c"Invalid input session");
    }
    Ok(session)
}

#[unsafe(no_mangle)]
extern "C" fn tgskk_broker_core_new(epoch: u64) -> *mut TgskkBrokerCore {
    Box::into_raw(Box::new(TgskkBrokerCore {
        inputs: BrokerInputs::default(),
        warm_engine: None,
        engines: Vec::new(),
        stores: Vec::new(),
        backoff: ReloadBackoff::default(),
        epoch,
        last_key: 0,
    }))
}

#[unsafe(no_mangle)]
unsafe extern "C" fn tgskk_broker_core_free(core: *mut TgskkBrokerCore) {
    if !core.is_null() {
        drop(unsafe { Box::from_raw(core) });
    }
}

#[unsafe(no_mangle)]
unsafe extern "C" fn tgskk_broker_settings_fingerprint(configuration: Bytes) -> u64 {
    fingerprint(unsafe { configuration.slice() }.unwrap_or_default())
}

#[unsafe(no_mangle)]
unsafe extern "C" fn tgskk_broker_core_has_engine(core: &TgskkBrokerCore, fingerprint: u64) -> u8 {
    u8::from(core.engine(fingerprint).is_some())
}

#[unsafe(no_mangle)]
unsafe extern "C" fn tgskk_broker_core_reload_error(
    core: &TgskkBrokerCore,
    fingerprint: u64,
    now: u64,
) -> *const c_char {
    core.backoff
        .error(fingerprint, now)
        .map_or(ptr::null(), CStr::as_ptr)
}

#[unsafe(no_mangle)]
unsafe extern "C" fn tgskk_broker_core_reload_failed(
    core: &mut TgskkBrokerCore,
    fingerprint: u64,
    now: u64,
    error: *const c_char,
) {
    core.backoff
        .record(fingerprint, now, unsafe { CStr::from_ptr(error) });
}

#[unsafe(no_mangle)]
unsafe extern "C" fn tgskk_broker_core_check_reload(
    core: &TgskkBrokerCore,
    requested: u64,
    actual: u64,
    loads_dictionary: u8,
) -> u32 {
    if requested != actual {
        return 1;
    }
    if loads_dictionary == 0 {
        return 0;
    }
    if core
        .inputs
        .any(|session| session.input.poisoned || !session.input.preedit.as_bytes().is_empty())
    {
        return 2;
    }
    3
}

#[unsafe(no_mangle)]
unsafe extern "C" fn tgskk_broker_core_add_store(
    core: &mut TgskkBrokerCore,
    store: *mut TgskkBrokerDictionaries,
) -> *const TgskkBrokerDictionaries {
    let store = Rc::from(unsafe { Box::from_raw(store) });
    let token = Rc::as_ptr(&store);
    core.stores.push(store);
    token
}

#[unsafe(no_mangle)]
unsafe extern "C" fn tgskk_broker_core_has_store(
    core: &TgskkBrokerCore,
    token: *const TgskkBrokerDictionaries,
) -> u8 {
    u8::from(core.store(token).is_some())
}

#[unsafe(no_mangle)]
unsafe extern "C" fn tgskk_broker_core_prepare_engine(
    core: &TgskkBrokerCore,
    fingerprint: u64,
    inline_candidates: u32,
    store: *const TgskkBrokerDictionaries,
    dictionary: *const c_char,
    encoding: *const c_char,
    error: *mut *mut c_char,
) -> *mut PreparedEngine {
    let Some(store) = core.store(store) else {
        return ptr::null_mut();
    };
    let alternate = if dictionary.is_null() {
        None
    } else {
        let Some(runtime) = (unsafe {
            report(error, || {
                runtime_with_dictionary(store.runtime(), dictionary, encoding)
            })
        }) else {
            return ptr::null_mut();
        };
        Some(Contained::new(runtime))
    };
    Box::into_raw(Box::new(PreparedEngine {
        alternate,
        store: store.clone(),
        fingerprint,
        inline_candidates,
    }))
}

#[unsafe(no_mangle)]
unsafe extern "C" fn tgskk_broker_core_free_engine(engine: *mut PreparedEngine) {
    if !engine.is_null() {
        drop(unsafe { Box::from_raw(engine) });
    }
}

#[unsafe(no_mangle)]
unsafe extern "C" fn tgskk_broker_core_has_services(core: &TgskkBrokerCore, key: Bytes) -> u8 {
    u8::from(
        core.services(unsafe { key.slice() }.unwrap_or_default())
            .is_some(),
    )
}

#[unsafe(no_mangle)]
unsafe extern "C" fn tgskk_broker_core_publish(
    core: &mut TgskkBrokerCore,
    dictionary: *mut PreparedEngine,
    key: Bytes,
    services: *mut TgskkBrokerServices,
) -> u8 {
    let key = unsafe { key.slice() }.unwrap_or_default();
    let dictionary = *unsafe { Box::from_raw(dictionary) };
    let services = if services.is_null() {
        let Some(existing) = core.services(key) else {
            return 0;
        };
        existing
    } else {
        Rc::new(Services {
            key: key.to_vec(),
            resources: RefCell::new(unsafe { Box::from_raw(services) }),
        })
    };
    let engine = Rc::new(Engine {
        dictionary,
        services,
    });
    core.engines.push(Rc::downgrade(&engine));
    core.warm_engine = Some(engine);
    1
}

#[unsafe(no_mangle)]
unsafe extern "C" fn tgskk_broker_core_remove(core: &mut TgskkBrokerCore, id: u64) {
    core.inputs.remove(id);
}

#[unsafe(no_mangle)]
unsafe extern "C" fn tgskk_broker_core_tick(core: &mut TgskkBrokerCore, now: u64) {
    save(&core.stores, false, core.last_key, now);
    core.engines.retain(|engine| engine.strong_count() != 0);
    core.stores.retain(|store| {
        Rc::strong_count(store) != 1 || !store.saver().is_none_or(|saver| saver.can_release())
    });
}

#[unsafe(no_mangle)]
unsafe extern "C" fn tgskk_broker_core_flush(core: &TgskkBrokerCore, now: u64) -> u8 {
    save(&core.stores, true, core.last_key, now);
    u8::from(
        core.stores
            .iter()
            .all(|store| store.saver().is_none_or(|saver| saver.idle())),
    )
}

#[unsafe(no_mangle)]
unsafe extern "C" fn tgskk_broker_core_validate_hello(
    core: &TgskkBrokerCore,
    id: u64,
    request: &RequestView,
) -> u8 {
    u8::from(unsafe { request.request() }.is_ok_and(|request| {
        request.op == Op::Hello
            && core.inputs.get(id).is_none()
            && request.sequence == 1
            && request.permissions == 0
            && request.context.is_empty()
            && request.right.is_empty()
    }))
}

#[unsafe(no_mangle)]
unsafe extern "C" fn tgskk_broker_core_connect(
    core: &mut TgskkBrokerCore,
    id: u64,
    fingerprint: u64,
    error: *mut *mut c_char,
) -> u8 {
    let Some(engine) = core.engine(fingerprint) else {
        return 0;
    };
    let runtime = engine
        .dictionary
        .alternate
        .as_deref()
        .unwrap_or_else(|| engine.dictionary.store.runtime());
    let Some(mut input) = (unsafe { report(error, || TgskkSession::open(runtime)) }) else {
        return 0;
    };
    engine.services.resources.borrow().attach(&mut input);
    input.set_defer_missing(true);
    let input = Contained::new(input);
    u8::from(core.inputs.insert(id, || Session { input, engine }))
}

#[unsafe(no_mangle)]
unsafe extern "C" fn tgskk_broker_core_begin_key(
    core: &mut TgskkBrokerCore,
    id: u64,
    request: &RequestView,
    now: u64,
) -> *const c_char {
    let Ok(request) = (unsafe { request.request() }) else {
        return c"Invalid broker request".as_ptr();
    };
    let Err(error) = catch_unwind(AssertUnwindSafe(|| -> Result<(), &CStr> {
        // Checked before anything changes: a rejected request neither counts as
        // a key nor clears the previous input's context.
        usable_session(&mut core.inputs, id, &request)?;
        core.last_key = now;
        let activation = core.inputs.key(id).ok_or(c"Session is not initialized")?;
        if let Some(previous) = activation.previous.and_then(|id| core.inputs.get_mut(id)) {
            previous.input.set_context("", "", false);
        }
        let active = request.permissions & ACTIVE != 0;
        if active && (request.context.contains('\0') || request.right.contains('\0')) {
            return Err(c"Invalid broker context");
        }
        let enabled = active && request.permissions & AI != 0;
        let (left, right) = if enabled {
            (request.context, request.right)
        } else {
            ("", "")
        };
        let input = core
            .inputs
            .get_mut(id)
            .ok_or(c"Session is not initialized")?;
        input.input.set_context(left, right, enabled);
        Ok(())
    }))
    .unwrap_or(Err(c"Rust panic in broker key setup")) else {
        return ptr::null();
    };
    error.as_ptr()
}

#[repr(C)]
#[derive(Clone, Copy)]
struct KeyResult {
    succeeded: u8,
    network: u8,
    continues_lookup: u8,
}

#[unsafe(no_mangle)]
unsafe extern "C" fn tgskk_broker_core_key(
    core: &mut TgskkBrokerCore,
    id: u64,
    request: &RequestView,
    now: u64,
) -> KeyResult {
    let failed = KeyResult {
        succeeded: 0,
        network: 0,
        continues_lookup: 0,
    };
    let Ok(request) = (unsafe { request.request() }) else {
        return failed;
    };
    let Some(session) = core.inputs.get_mut(id) else {
        return failed;
    };
    let input = &mut *session.input;
    let policy = input.broker.key_policy(
        request.permissions,
        request.argument,
        request.modifiers,
        now,
    );
    let continues_lookup = input
        .broker
        .continues_lookup(input.preedit.to_str().unwrap_or_default());
    input.set_network_allowed(policy.network);
    let succeeded = input
        .key(request.argument, policy.modifiers, false)
        .is_some();
    KeyResult {
        succeeded: u8::from(succeeded),
        network: u8::from(policy.network),
        continues_lookup: u8::from(continues_lookup),
    }
}

fn failure_frame(epoch: u64, sequence: u64, error: &CStr) -> Frame {
    let Ok(error) = error.to_str() else {
        return FAILED_FRAME;
    };
    Snapshot::failure(sequence, epoch, error)
        .encode()
        .map_or(FAILED_FRAME, own_frame)
}

#[unsafe(no_mangle)]
unsafe extern "C" fn tgskk_broker_core_failure(
    epoch: u64,
    sequence: u64,
    error: *const c_char,
) -> Frame {
    failure_frame(epoch, sequence, unsafe { CStr::from_ptr(error) })
}

#[unsafe(no_mangle)]
extern "C" fn tgskk_broker_core_deferred(epoch: u64, sequence: u64) -> Frame {
    Snapshot::deferred(sequence, epoch)
        .encode()
        .map_or(FAILED_FRAME, own_frame)
}

fn dispatch(
    core: &mut TgskkBrokerCore,
    id: u64,
    request: &Request<'_>,
    key: KeyResult,
    now: u64,
) -> Result<Frame, CString> {
    let (epoch, last_key, processed_keys) =
        (core.epoch, core.last_key, core.inputs.processed_keys());
    // A failed Key still advances the generation and clears its pending lookup.
    let session = if request.op == Op::Key {
        core.inputs
            .get_mut(id)
            .ok_or(c"Session is not initialized")?
    } else {
        usable_session(&mut core.inputs, id, request)?
    };
    let input = &mut *session.input;
    match request.op {
        Op::Hello | Op::Status => {}
        Op::Key => {
            let reading = (key.succeeded != 0
                && key.network != 0
                && !input.poisoned
                && input.lookup_pending.get())
            .then(|| input.preedit.to_str().ok())
            .flatten();
            input
                .broker
                .finish_key(key.continues_lookup != 0, reading, now);
            if key.succeeded == 0 {
                return Err(input.error.clone());
            }
        }
        Op::Choose | Op::Select => {
            let selected = input
                .broker_select(
                    request.generation,
                    request.argument as usize,
                    request.op == Op::Select,
                )
                .ok_or(c"Stale candidate selection")?;
            if !selected {
                return Err(input.error.clone());
            }
        }
        Op::Reset | Op::Mode => {
            let mode = u8::try_from(request.argument)
                .ok()
                .filter(|&mode| u32::from(mode) < MODE_COUNT);
            let mode = if request.op == Op::Mode {
                Some(mode.ok_or(c"Invalid input mode")?)
            } else {
                None
            };
            if !input.reset_or_set_mode(mode) {
                return Err(input.error.clone());
            }
        }
        Op::Flush => save(&core.stores, true, last_key, now),
    }
    let page = candidate_page(input, session.engine.dictionary.inline_candidates)?;
    let eligibility = input.eligibility();
    let input = &*session.input;
    let Some(mut view) = input_snapshot(input, request.sequence, epoch, request.op, page) else {
        return Ok(FAILED_FRAME);
    };
    let Some(eligibility) = eligibility else {
        view.failed = true;
        view.error = input.error.to_str().unwrap_or_default();
        return Ok(view.encode().map_or(FAILED_FRAME, own_frame));
    };
    view.eligibility = eligibility;
    let mut services = session.engine.services.resources.borrow_mut();
    let (ai, service_error) = services.status();
    let store = &session.engine.dictionary.store;
    let saver = store.saver();
    let (persistence, save_error) = saver.as_deref().map_or((3, c""), TgskkSaver::broker_status);
    let diagnostic = [save_error, service_error, store.diagnostic()]
        .into_iter()
        .find(|error| !error.is_empty())
        .unwrap_or(c"");
    view.processed_keys = processed_keys;
    view.ai = ai;
    view.persistence = persistence;
    let Ok(diagnostic) = diagnostic.to_str() else {
        return Ok(FAILED_FRAME);
    };
    view.error = diagnostic;
    Ok(view.encode().map_or(FAILED_FRAME, own_frame))
}

#[unsafe(no_mangle)]
unsafe extern "C" fn tgskk_broker_core_reply(
    core: &mut TgskkBrokerCore,
    id: u64,
    request: &RequestView,
    key: KeyResult,
    now: u64,
) -> Frame {
    let Ok(request) = (unsafe { request.request() }) else {
        return FAILED_FRAME;
    };
    let epoch = core.epoch;
    match catch_unwind(AssertUnwindSafe(|| dispatch(core, id, &request, key, now))) {
        Ok(Ok(frame)) => frame,
        Ok(Err(error)) => failure_frame(epoch, request.sequence, &error),
        Err(_) => FAILED_FRAME,
    }
}

#[cfg(test)]
mod tests;
