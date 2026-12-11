use std::{
    cell::{Ref, RefCell},
    ffi::{CStr, CString, c_char},
    ptr,
};

use super::{
    Contained, TgskkRuntime, catch, diagnostic, open_runtime, persistence::TgskkSaver, report,
    string_arg,
};

pub(super) struct TgskkBrokerDictionaries {
    // Declared first so the writer stops before the dictionaries are dropped.
    saver: Option<Contained<RefCell<TgskkSaver>>>,
    runtime: Contained<TgskkRuntime>,
    diagnostic: CString,
}

impl TgskkBrokerDictionaries {
    /// Opens the dictionaries; a writable store also starts its writer.
    unsafe fn open(
        dictionary: *const c_char,
        encoding: *const c_char,
        writable_path: *const c_char,
    ) -> Result<Self, String> {
        let runtime = catch(|| unsafe { open_runtime(dictionary, encoding, writable_path) })
            .map_err(|message| {
                format!(
                    "Cannot initialize broker dictionary: {}",
                    diagnostic(&message).to_string_lossy()
                )
            })?;
        let mut store = Self {
            saver: None,
            runtime: Contained::new(runtime),
            diagnostic: CString::default(),
        };
        if writable_path.is_null() {
            c"User dictionary is read-only: another writer or a file access error"
                .clone_into(&mut store.diagnostic);
        } else {
            let saver = catch(|| TgskkSaver::new(&store.runtime)).map_err(|message| {
                format!(
                    "Cannot initialize dictionary writer: {}",
                    diagnostic(&message).to_string_lossy()
                )
            })?;
            store.saver = Some(Contained::new(RefCell::new(saver)));
        }
        Ok(store)
    }

    /// Adds read-only learning from `path` to a store without a writer.
    unsafe fn readonly(&mut self, path: *const c_char) {
        if self.saver.is_some() {
            return;
        }
        let runtime = &mut *self.runtime;
        if let Err(message) =
            catch(|| runtime.prepend_readonly(unsafe { string_arg(path)? }, "utf-8"))
        {
            self.diagnostic = diagnostic(&message);
        }
    }

    pub(super) fn runtime(&self) -> &TgskkRuntime {
        &self.runtime
    }

    pub(super) fn saver(&self) -> Option<Ref<'_, TgskkSaver>> {
        self.saver.as_ref().map(|saver| saver.borrow())
    }

    /// Runs the writer's save tick, if the store has a writer.
    pub(super) fn save(&self, force: bool, last_input: u64, now: u64) {
        if let Some(saver) = &self.saver {
            saver.borrow_mut().broker_tick(force, last_input, now);
        }
    }

    pub(super) fn diagnostic(&self) -> &CStr {
        &self.diagnostic
    }
}

#[unsafe(no_mangle)]
pub(super) unsafe extern "C" fn tgskk_broker_dictionaries_new(
    dictionary: *const c_char,
    encoding: *const c_char,
    writable_path: *const c_char,
    error: *mut *mut c_char,
) -> *mut TgskkBrokerDictionaries {
    unsafe {
        report(error, || {
            TgskkBrokerDictionaries::open(dictionary, encoding, writable_path)
                .map(|store| Box::into_raw(Box::new(store)))
        })
    }
    .unwrap_or(ptr::null_mut())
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
    if let Some(store) = unsafe { store.as_mut() } {
        unsafe { store.readonly(path) };
    }
}

#[unsafe(no_mangle)]
unsafe extern "C" fn tgskk_broker_dictionaries_runtime(
    store: *const TgskkBrokerDictionaries,
) -> *mut TgskkRuntime {
    unsafe { store.as_ref() }.map_or(ptr::null_mut(), |store| {
        ptr::from_ref(store.runtime()).cast_mut()
    })
}

#[unsafe(no_mangle)]
pub(super) unsafe extern "C" fn tgskk_broker_dictionaries_saver(
    store: *const TgskkBrokerDictionaries,
) -> *mut TgskkSaver {
    unsafe { store.as_ref() }
        .and_then(|store| store.saver.as_ref())
        .map_or(ptr::null_mut(), |saver| saver.as_ptr())
}

#[unsafe(no_mangle)]
unsafe extern "C" fn tgskk_broker_dictionaries_diagnostic(
    store: *const TgskkBrokerDictionaries,
) -> *const c_char {
    unsafe { store.as_ref() }.map_or(c"".as_ptr(), |store| store.diagnostic().as_ptr())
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
