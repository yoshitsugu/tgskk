use std::ffi::{CStr, c_char};

use tgskk_frontend::broker_client::{
    Reconnect, classify_reply, mode_from_label, permissions, runs_locally_after_reload,
};
use tgskk_frontend::broker_protocol::Op;

pub(super) struct TgskkBrokerReconnect(Reconnect);

#[unsafe(no_mangle)]
extern "C" fn tgskk_broker_classify_reply(
    sequence: u64,
    epoch: u64,
    reply_sequence: u64,
    reply_epoch: u64,
    flags: u32,
    failed: u8,
) -> u32 {
    classify_reply(
        sequence,
        epoch,
        reply_sequence,
        reply_epoch,
        flags,
        failed != 0,
    ) as u32
}

#[unsafe(no_mangle)]
extern "C" fn tgskk_broker_runs_locally_after_reload(op: u32, idle: u8) -> u8 {
    u8::from(Op::try_from(op).is_ok_and(|op| runs_locally_after_reload(op, idle != 0)))
}

#[unsafe(no_mangle)]
extern "C" fn tgskk_broker_permissions(ai: u8, network: u8) -> u32 {
    permissions(ai != 0, network != 0)
}

#[unsafe(no_mangle)]
unsafe extern "C" fn tgskk_broker_mode_from_label(label: *const c_char) -> u8 {
    if label.is_null() {
        return 0;
    }
    mode_from_label(unsafe { CStr::from_ptr(label) }.to_bytes())
}

#[unsafe(no_mangle)]
extern "C" fn tgskk_broker_reconnect_new() -> *mut TgskkBrokerReconnect {
    Box::into_raw(Box::new(TgskkBrokerReconnect(Reconnect::default())))
}

#[unsafe(no_mangle)]
unsafe extern "C" fn tgskk_broker_reconnect_free(reconnect: *mut TgskkBrokerReconnect) {
    if !reconnect.is_null() {
        drop(unsafe { Box::from_raw(reconnect) });
    }
}

#[unsafe(no_mangle)]
unsafe extern "C" fn tgskk_broker_reconnect_started(reconnect: *mut TgskkBrokerReconnect) {
    if let Some(reconnect) = unsafe { reconnect.as_mut() } {
        reconnect.0.started();
    }
}

#[unsafe(no_mangle)]
unsafe extern "C" fn tgskk_broker_reconnect_recovered(reconnect: *mut TgskkBrokerReconnect) {
    if let Some(reconnect) = unsafe { reconnect.as_mut() } {
        reconnect.0.recovered();
    }
}

#[unsafe(no_mangle)]
unsafe extern "C" fn tgskk_broker_reconnect_retry_due(
    reconnect: *mut TgskkBrokerReconnect,
    now: u64,
) -> u8 {
    u8::from(unsafe { reconnect.as_mut() }.is_some_and(|reconnect| reconnect.0.retry_due(now)))
}

#[unsafe(no_mangle)]
unsafe extern "C" fn tgskk_broker_reconnect_refresh_due(
    reconnect: *mut TgskkBrokerReconnect,
    now: u64,
) -> u8 {
    u8::from(unsafe { reconnect.as_mut() }.is_some_and(|reconnect| reconnect.0.refresh_due(now)))
}

#[unsafe(no_mangle)]
unsafe extern "C" fn tgskk_broker_reconnect_may_try_settings(
    reconnect: *const TgskkBrokerReconnect,
    fingerprint: u64,
    now: u64,
) -> u8 {
    u8::from(
        unsafe { reconnect.as_ref() }
            .is_some_and(|reconnect| reconnect.0.may_try_settings(fingerprint, now)),
    )
}

#[unsafe(no_mangle)]
unsafe extern "C" fn tgskk_broker_reconnect_reject_settings(
    reconnect: *mut TgskkBrokerReconnect,
    fingerprint: u64,
    now: u64,
) {
    if let Some(reconnect) = unsafe { reconnect.as_mut() } {
        reconnect.0.reject_settings(fingerprint, now);
    }
}
