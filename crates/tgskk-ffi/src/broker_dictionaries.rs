use std::{
    ffi::{CString, c_char},
    ptr,
};

use super::{
    TgskkRuntime,
    persistence::{TgskkSaver, tgskk_runtime_saver_new, tgskk_saver_free},
    report, tgskk_runtime_free, tgskk_runtime_new, tgskk_runtime_prepend_readonly,
};

pub(super) struct TgskkBrokerDictionaries {
    runtime: *mut TgskkRuntime,
    saver: *mut TgskkSaver,
    diagnostic: CString,
}

impl TgskkBrokerDictionaries {
    unsafe fn take_diagnostic(&mut self, error: *mut c_char) {
        if !error.is_null() {
            self.diagnostic = unsafe { CString::from_raw(error) };
        }
    }
}

impl Drop for TgskkBrokerDictionaries {
    fn drop(&mut self) {
        unsafe {
            tgskk_saver_free(self.saver);
            tgskk_runtime_free(self.runtime);
        }
    }
}

#[unsafe(no_mangle)]
pub(super) unsafe extern "C" fn tgskk_broker_dictionaries_new(
    dictionary: *const c_char,
    encoding: *const c_char,
    writable_path: *const c_char,
    error: *mut *mut c_char,
) -> *mut TgskkBrokerDictionaries {
    let result = unsafe {
        report(error, || {
            let mut diagnostic = ptr::null_mut();
            let mut store = TgskkBrokerDictionaries {
                runtime: tgskk_runtime_new(
                    dictionary,
                    encoding,
                    writable_path,
                    &raw mut diagnostic,
                ),
                saver: ptr::null_mut(),
                diagnostic: CString::default(),
            };
            store.take_diagnostic(std::mem::take(&mut diagnostic));
            if store.runtime.is_null() {
                return Err(format!(
                    "Cannot initialize broker dictionary: {}",
                    store.diagnostic.to_string_lossy()
                ));
            }
            if writable_path.is_null() {
                c"User dictionary is read-only: another writer or a file access error"
                    .clone_into(&mut store.diagnostic);
            } else {
                store.saver = tgskk_runtime_saver_new(store.runtime, &raw mut diagnostic);
                store.take_diagnostic(std::mem::take(&mut diagnostic));
                if store.saver.is_null() {
                    return Err(format!(
                        "Cannot initialize dictionary writer: {}",
                        store.diagnostic.to_string_lossy()
                    ));
                }
            }
            Ok(Box::into_raw(Box::new(store)))
        })
    };
    result.unwrap_or(ptr::null_mut())
}

#[unsafe(no_mangle)]
unsafe extern "C" fn tgskk_broker_dictionaries_free(store: *mut TgskkBrokerDictionaries) {
    if !store.is_null() {
        drop(unsafe { Box::from_raw(store) });
    }
}

#[unsafe(no_mangle)]
unsafe extern "C" fn tgskk_broker_dictionaries_readonly(
    store: *mut TgskkBrokerDictionaries,
    path: *const c_char,
) {
    let Some(store) = (unsafe { store.as_mut() }).filter(|store| store.saver.is_null()) else {
        return;
    };
    let mut error = ptr::null_mut();
    unsafe {
        tgskk_runtime_prepend_readonly(store.runtime, path, c"utf-8".as_ptr(), &raw mut error);
        store.take_diagnostic(error);
    }
}

#[unsafe(no_mangle)]
pub(super) unsafe extern "C" fn tgskk_broker_dictionaries_runtime(
    store: *const TgskkBrokerDictionaries,
) -> *mut TgskkRuntime {
    unsafe { store.as_ref() }.map_or(ptr::null_mut(), |store| store.runtime)
}

#[unsafe(no_mangle)]
pub(super) unsafe extern "C" fn tgskk_broker_dictionaries_saver(
    store: *const TgskkBrokerDictionaries,
) -> *mut TgskkSaver {
    unsafe { store.as_ref() }.map_or(ptr::null_mut(), |store| store.saver)
}

#[unsafe(no_mangle)]
pub(super) unsafe extern "C" fn tgskk_broker_dictionaries_diagnostic(
    store: *const TgskkBrokerDictionaries,
) -> *const c_char {
    unsafe { store.as_ref() }.map_or(c"".as_ptr(), |store| store.diagnostic.as_ptr())
}

#[cfg(test)]
mod tests {
    use std::ffi::{CStr, CString};

    use super::*;
    use crate::tgskk_string_free;

    fn dictionary() -> CString {
        CString::new(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../examples/SKK-JISYO.demo.utf8"
        ))
        .unwrap()
    }

    #[test]
    fn read_only_dictionaries_report_the_lock() {
        let path = dictionary();
        let mut error = ptr::null_mut();
        unsafe {
            let store = tgskk_broker_dictionaries_new(
                path.as_ptr(),
                c"utf-8".as_ptr(),
                ptr::null(),
                &raw mut error,
            );
            assert!(!store.is_null());
            assert!(error.is_null());
            assert!(!tgskk_broker_dictionaries_runtime(store).is_null());
            assert!(tgskk_broker_dictionaries_saver(store).is_null());
            tgskk_broker_dictionaries_readonly(store, path.as_ptr());
            let diagnostic = CStr::from_ptr(tgskk_broker_dictionaries_diagnostic(store));
            assert!(diagnostic.to_string_lossy().contains("read-only"));
            tgskk_broker_dictionaries_free(store);

            let bad = tgskk_broker_dictionaries_new(
                path.as_ptr(),
                c"bad".as_ptr(),
                ptr::null(),
                &raw mut error,
            );
            assert!(bad.is_null());
            assert!(
                CStr::from_ptr(error)
                    .to_string_lossy()
                    .starts_with("Cannot initialize broker dictionary:")
            );
            tgskk_string_free(error);
        }
    }
}
