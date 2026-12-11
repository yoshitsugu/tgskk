use std::{
    ffi::{CString, c_char},
    ptr,
};

use super::{
    TgskkSession, TgskkZenz, report,
    skkserv::{
        TgskkSkkserv, tgskk_session_set_skkserv, tgskk_skkserv_custom_new, tgskk_skkserv_free,
        tgskk_skkserv_google_new, tgskk_skkserv_take_error,
    },
    tgskk_session_set_zenz, tgskk_zenz_free, tgskk_zenz_new, tgskk_zenz_status,
    tgskk_zenz_take_error,
};

#[repr(C)]
struct ServerConfig {
    helper: *const c_char,
    host: *const c_char,
    encoding: *const c_char,
    server_kind: u32,
    port: u16,
}

#[repr(C)]
pub(super) struct ServiceStatus {
    pub(super) ai: u32,
    pub(super) diagnostic: *const c_char,
}

pub(super) struct TgskkBrokerServices {
    ai: *mut TgskkZenz,
    server: *mut TgskkSkkserv,
    diagnostic: CString,
}

impl TgskkBrokerServices {
    unsafe fn take_diagnostic(&mut self, error: *mut c_char) {
        if !error.is_null() {
            self.diagnostic = unsafe { CString::from_raw(error) };
        }
    }
}

impl Drop for TgskkBrokerServices {
    fn drop(&mut self) {
        unsafe {
            tgskk_zenz_free(self.ai);
            tgskk_skkserv_free(self.server);
        }
    }
}

#[unsafe(no_mangle)]
pub(super) unsafe extern "C" fn tgskk_broker_services_new(
    ai_enabled: u8,
    worker: *const c_char,
    model: *const c_char,
) -> *mut TgskkBrokerServices {
    unsafe {
        report(ptr::null_mut(), || {
            let mut services = TgskkBrokerServices {
                ai: ptr::null_mut(),
                server: ptr::null_mut(),
                diagnostic: CString::default(),
            };
            if ai_enabled != 0 {
                if worker.is_null() || model.is_null() {
                    c"AI worker or model is unavailable; dictionary order remains active"
                        .clone_into(&mut services.diagnostic);
                } else {
                    let mut error = ptr::null_mut();
                    services.ai = tgskk_zenz_new(worker, model, &raw mut error);
                    services.take_diagnostic(error);
                }
            }
            Ok(Box::into_raw(Box::new(services)))
        })
    }
    .unwrap_or(ptr::null_mut())
}

#[unsafe(no_mangle)]
unsafe extern "C" fn tgskk_broker_services_open_server(
    services: *mut TgskkBrokerServices,
    config: *const ServerConfig,
) -> u8 {
    let (Some(services), Some(config)) = (unsafe { services.as_mut() }, unsafe { config.as_ref() })
    else {
        return 0;
    };
    if !services.server.is_null() {
        return 0;
    }
    let mut error = ptr::null_mut();
    services.server = match config.server_kind {
        0 => ptr::null_mut(),
        1 if config.helper.is_null() => {
            c"Google SKK helper is unavailable".clone_into(&mut services.diagnostic);
            ptr::null_mut()
        }
        1 => unsafe { tgskk_skkserv_google_new(config.helper, 0, &raw mut error) },
        2 => unsafe {
            tgskk_skkserv_custom_new(config.host, config.port, config.encoding, 0, &raw mut error)
        },
        _ => return 0,
    };
    unsafe { services.take_diagnostic(error) };
    1
}

#[unsafe(no_mangle)]
unsafe extern "C" fn tgskk_broker_services_free(services: *mut TgskkBrokerServices) {
    if !services.is_null() {
        drop(unsafe { Box::from_raw(services) });
    }
}

#[unsafe(no_mangle)]
pub(super) unsafe extern "C" fn tgskk_broker_services_attach(
    services: *const TgskkBrokerServices,
    session: *mut TgskkSession,
) {
    if let Some(services) = unsafe { services.as_ref() } {
        unsafe {
            tgskk_session_set_zenz(session, services.ai);
            tgskk_session_set_skkserv(session, services.server);
        }
    }
}

#[unsafe(no_mangle)]
pub(super) unsafe extern "C" fn tgskk_broker_services_status(
    services: *mut TgskkBrokerServices,
) -> ServiceStatus {
    let Some(services) = (unsafe { services.as_mut() }) else {
        return ServiceStatus {
            ai: 3,
            diagnostic: c"".as_ptr(),
        };
    };
    let ai = if services.ai.is_null() {
        3
    } else {
        u32::from(unsafe { tgskk_zenz_status(services.ai) })
    };
    unsafe {
        services.take_diagnostic(tgskk_zenz_take_error(services.ai));
        services.take_diagnostic(tgskk_skkserv_take_error(services.server));
    }
    ServiceStatus {
        ai,
        diagnostic: services.diagnostic.as_ptr(),
    }
}

#[cfg(test)]
mod tests {
    use std::ffi::CStr;

    use super::*;

    #[test]
    fn unavailable_services_report_why() {
        let status_for = |ai: bool, server_kind: u32| unsafe {
            let services = tgskk_broker_services_new(u8::from(ai), ptr::null(), ptr::null());
            assert!(!services.is_null());
            let config = ServerConfig {
                helper: ptr::null(),
                host: ptr::null(),
                encoding: ptr::null(),
                server_kind,
                port: 0,
            };
            assert_ne!(
                tgskk_broker_services_open_server(services, &raw const config),
                0
            );
            let status = tgskk_broker_services_status(services);
            let diagnostic = CStr::from_ptr(status.diagnostic)
                .to_string_lossy()
                .into_owned();
            tgskk_broker_services_free(services);
            assert_eq!(status.ai, 3, "missing AI was reported as running");
            diagnostic
        };
        assert_eq!(status_for(false, 0), "");
        assert!(status_for(true, 0).contains("AI worker or model is unavailable"));
        assert_eq!(status_for(true, 1), "Google SKK helper is unavailable");
    }
}
