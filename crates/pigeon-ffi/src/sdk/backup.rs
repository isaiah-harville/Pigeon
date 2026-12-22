// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! Keeps a directory out of device backups. A restored vault would run its
//! encryption state backwards, and on another device its Keychain passphrase
//! is missing, so a backup of one is never useful.

use std::path::Path;

use super::MessagingError;

#[cfg(target_vendor = "apple")]
pub(super) fn exclude_from_backup(dir: &Path) -> Result<(), MessagingError> {
    use core_foundation::base::TCFType;
    use core_foundation::boolean::CFBoolean;
    use core_foundation::url::{
        kCFURLIsExcludedFromBackupKey, CFURLSetResourcePropertyForKey, CFURL,
    };

    let refused = || MessagingError::Storage {
        message: format!("could not keep {} out of backups", dir.display()),
    };
    let url = CFURL::from_path(dir, true).ok_or_else(refused)?;
    // SAFETY: `url` and the boolean outlive the call, the key is a constant
    // CoreFoundation provides, and the error pointer may be null.
    let set = unsafe {
        CFURLSetResourcePropertyForKey(
            url.as_concrete_TypeRef(),
            kCFURLIsExcludedFromBackupKey,
            CFBoolean::true_value().as_CFTypeRef(),
            std::ptr::null_mut(),
        )
    };
    if set != 0 {
        Ok(())
    } else {
        Err(refused())
    }
}

#[cfg(not(target_vendor = "apple"))]
pub(super) fn exclude_from_backup(_dir: &Path) -> Result<(), MessagingError> {
    Ok(())
}
