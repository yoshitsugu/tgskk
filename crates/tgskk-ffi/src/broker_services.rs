use std::{
    ffi::{CStr, CString, c_char},
    ptr,
};

use super::{
    Contained, TgskkSession, TgskkZenz, catch, diagnostic, report,
    skkserv::{TgskkSkkserv, custom_server, google_server},
    string_arg,
};

#[repr(C)]
pub(super) struct ServerConfig {
    pub(super) helper: *const c_char,
    pub(super) host: *const c_char,
    pub(super) encoding: *const c_char,
    pub(super) server_kind: u32,
    pub(super) port: u16,
}

#[repr(C)]
struct ServiceStatus {
    ai: u32,
    diagnostic: *const c_char,
}

pub(super) struct TgskkBrokerServices {
    // Declared in the order the services stop.
    ai: Option<Contained<TgskkZenz>>,
    server: Option<Contained<TgskkSkkserv>>,
    diagnostic: CString,
}

impl TgskkBrokerServices {
    /// Starts the AI worker when it is enabled; a failure only leaves a
    /// diagnostic, because dictionary order keeps working without it.
    unsafe fn start(ai_enabled: bool, worker: *const c_char, model: *const c_char) -> Self {
        let mut services = Self {
            ai: None,
            server: None,
            diagnostic: CString::default(),
        };
        if ai_enabled {
            if worker.is_null() || model.is_null() {
                c"AI worker or model is unavailable; dictionary order remains active"
                    .clone_into(&mut services.diagnostic);
            } else {
                match catch(|| unsafe { TgskkZenz::start(string_arg(worker)?, string_arg(model)?) })
                {
                    Ok(ai) => services.ai = Some(Contained::new(ai)),
                    Err(message) => services.diagnostic = diagnostic(&message),
                }
            }
        }
        services
    }

    /// Opens the configured dictionary server once. Returns false when one
    /// is already open or the kind is unknown.
    unsafe fn open_server(&mut self, config: &ServerConfig) -> bool {
        if self.server.is_some() {
            return false;
        }
        let server = match config.server_kind {
            0 => return true,
            1 if config.helper.is_null() => {
                c"Google SKK helper is unavailable".clone_into(&mut self.diagnostic);
                return true;
            }
            1 => catch(|| unsafe { google_server(config.helper, 0) }),
            2 => catch(|| unsafe { custom_server(config.host, config.port, config.encoding, 0) }),
            _ => return false,
        };
        match server {
            Ok(server) => self.server = Some(Contained::new(server)),
            Err(message) => self.diagnostic = diagnostic(&message),
        }
        true
    }

    /// Gives `session` the shared AI worker and dictionary server.
    pub(super) fn attach(&self, session: &mut TgskkSession) {
        session.set_zenz(self.ai.as_deref());
        session.set_skkserv(self.server.as_deref());
    }

    /// The AI status and the latest service diagnostic.
    pub(super) fn status(&mut self) -> (u32, &CStr) {
        let ai = self
            .ai
            .as_deref()
            .map_or(3, |ai| u32::from(ai.worker.status() as u8));
        if let Some(error) = self.ai.as_deref().and_then(TgskkZenz::take_error) {
            self.diagnostic = error;
        }
        if let Some(error) = self.server.as_deref().and_then(TgskkSkkserv::take_error) {
            self.diagnostic = error;
        }
        (ai, &self.diagnostic)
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
            let services = TgskkBrokerServices::start(ai_enabled != 0, worker, model);
            Ok(Box::into_raw(Box::new(services)))
        })
    }
    .unwrap_or(ptr::null_mut())
}

#[unsafe(no_mangle)]
pub(super) unsafe extern "C" fn tgskk_broker_services_open_server(
    services: *mut TgskkBrokerServices,
    config: *const ServerConfig,
) -> u8 {
    match (unsafe { services.as_mut() }, unsafe { config.as_ref() }) {
        (Some(services), Some(config)) => u8::from(unsafe { services.open_server(config) }),
        _ => 0,
    }
}

#[unsafe(no_mangle)]
unsafe extern "C" fn tgskk_broker_services_free(services: *mut TgskkBrokerServices) {
    if !services.is_null() {
        drop(unsafe { Box::from_raw(services) });
    }
}

#[unsafe(no_mangle)]
unsafe extern "C" fn tgskk_broker_services_attach(
    services: *const TgskkBrokerServices,
    session: *mut TgskkSession,
) {
    if let (Some(services), Some(session)) =
        (unsafe { services.as_ref() }, unsafe { session.as_mut() })
    {
        services.attach(session);
    }
}

#[unsafe(no_mangle)]
unsafe extern "C" fn tgskk_broker_services_status(
    services: *mut TgskkBrokerServices,
) -> ServiceStatus {
    let (ai, diagnostic) =
        unsafe { services.as_mut() }.map_or((3, c""), TgskkBrokerServices::status);
    ServiceStatus {
        ai,
        diagnostic: diagnostic.as_ptr(),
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
