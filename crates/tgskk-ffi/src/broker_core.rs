use std::{
    cell::RefCell,
    ffi::{CStr, CString, c_char},
    panic::{AssertUnwindSafe, catch_unwind},
    ptr::{self, NonNull},
    rc::{Rc, Weak},
};

use tgskk_frontend::{
    broker_inputs::BrokerInputs,
    broker_protocol::{ACTIVE, AI, Op, Request, Snapshot},
    broker_settings::{ReloadBackoff, fingerprint},
};

use super::{
    TgskkRuntime, TgskkSession,
    broker_dictionaries::{
        TgskkBrokerDictionaries, tgskk_broker_dictionaries_diagnostic,
        tgskk_broker_dictionaries_runtime, tgskk_broker_dictionaries_saver,
    },
    broker_protocol::{
        Bytes, FAILED_FRAME, Frame, RequestView, candidate_page, input_snapshot, own_frame,
    },
    broker_services::{
        TgskkBrokerServices, tgskk_broker_services_attach, tgskk_broker_services_status,
    },
    broker_session::{fill_session_eligibility, reset_or_set_mode, select},
    persistence::{
        tgskk_broker_save_can_release, tgskk_broker_save_status, tgskk_broker_save_tick,
        tgskk_saver_idle,
    },
    skkserv::tgskk_session_network_allowed,
    tgskk_runtime_free, tgskk_runtime_with_dictionary, tgskk_session_context,
    tgskk_session_defer_missing, tgskk_session_error, tgskk_session_free, tgskk_session_key,
    tgskk_session_new, tgskk_session_view,
};

struct AlternateDictionary(NonNull<TgskkRuntime>);

impl Drop for AlternateDictionary {
    fn drop(&mut self) {
        unsafe { tgskk_runtime_free(self.0.as_ptr()) };
    }
}

struct PreparedEngine {
    alternate: Option<AlternateDictionary>,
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

struct OwnedSession(NonNull<TgskkSession>);

impl Drop for OwnedSession {
    fn drop(&mut self) {
        unsafe { tgskk_session_free(self.0.as_ptr()) };
    }
}

struct Session {
    input: OwnedSession,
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

    fn save(&self, force: bool, now: u64) {
        for store in &self.stores {
            unsafe {
                tgskk_broker_save_tick(
                    tgskk_broker_dictionaries_saver(Rc::as_ptr(store)),
                    u8::from(force),
                    self.last_key,
                    now,
                );
            }
        }
    }

    fn session(&self, id: u64, request: &Request<'_>) -> Result<&Session, &'static CStr> {
        let session = self.inputs.get(id).ok_or(c"Session is not initialized")?;
        if session.engine.dictionary.fingerprint != request.fingerprint {
            return Err(c"Session configuration mismatch");
        }
        if unsafe { tgskk_session_view(session.input.0.as_ptr()) }.is_null() {
            return Err(c"Invalid input session");
        }
        Ok(session)
    }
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
    if core.inputs.any(|session| {
        let input = unsafe { session.input.0.as_ref() };
        input.poisoned || !input.preedit.as_bytes().is_empty()
    }) {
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
        let runtime = unsafe {
            tgskk_runtime_with_dictionary(
                tgskk_broker_dictionaries_runtime(Rc::as_ptr(store)),
                dictionary,
                encoding,
                error,
            )
        };
        let Some(runtime) = NonNull::new(runtime) else {
            return ptr::null_mut();
        };
        Some(AlternateDictionary(runtime))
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
    core.save(false, now);
    core.engines.retain(|engine| engine.strong_count() != 0);
    core.stores.retain(|store| {
        Rc::strong_count(store) != 1
            || unsafe {
                tgskk_broker_save_can_release(tgskk_broker_dictionaries_saver(Rc::as_ptr(store)))
                    == 0
            }
    });
}

#[unsafe(no_mangle)]
unsafe extern "C" fn tgskk_broker_core_flush(core: &TgskkBrokerCore, now: u64) -> u8 {
    core.save(true, now);
    u8::from(core.stores.iter().all(|store| {
        let saver = unsafe { tgskk_broker_dictionaries_saver(Rc::as_ptr(store)) };
        saver.is_null() || unsafe { tgskk_saver_idle(saver) != 0 }
    }))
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
    let runtime = engine.dictionary.alternate.as_ref().map_or_else(
        || unsafe { tgskk_broker_dictionaries_runtime(Rc::as_ptr(&engine.dictionary.store)) },
        |alternate| alternate.0.as_ptr(),
    );
    let input = unsafe { tgskk_session_new(runtime, error) };
    let Some(input) = NonNull::new(input).map(OwnedSession) else {
        return 0;
    };
    unsafe {
        tgskk_broker_services_attach(
            &raw const **engine.services.resources.borrow(),
            input.0.as_ptr(),
        );
        tgskk_session_defer_missing(input.0.as_ptr(), 1);
    }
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
        let input = core.session(id, &request)?.input.0.as_ptr();
        core.last_key = now;
        let activation = core.inputs.key(id).ok_or(c"Session is not initialized")?;
        if let Some(previous) = activation.previous.and_then(|id| core.inputs.get(id)) {
            unsafe {
                tgskk_session_context(previous.input.0.as_ptr(), c"".as_ptr(), c"".as_ptr(), 0);
            }
        }
        let active = request.permissions & ACTIVE != 0;
        let (left, right) = if active {
            (
                CString::new(request.context).map_err(|_| c"Invalid broker context")?,
                CString::new(request.right).map_err(|_| c"Invalid broker context")?,
            )
        } else {
            (CString::default(), CString::default())
        };
        unsafe {
            tgskk_session_context(
                input,
                left.as_ptr(),
                right.as_ptr(),
                u8::from(active && request.permissions & AI != 0),
            );
        }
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
    let input = session.input.0.as_ptr();
    let (policy, continues_lookup) = {
        let input = unsafe { &*input };
        (
            input.broker.key_policy(
                request.permissions,
                request.argument,
                request.modifiers,
                now,
            ),
            input
                .broker
                .continues_lookup(input.preedit.to_str().unwrap_or_default()),
        )
    };
    unsafe { tgskk_session_network_allowed(input, u8::from(policy.network)) };
    let succeeded =
        !unsafe { tgskk_session_key(input, request.argument, policy.modifiers, 0) }.is_null();
    KeyResult {
        succeeded: u8::from(succeeded),
        network: u8::from(policy.network),
        continues_lookup: u8::from(continues_lookup),
    }
}

#[unsafe(no_mangle)]
unsafe extern "C" fn tgskk_broker_core_failure(
    epoch: u64,
    sequence: u64,
    error: *const c_char,
) -> Frame {
    let Ok(error) = unsafe { CStr::from_ptr(error) }.to_str() else {
        return FAILED_FRAME;
    };
    Snapshot::failure(sequence, epoch, error)
        .encode()
        .map_or(FAILED_FRAME, own_frame)
}

#[unsafe(no_mangle)]
extern "C" fn tgskk_broker_core_deferred(epoch: u64, sequence: u64) -> Frame {
    Snapshot::deferred(sequence, epoch)
        .encode()
        .map_or(FAILED_FRAME, own_frame)
}

fn session_error(input: *mut TgskkSession) -> CString {
    unsafe { CStr::from_ptr(tgskk_session_error(input)) }.into()
}

fn dispatch(
    core: &TgskkBrokerCore,
    id: u64,
    request: &Request<'_>,
    key: KeyResult,
    now: u64,
) -> Result<Frame, CString> {
    // A failed Key still advances the generation and clears its pending lookup.
    let session = if request.op == Op::Key {
        core.inputs.get(id).ok_or(c"Session is not initialized")?
    } else {
        core.session(id, request)?
    };
    let input = session.input.0.as_ptr();
    match request.op {
        Op::Hello | Op::Status => {}
        Op::Key => {
            let input = unsafe { &mut *input };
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
                return Err(session_error(input));
            }
        }
        Op::Choose | Op::Select => {
            let mut view = ptr::null();
            let valid = unsafe {
                select(
                    input,
                    request.generation,
                    request.argument as usize,
                    u8::from(request.op == Op::Select),
                    &raw mut view,
                )
            };
            if valid == 0 {
                return Err(c"Stale candidate selection".into());
            }
            if view.is_null() {
                return Err(session_error(input));
            }
        }
        Op::Reset | Op::Mode => {
            let mode = u8::try_from(request.argument)
                .ok()
                .filter(|mode| *mode <= 4);
            let set_mode = request.op == Op::Mode;
            if set_mode && mode.is_none() {
                return Err(c"Invalid input mode".into());
            }
            if unsafe { reset_or_set_mode(input, u8::from(set_mode), mode.unwrap_or_default()) }
                .is_null()
            {
                return Err(session_error(input));
            }
        }
        Op::Flush => core.save(true, now),
    }
    let page = candidate_page(
        unsafe { &*input },
        session.engine.dictionary.inline_candidates,
    )?;
    let mut eligibility = [0; 32];
    let valid = unsafe { fill_session_eligibility(input, &raw mut eligibility) } != 0;
    let input = unsafe { &*input };
    let Some(mut view) = input_snapshot(input, request.sequence, core.epoch, request.op, page)
    else {
        return Ok(FAILED_FRAME);
    };
    view.eligibility = eligibility;
    if !valid {
        view.failed = true;
        view.error = input.error.to_str().unwrap_or_default();
        return Ok(view.encode().map_or(FAILED_FRAME, own_frame));
    }
    let mut services = session.engine.services.resources.borrow_mut();
    let services = unsafe { tgskk_broker_services_status(&raw mut **services) };
    let store = Rc::as_ptr(&session.engine.dictionary.store);
    let save = unsafe { tgskk_broker_save_status(tgskk_broker_dictionaries_saver(store)) };
    let diagnostic = unsafe {
        [
            save.error,
            services.diagnostic,
            tgskk_broker_dictionaries_diagnostic(store),
        ]
        .map(|error| CStr::from_ptr(error))
        .into_iter()
        .find(|error| !error.is_empty())
        .unwrap_or(c"")
    };
    view.processed_keys = core.inputs.processed_keys();
    view.ai = services.ai;
    view.persistence = save.status;
    let Ok(diagnostic) = diagnostic.to_str() else {
        return Ok(FAILED_FRAME);
    };
    view.error = diagnostic;
    Ok(view.encode().map_or(FAILED_FRAME, own_frame))
}

#[unsafe(no_mangle)]
unsafe extern "C" fn tgskk_broker_core_reply(
    core: &TgskkBrokerCore,
    id: u64,
    request: &RequestView,
    key: KeyResult,
    now: u64,
) -> Frame {
    let Ok(request) = (unsafe { request.request() }) else {
        return FAILED_FRAME;
    };
    match catch_unwind(AssertUnwindSafe(|| dispatch(core, id, &request, key, now))) {
        Ok(Ok(frame)) => frame,
        Ok(Err(error)) => unsafe {
            tgskk_broker_core_failure(core.epoch, request.sequence, error.as_ptr())
        },
        Err(_) => FAILED_FRAME,
    }
}

#[cfg(test)]
mod tests;
