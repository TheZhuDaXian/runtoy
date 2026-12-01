//! COM plumbing shared by shortcut reading and app activation.
//!
//! Two rules drive this module:
//!
//! 1. **Never assume the thread owns an apartment.** Indexing runs on a
//!    background thread, and a host application (or a test harness, or another
//!    library) may already have initialised that thread differently. An
//!    `RPC_E_CHANGED_MODE` is treated as "fine, carry on": COM is usable, only
//!    the apartment flavour differs.
//! 2. **Balance every successful initialisation.** `CoInitializeEx` returns
//!    `S_FALSE` when the thread was already initialised with the same mode and
//!    that still increments the reference count, so it must be uninitialised
//!    too. A failed call must **not** be uninitialised.

use windows::core::{IUnknown, Interface, GUID};
use windows::Win32::Foundation::RPC_E_CHANGED_MODE;
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX, COINIT,
};

/// `COINIT_APARTMENTTHREADED` as a raw value.
///
/// Written as the raw wrapper rather than importing the constant, because the
/// value (`0x2`) is part of the ABI and cannot be shadowed by a re-export.
const COINIT_APARTMENT_THREADED_VALUE: COINIT = COINIT(2);

/// `CLSCTX_INPROC_SERVER` as a raw value (`0x1`).
pub(crate) const CLSCTX_INPROC_SERVER_VALUE: CLSCTX = CLSCTX(1);

/// `CLSCTX_LOCAL_SERVER` as a raw value (`0x4`).
///
/// Only the packaged-app activation path uses a local server, so this is gated
/// with it to avoid a dead-code warning in `--no-default-features` builds.
#[cfg(feature = "uwp")]
pub(crate) const CLSCTX_LOCAL_SERVER_VALUE: CLSCTX = CLSCTX(4);

/// `CLSID_ShellLink` = `{00021401-0000-0000-C000-000000000046}`.
pub(crate) const CLSID_SHELL_LINK: GUID =
    GUID::from_u128(0x0002_1401_0000_0000_c000_0000_0000_0046);

/// `CLSID_ApplicationActivationManager` = `{45BA127D-10A8-46EA-8AB7-56EA9078943C}`.
#[cfg(feature = "uwp")]
pub(crate) const CLSID_APPLICATION_ACTIVATION_MANAGER: GUID =
    GUID::from_u128(0x45ba_127d_10a8_46ea_8ab7_56ea_9078_943c);

/// Keeps a COM apartment alive for the lifetime of the value.
///
/// Dropping it calls `CoUninitialize` only when this process actually
/// initialised the apartment; see the module docs for why that distinction
/// matters.
pub(crate) struct ApartmentGuard {
    must_uninitialize: bool,
    /// Makes the guard neither `Send` nor `Sync`: a COM apartment belongs to the
    /// thread that created it, and uninitialising it from another thread would
    /// corrupt that thread's COM state.
    _thread_bound: std::marker::PhantomData<*const ()>,
}

impl ApartmentGuard {
    /// Enter an STA on the current thread, or accept whatever apartment it is
    /// already in.
    ///
    /// Returns the failing HRESULT when COM cannot be used at all on this
    /// thread, so the caller can decide whether to warn, skip, or surface it.
    pub(crate) fn enter() -> Result<ApartmentGuard, i32> {
        // SAFETY: CoInitializeEx has no borrow requirements; the reserved
        // argument must be null and is.
        let hr = unsafe { CoInitializeEx(None, COINIT_APARTMENT_THREADED_VALUE) };
        if hr.is_ok() {
            return Ok(ApartmentGuard {
                must_uninitialize: true,
                _thread_bound: std::marker::PhantomData,
            });
        }
        if hr == RPC_E_CHANGED_MODE {
            // Another apartment (usually MTA) was already chosen for this
            // thread. Not fatal: the shell objects used here work from either.
            tracing::warn!(
                "thread already in a different COM apartment; continuing without changing it"
            );
            return Ok(ApartmentGuard {
                must_uninitialize: false,
                _thread_bound: std::marker::PhantomData,
            });
        }
        Err(hr.0)
    }
}

impl Drop for ApartmentGuard {
    fn drop(&mut self) {
        if self.must_uninitialize {
            // SAFETY: balanced with the successful CoInitializeEx in `enter`
            // for this same thread, and this guard is not Send.
            unsafe { CoUninitialize() };
        }
    }
}

impl std::fmt::Debug for ApartmentGuard {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ApartmentGuard")
            .field("must_uninitialize", &self.must_uninitialize)
            .finish()
    }
}

/// Create a COM object in-process.
pub(crate) fn create_inproc<T: Interface>(clsid: &GUID) -> windows::core::Result<T> {
    // SAFETY: the CLSID lives for the duration of the call and the returned
    // interface is owned by the caller.
    unsafe { CoCreateInstance(clsid, None::<&IUnknown>, CLSCTX_INPROC_SERVER_VALUE) }
}

/// Create a COM object served out of process.
#[cfg(feature = "uwp")]
pub(crate) fn create_local<T: Interface>(clsid: &GUID) -> windows::core::Result<T> {
    // SAFETY: as above, with the local-server activation context.
    unsafe { CoCreateInstance(clsid, None::<&IUnknown>, CLSCTX_LOCAL_SERVER_VALUE) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shell_link_clsid_matches_the_documented_guid() {
        // {00021401-0000-0000-C000-000000000046}
        assert_eq!(CLSID_SHELL_LINK.data1, 0x0002_1401);
        assert_eq!(CLSID_SHELL_LINK.data2, 0x0000);
        assert_eq!(CLSID_SHELL_LINK.data3, 0x0000);
        assert_eq!(
            CLSID_SHELL_LINK.data4,
            [0xc0, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x46]
        );
    }

    #[test]
    #[cfg(feature = "uwp")]
    fn activation_manager_clsid_matches_the_documented_guid() {
        // {45BA127D-10A8-46EA-8AB7-56EA9078943C}
        assert_eq!(CLSID_APPLICATION_ACTIVATION_MANAGER.data1, 0x45ba_127d);
        assert_eq!(CLSID_APPLICATION_ACTIVATION_MANAGER.data2, 0x10a8);
        assert_eq!(CLSID_APPLICATION_ACTIVATION_MANAGER.data3, 0x46ea);
        assert_eq!(
            CLSID_APPLICATION_ACTIVATION_MANAGER.data4,
            [0x8a, 0xb7, 0x56, 0xea, 0x90, 0x78, 0x94, 0x3c]
        );
    }

    #[test]
    fn class_context_values_are_the_documented_ones() {
        assert_eq!(CLSCTX_INPROC_SERVER_VALUE.0, 1);
        #[cfg(feature = "uwp")]
        assert_eq!(CLSCTX_LOCAL_SERVER_VALUE.0, 4);
        assert_eq!(COINIT_APARTMENT_THREADED_VALUE.0, 2);
    }
}
