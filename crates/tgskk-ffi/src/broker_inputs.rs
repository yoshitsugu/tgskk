use std::ptr::{self, NonNull};

use tgskk_frontend::broker_inputs::BrokerInputs;

use super::{TgskkSession, tgskk_session_context, tgskk_session_free};

struct OwnedSession(NonNull<TgskkSession>);

impl Drop for OwnedSession {
    fn drop(&mut self) {
        unsafe { tgskk_session_free(self.0.as_ptr()) };
    }
}

struct TgskkBrokerInputs(BrokerInputs<OwnedSession>);

#[unsafe(no_mangle)]
extern "C" fn tgskk_broker_inputs_new() -> *mut TgskkBrokerInputs {
    Box::into_raw(Box::new(TgskkBrokerInputs(BrokerInputs::default())))
}

#[unsafe(no_mangle)]
unsafe extern "C" fn tgskk_broker_inputs_free(inputs: *mut TgskkBrokerInputs) {
    if !inputs.is_null() {
        drop(unsafe { Box::from_raw(inputs) });
    }
}

#[unsafe(no_mangle)]
unsafe extern "C" fn tgskk_broker_inputs_adopt(
    inputs: *mut TgskkBrokerInputs,
    client_id: u64,
    session: *mut TgskkSession,
) -> u8 {
    let Some(inputs) = (unsafe { inputs.as_mut() }) else {
        return 0;
    };
    let Some(session) = NonNull::new(session) else {
        return 0;
    };
    u8::from(inputs.0.insert(client_id, || OwnedSession(session)))
}

#[unsafe(no_mangle)]
unsafe extern "C" fn tgskk_broker_inputs_remove(inputs: *mut TgskkBrokerInputs, client_id: u64) {
    if let Some(inputs) = unsafe { inputs.as_mut() } {
        inputs.0.remove(client_id);
    }
}

#[unsafe(no_mangle)]
unsafe extern "C" fn tgskk_broker_inputs_composing(inputs: *const TgskkBrokerInputs) -> u8 {
    u8::from(unsafe { inputs.as_ref() }.is_some_and(|inputs| {
        inputs.0.any(|session| {
            let session = unsafe { session.0.as_ref() };
            session.poisoned || !session.preedit.as_bytes().is_empty()
        })
    }))
}

#[unsafe(no_mangle)]
unsafe extern "C" fn tgskk_broker_inputs_get(
    inputs: *mut TgskkBrokerInputs,
    client_id: u64,
) -> *mut TgskkSession {
    unsafe { inputs.as_mut() }
        .and_then(|inputs| inputs.0.get_mut(client_id))
        .map_or(ptr::null_mut(), |session| session.0.as_ptr())
}

#[unsafe(no_mangle)]
unsafe extern "C" fn tgskk_broker_inputs_key(
    inputs: *mut TgskkBrokerInputs,
    client_id: u64,
) -> *mut TgskkSession {
    let Some(inputs) = (unsafe { inputs.as_mut() }) else {
        return ptr::null_mut();
    };
    let Some(activation) = inputs.0.key(client_id) else {
        return ptr::null_mut();
    };
    if let Some(previous) = activation.previous.and_then(|id| inputs.0.get_mut(id)) {
        unsafe { tgskk_session_context(previous.0.as_ptr(), c"".as_ptr(), c"".as_ptr(), 0) };
    }
    inputs
        .0
        .get_mut(client_id)
        .map_or(ptr::null_mut(), |session| session.0.as_ptr())
}

#[unsafe(no_mangle)]
unsafe extern "C" fn tgskk_broker_inputs_processed_keys(inputs: *const TgskkBrokerInputs) -> u64 {
    unsafe { inputs.as_ref() }.map_or(0, |inputs| inputs.0.processed_keys())
}
