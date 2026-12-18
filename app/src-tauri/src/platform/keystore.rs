//! Windows DPAPI protection, atomic file writes, credential ACLs and random ids; no secret is persisted in plaintext.

use std::fmt;
use std::fs;
use std::path::Path;

use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine as _;
use uuid::Uuid;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum KeyLifecycleError {
    UnsupportedPlatform,
    Dpapi,
    Io,
    Randomness,
    Backend(String),
}

impl fmt::Display for KeyLifecycleError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let message = match self {
            Self::UnsupportedPlatform => "DPAPI protection is only available on Windows",
            Self::Dpapi => "Windows DPAPI protect/unprotect failed",
            Self::Io => "secure store I/O failed",
            Self::Randomness => "operating-system randomness failed",
            Self::Backend(_) => "",
        };
        if let Self::Backend(message) = self {
            return write!(formatter, "secure storage failed: {message}");
        }
        formatter.write_str(message)
    }
}

impl std::error::Error for KeyLifecycleError {}

pub(crate) fn atomic_write(path: &Path, data: &[u8]) -> Result<(), KeyLifecycleError> {
    atomic_write_pre_rename(path, data, &|_| Ok(()))
}

/// Like `atomic_write`, but runs `pre_rename` on the temp file before the
/// rename. A hook error removes the temp file and leaves `path` untouched,
/// so callers can harden the temp file (e.g. restrict its ACL) before it
/// becomes the destination instead of inheriting directory ACLs at rename.
pub(crate) fn atomic_write_pre_rename(
    path: &Path,
    data: &[u8],
    pre_rename: &dyn Fn(&Path) -> Result<(), KeyLifecycleError>,
) -> Result<(), KeyLifecycleError> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|_| KeyLifecycleError::Io)?;
    }
    let tmp = path.with_extension(format!("{}.tmp", Uuid::new_v4().simple()));
    fs::write(&tmp, data).map_err(|_| KeyLifecycleError::Io)?;
    // DPAPI output is not plaintext, but fsync + rename still prevents torn files.
    if let Ok(file) = fs::OpenOptions::new().read(true).open(&tmp) {
        let _ = file.sync_all();
    }
    if let Err(error) = pre_rename(&tmp) {
        let _ = fs::remove_file(&tmp);
        return Err(error);
    }
    match fs::rename(&tmp, path) {
        Ok(()) => Ok(()),
        Err(error) => {
            let _ = fs::remove_file(&tmp);
            let _ = error;
            Err(KeyLifecycleError::Io)
        }
    }
}

// ----------------------------- Windows DPAPI -----------------------------

#[cfg(windows)]
#[repr(C)]
struct DataBlob {
    cb_data: u32,
    pb_data: *mut u8,
}

#[cfg(windows)]
#[link(name = "crypt32")]
extern "system" {
    fn CryptProtectData(
        p_data_in: *const DataBlob,
        sz_data_descr: *const u16,
        p_optional_entropy: *const DataBlob,
        pv_reserved: *mut std::ffi::c_void,
        p_prompt_struct: *mut std::ffi::c_void,
        dw_flags: u32,
        p_data_out: *mut DataBlob,
    ) -> i32;
    fn CryptUnprotectData(
        p_data_in: *const DataBlob,
        ppsz_data_descr: *mut *mut u16,
        p_optional_entropy: *const DataBlob,
        pv_reserved: *mut std::ffi::c_void,
        p_prompt_struct: *mut std::ffi::c_void,
        dw_flags: u32,
        p_data_out: *mut DataBlob,
    ) -> i32;
}

#[cfg(windows)]
#[link(name = "kernel32")]
extern "system" {
    fn LocalFree(h_mem: *mut std::ffi::c_void) -> *mut std::ffi::c_void;
}

#[cfg(windows)]
pub(crate) fn windows_dpapi_protect(raw: &[u8]) -> Result<Vec<u8>, KeyLifecycleError> {
    let input = DataBlob {
        cb_data: raw.len() as u32,
        pb_data: raw.as_ptr() as *mut u8,
    };
    let mut output = DataBlob {
        cb_data: 0,
        pb_data: std::ptr::null_mut(),
    };
    let ok = unsafe {
        CryptProtectData(
            &input,
            std::ptr::null(),
            std::ptr::null(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            0,
            &mut output,
        )
    };
    if ok == 0 {
        return Err(KeyLifecycleError::Dpapi);
    }
    Ok(take_blob(output))
}

#[cfg(windows)]
pub(crate) fn windows_dpapi_unprotect(raw: &[u8]) -> Result<Vec<u8>, KeyLifecycleError> {
    let input = DataBlob {
        cb_data: raw.len() as u32,
        pb_data: raw.as_ptr() as *mut u8,
    };
    let mut output = DataBlob {
        cb_data: 0,
        pb_data: std::ptr::null_mut(),
    };
    let ok = unsafe {
        CryptUnprotectData(
            &input,
            std::ptr::null_mut(),
            std::ptr::null(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            0,
            &mut output,
        )
    };
    if ok == 0 {
        return Err(KeyLifecycleError::Dpapi);
    }
    Ok(take_blob(output))
}

#[cfg(windows)]
fn take_blob(output: DataBlob) -> Vec<u8> {
    if output.pb_data.is_null() {
        return Vec::new();
    }
    unsafe {
        let bytes = std::slice::from_raw_parts(output.pb_data, output.cb_data as usize);
        let copy = bytes.to_vec();
        LocalFree(output.pb_data as *mut std::ffi::c_void);
        copy
    }
}

pub(crate) fn dpapi_protect(raw: &[u8]) -> Result<Vec<u8>, KeyLifecycleError> {
    use super::traits::{backend, Secrets};
    Secrets::protect(backend(), raw)
}

pub(crate) fn dpapi_unprotect(raw: &[u8]) -> Result<Vec<u8>, KeyLifecycleError> {
    use super::traits::{backend, Secrets};
    Secrets::unprotect(backend(), raw)
}

/// Generate a canonical lowercase UUID v4 (request ids / nonces source).
pub fn new_uuid() -> String {
    Uuid::new_v4().to_string()
}

/// 128-bit nonce, base64url unpadded (>=128 random bits).
pub fn random_nonce() -> Result<String, KeyLifecycleError> {
    let mut bytes = [0u8; 16];
    getrandom::fill(&mut bytes).map_err(|_| KeyLifecycleError::Randomness)?;
    Ok(URL_SAFE_NO_PAD.encode(bytes))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(windows)]
    #[test]
    fn dpapi_round_trip_does_not_keep_plaintext() {
        let protected = dpapi_protect(b"secret-value").unwrap();
        assert!(!protected.windows(12).any(|w| w == b"secret-value"));
        assert_eq!(dpapi_unprotect(&protected).unwrap(), b"secret-value");
    }

    #[test]
    fn failing_pre_rename_hook_preserves_destination_and_removes_tmp() {
        let dir = std::env::temp_dir().join(format!("cb-atomic-hook-{}", Uuid::new_v4().simple()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("dest.bin");
        std::fs::write(&path, b"original").unwrap();

        let result =
            atomic_write_pre_rename(&path, b"replacement", &|_| Err(KeyLifecycleError::Io));
        assert_eq!(result.unwrap_err(), KeyLifecycleError::Io);
        assert_eq!(std::fs::read(&path).unwrap(), b"original");
        // The temp file is gone: only the destination remains.
        assert_eq!(
            std::fs::read_dir(&dir).unwrap().count(),
            1,
            "failed hook must not leave a temp file"
        );

        // A succeeding hook still renames over the destination.
        atomic_write_pre_rename(&path, b"replacement", &|_| Ok(())).unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), b"replacement");

        let _ = std::fs::remove_dir_all(&dir);
    }
}

/// Limits a credential file or directory to the current user, SYSTEM and Administrators.
#[cfg(windows)]
pub(crate) fn restrict_file_acl(path: &Path) -> Result<(), String> {
    use std::os::windows::process::CommandExt;
    use std::process::{Command, Stdio};

    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let user = Command::new("whoami")
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .ok()
        .filter(|output| output.status.success())
        .map(|output| String::from_utf8_lossy(&output.stdout).trim().to_owned())
        .filter(|name| !name.is_empty())
        .ok_or_else(|| "current user could not be resolved".to_owned())?;

    // SIDs: SYSTEM and the built-in Administrators group, locale-independent.
    let status = Command::new("icacls")
        .arg(path)
        .arg("/inheritance:r")
        .arg("/grant:r")
        .arg(format!("{user}:F"))
        .arg("*S-1-5-18:F")
        .arg("*S-1-5-32-544:F")
        .creation_flags(CREATE_NO_WINDOW)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map_err(|_| "credential ACL could not be applied".to_owned())?;
    if !status.success() {
        return Err("credential ACL was rejected".to_owned());
    }
    Ok(())
}

#[cfg(not(windows))]
pub(crate) fn restrict_file_acl(_path: &Path) -> Result<(), String> {
    Ok(())
}
