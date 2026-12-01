//! Enumeration and activation of packaged (UWP / MSIX / WinUI) applications.
//!
//! # Degradation contract
//!
//! This is the most fragile part of the index. It needs the `PackageManager`
//! WinRT class, read access to `WindowsApps`, and a usable manifest; any of
//! those can be missing on a locked-down machine, in a restricted user account,
//! or when the AppX service is disabled. **None of that may take the index
//! down.** Every failure path here returns an empty list plus a
//! `tracing::warn!`, and the caller keeps whatever Start Menu entries it already
//! has. The shell still opens; it just lists fewer apps.
//!
//! # Feature gate
//!
//! Everything WinRT-backed sits behind the crate's `uwp` feature, which is on by
//! default. The module's **API does not change** when the feature is off: the
//! two public functions become stubs that enumerate nothing and refuse to
//! launch, so no caller needs a `cfg` of its own and the Start Menu index keeps
//! working. That is the escape hatch if the WinRT projection in a future
//! `windows` release stops compiling against a newer toolchain.
//!
//! # Naming convention
//!
//! The `windows` crate projects WinRT methods with their original PascalCase
//! names (`Package.Id()`, `AppListEntry.AppUserModelId()`) while constructors
//! become `new()`. Those calls below are therefore **not** typos for the usual
//! Rust snake_case.
//!
//! # Why the display name comes from the manifest
//!
//! `AppListEntry::DisplayInfo` is the only name source used: it returns the
//! label in the language the system picked and has already resolved manifest
//! resource references. Package-level `DisplayName` values are frequently
//! raw `ms-resource:` strings that mean nothing to a user, so an unusable name
//! falls straight through to the application id embedded in the AUMID.

use std::path::PathBuf;

#[cfg(feature = "uwp")]
use windows::ApplicationModel::Core::AppListEntry;
#[cfg(feature = "uwp")]
use windows::ApplicationModel::{Package, PackageId};
#[cfg(feature = "uwp")]
use windows::Management::Deployment::PackageManager;

#[cfg(feature = "uwp")]
use crate::com::{self, ApartmentGuard};
use crate::error::IndexError;

/// One packaged application, before it becomes an [`crate::AppEntry`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PackagedApp {
    /// Application User Model Id, the handle used to launch it.
    pub aumid: String,
    /// Best available display name; never empty.
    pub display_name: String,
    /// Package install directory; empty when the package reports none.
    pub install_path: PathBuf,
    /// `Package.Id.FullName`, useful for logging and de-duplication.
    pub package_full_name: String,
}

/// Enumerate packaged apps for the current user.
///
/// Always returns a list, possibly empty: packaging support being unavailable,
/// COM being unusable on this thread, or the user having no packages are all
/// normal outcomes rather than errors. The reason is logged at `warn` level so a
/// diagnostic build can tell the cases apart.
#[cfg(feature = "uwp")]
pub fn enumerate() -> Vec<PackagedApp> {
    let apartment = match ApartmentGuard::enter() {
        Ok(guard) => guard,
        Err(hr) => {
            tracing::warn!(hr, "COM unavailable; skipping packaged app enumeration");
            return Vec::new();
        }
    };

    // `PackageManager::new` fails on Windows versions without the AppX platform
    // and inside processes that carry no package identity.
    let manager = match PackageManager::new() {
        Ok(manager) => manager,
        Err(err) => {
            tracing::warn!(
                hr = err.code().0,
                "PackageManager unavailable; indexing Start Menu entries only"
            );
            drop(apartment);
            return Vec::new();
        }
    };

    // winrt exposes this overload as `FindPackagesForUser(userSecurityId)`; the
    // windows projection disambiguates it from the parameterless
    // `FindPackages` as `FindPackagesByUserSecurityId`. An empty security id
    // means "the current user", which needs no elevation - unlike the
    // all-users variants.
    let user_security_id = windows::core::HSTRING::new();
    let packages = match manager.FindPackagesByUserSecurityId(&user_security_id) {
        Ok(packages) => packages,
        Err(err) => {
            tracing::warn!(
                hr = err.code().0,
                "FindPackagesForUser failed; indexing Start Menu entries only"
            );
            drop(apartment);
            return Vec::new();
        }
    };

    let mut found: Vec<PackagedApp> = Vec::new();
    let mut skipped = 0usize;

    for package in packages {
        if !collect_package(&package, &mut found) {
            skipped += 1;
        }
    }

    if skipped > 0 {
        tracing::debug!(
            skipped,
            indexed = found.len(),
            "packaged app scan finished with skips"
        );
    }
    tracing::info!(count = found.len(), "packaged apps indexed");
    drop(apartment);
    found
}

/// Enumerate packaged apps for the current user.
///
/// Stub used when the crate is built without the `uwp` feature: packaging
/// support is not compiled in, so there is nothing to enumerate. The signature
/// is identical to the real implementation on purpose, so no caller needs a
/// conditional compilation attribute.
#[cfg(not(feature = "uwp"))]
pub fn enumerate() -> Vec<PackagedApp> {
    tracing::debug!("built without the uwp feature; no packaged apps will be indexed");
    Vec::new()
}

/// Append every app of one package to `out`. Returns whether anything was added.
///
/// Returning `false` is not an error: framework, resource and bundle packages
/// legitimately have no launchable entry.
#[cfg(feature = "uwp")]
fn collect_package(package: &Package, out: &mut Vec<PackagedApp>) -> bool {
    // Framework, resource and bundle packages have no launchable entry, and
    // they are sorted out by `GetAppListEntries` returning nothing - no separate
    // `IsFramework` probe is needed, which keeps this working on builds where
    // that property is absent.
    let package_full_name = package
        .Id()
        .ok()
        .and_then(|id| package_id_full_name(&id))
        .unwrap_or_default();
    // `Package::InstalledLocation` returns a `StorageFolder`, and calling
    // `Path()` on it pulls the whole `Storage` projection into this crate.
    // The path is informational only - launching always goes through the
    // AUMID - so it is derived from the package family name instead, which
    // keeps this module free of the Storage feature.
    let install_path = default_package_path(&package_full_name);

    let entries = match package.GetAppListEntries() {
        Ok(entries) => entries,
        Err(err) => {
            // Very common for framework and resource packages: not a warning.
            tracing::debug!(
                package = %package_full_name,
                error = %err,
                "GetAppListEntries failed"
            );
            return false;
        }
    };

    let mut added = false;
    for entry in entries {
        if let Some(app) = convert_entry(&entry, &package_full_name, &install_path) {
            out.push(app);
            added = true;
        }
    }
    added
}

#[cfg(feature = "uwp")]
fn package_id_full_name(id: &PackageId) -> Option<String> {
    match id.FullName() {
        Ok(name) => Some(name.to_string_lossy().to_string()),
        Err(err) => {
            tracing::debug!(hr = err.code().0, "Package.Id.FullName failed");
            None
        }
    }
}

/// Best-effort install directory for a packaged app.
///
/// Windows puts packaged apps under `%ProgramFiles%\WindowsApps`.
/// The exact per-package directory is deliberately not queried: calling
/// `Package::InstalledLocation` would drag the whole `Storage` projection in
/// for a path that is only ever displayed, never opened.
#[cfg(feature = "uwp")]
fn default_package_path(package_full_name: &str) -> PathBuf {
    if package_full_name.is_empty() {
        return PathBuf::new();
    }
    let mut path = match std::env::var_os("ProgramFiles") {
        Some(root) => PathBuf::from(root),
        None => PathBuf::from("C:\\Program Files"),
    };
    path.push("WindowsApps");
    path
}

#[cfg(feature = "uwp")]
fn convert_entry(
    entry: &AppListEntry,
    package_full_name: &str,
    install_path: &std::path::Path,
) -> Option<PackagedApp> {
    let aumid = match entry.AppUserModelId() {
        Ok(id) => id.to_string_lossy().to_string(),
        Err(err) => {
            tracing::debug!(
                package = %package_full_name,
                hr = err.code().0,
                "AppListEntry.AppUserModelId failed"
            );
            return None;
        }
    };
    if aumid.trim().is_empty() {
        return None;
    }

    let display_name = entry_display_name(entry, &aumid);
    Some(PackagedApp {
        aumid,
        display_name,
        install_path: install_path.to_path_buf(),
        package_full_name: package_full_name.to_string(),
    })
}

/// Resolve the most human name available for one app entry.
#[cfg(feature = "uwp")]
fn entry_display_name(entry: &AppListEntry, aumid: &str) -> String {
    if let Ok(info) = entry.DisplayInfo() {
        if let Ok(name) = info.DisplayName() {
            let name = name.to_string_lossy().trim().to_string();
            if is_usable_name(&name) {
                return name;
            }
        }
    }
    fallback_name_from_aumid(aumid)
}

/// The last-resort name: the application id embedded in the AUMID
/// ("Microsoft.WindowsCalculator_8wekyb3d8bbwe!App" -> "App").
///
/// Ugly, but always non-empty and always searchable, which is the point: an app
/// the user cannot find is worse than an app with a poor label.
///
/// Pure, so it is compiled and tested in both feature configurations.
fn fallback_name_from_aumid(aumid: &str) -> String {
    match aumid.rsplit_once('!') {
        Some((_, app_id)) if !app_id.is_empty() => app_id.to_string(),
        _ => aumid.to_string(),
    }
}

/// Reject names the shell leaves unresolved and names that carry no information.
///
/// Pure, so it is compiled and tested in both feature configurations.
fn is_usable_name(name: &str) -> bool {
    !name.is_empty() && !name.starts_with("ms-resource:") && !name.starts_with("@{") && name != "@"
}

/// Start a packaged app by AUMID.
///
/// Called from the Provider's `execute`, i.e. from the UI thread when the user
/// presses Enter, so the apartment is usually already owned by the UI. The guard
/// still applies: it never re-initialises an existing apartment and never
/// uninitialises one it did not create.
#[cfg(feature = "uwp")]
pub fn activate(aumid: &str) -> Result<(), IndexError> {
    let apartment = match ApartmentGuard::enter() {
        Ok(guard) => guard,
        Err(hr) => {
            // A failing HRESULT here is a genuine inability to launch, so it is
            // reported rather than swallowed: the user pressed Enter and
            // deserves to know that nothing happened.
            return Err(IndexError::Hresult {
                operation: "CoInitializeEx (before ActivateApplication)",
                hr,
            });
        }
    };

    let manager: windows::Win32::UI::Shell::IApplicationActivationManager =
        match com::create_local(&com::CLSID_APPLICATION_ACTIVATION_MANAGER) {
            Ok(manager) => manager,
            Err(err) => {
                drop(apartment);
                return Err(IndexError::Activation {
                    aumid: aumid.to_string(),
                    reason: format!(
                        "activation manager unavailable (HRESULT {:#010X})",
                        err.code().0
                    ),
                });
            }
        };

    let wide: Vec<u16> = aumid.encode_utf16().chain(std::iter::once(0)).collect();
    // No arguments are passed: packaged apps take activation data, not a command
    // line. ACTIVATEOPTIONS(0) is AO_NONE, the documented "just launch it"
    // value; the variant is written numerically so this does not depend on how
    // the enum is projected.
    let options = windows::Win32::UI::Shell::ACTIVATEOPTIONS(0);
    // SAFETY: `wide` is NUL-terminated and outlives the call; the null string is
    // a valid second argument meaning "no activation arguments". The method
    // returns the new process id by value, so there is no out-parameter to
    // initialise.
    let result = unsafe {
        manager.ActivateApplication(
            windows::core::PCWSTR(wide.as_ptr()),
            windows::core::PCWSTR::null(),
            options,
        )
    };

    drop(apartment);
    match result {
        Ok(_pid) => Ok(()),
        Err(err) => Err(IndexError::Activation {
            aumid: aumid.to_string(),
            reason: format!(
                "ActivateApplication failed (HRESULT {:#010X})",
                err.code().0
            ),
        }),
    }
}

/// Start a packaged app by AUMID.
///
/// Stub used when the crate is built without the `uwp` feature. It reports an
/// error rather than succeeding quietly, because a silently ignored Enter key
/// is far harder to diagnose than a message.
#[cfg(not(feature = "uwp"))]
pub fn activate(aumid: &str) -> Result<(), IndexError> {
    Err(IndexError::Activation {
        aumid: aumid.to_string(),
        reason: "this build was compiled without the uwp feature".to_string(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resource_references_are_not_usable_names() {
        assert!(!is_usable_name(""));
        assert!(!is_usable_name("ms-resource://Shell/AppName"));
        assert!(!is_usable_name("@{Package;Resource}"));
        assert!(!is_usable_name("@"));
    }

    #[test]
    fn real_names_are_usable() {
        assert!(is_usable_name("Calculator"));
        assert!(is_usable_name("计算器"));
        assert!(is_usable_name("Windows Terminal"));
    }

    #[test]
    fn aumid_application_id_is_the_last_resort_name() {
        assert_eq!(
            fallback_name_from_aumid("Microsoft.WindowsCalculator_8wekyb3d8bbwe!App"),
            "App"
        );
    }

    #[test]
    fn aumid_without_bang_is_used_whole() {
        assert_eq!(
            fallback_name_from_aumid("Standalone.Aumid"),
            "Standalone.Aumid"
        );
    }

    #[test]
    fn empty_application_id_falls_back_to_the_whole_aumid() {
        assert_eq!(
            fallback_name_from_aumid("Publisher.Package!"),
            "Publisher.Package!"
        );
    }

    #[test]
    fn empty_aumid_stays_empty_rather_than_panicking() {
        assert_eq!(fallback_name_from_aumid(""), "");
    }
}
