//! Minimal HKCU registry helpers over windows-sys raw APIs.
//!
//! Replaces the `winreg` crate (the same job windows-sys already does
//! in `app_control`): open a subkey read/write, get/set/delete a named
//! string or DWORD value, close on drop. Errors are fixed win32-code
//! strings; callers map them to their own failure sentences.

#[cfg(windows)]
use windows_sys::Win32::Foundation::ERROR_SUCCESS;
#[cfg(windows)]
use windows_sys::Win32::System::Registry::{
    RegCloseKey, RegDeleteValueW, RegEnumKeyExW, RegOpenKeyExW, RegQueryValueExW, RegSetValueExW, HKEY,
    HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, KEY_READ, KEY_SET_VALUE, REG_DWORD, REG_SZ,
};

#[cfg(windows)]
fn wide(value: &str) -> Vec<u16> {
    value.encode_utf16().chain([0]).collect()
}

#[cfg(windows)]
fn registry_error(code: u32) -> String {
    format!("registry error {code}")
}

/// An opened HKCU subkey, closed on drop.
pub(crate) struct RegKey(#[cfg(windows)] HKEY);

#[cfg(windows)]
impl Drop for RegKey {
    fn drop(&mut self) {
        unsafe {
            RegCloseKey(self.0);
        }
    }
}

#[cfg(windows)]
fn open_hive(hive: HKEY, path: &str, write: bool) -> Result<RegKey, String> {
    let mut key: HKEY = std::ptr::null_mut();
    let access = if write {
        KEY_READ | KEY_SET_VALUE
    } else {
        KEY_READ
    };
    let code = unsafe { RegOpenKeyExW(hive, wide(path).as_ptr(), 0, access, &mut key) };
    if code != ERROR_SUCCESS {
        return Err(registry_error(code));
    }
    Ok(RegKey(key))
}

pub(crate) fn hkcu_open(path: &str, write: bool) -> Result<RegKey, String> {
    #[cfg(windows)]
    {
        open_hive(HKEY_CURRENT_USER, path, write)
    }
    #[cfg(not(windows))]
    {
        let _ = (path, write);
        Err("registry unavailable on this platform".to_string())
    }
}

pub(crate) fn hklm_open(path: &str, write: bool) -> Result<RegKey, String> {
    #[cfg(windows)]
    {
        open_hive(HKEY_LOCAL_MACHINE, path, write)
    }
    #[cfg(not(windows))]
    {
        let _ = (path, write);
        Err("registry unavailable on this platform".to_string())
    }
}

impl RegKey {
    /// Names of the direct subkeys.
    pub(crate) fn subkeys(&self) -> Vec<String> {
        #[allow(unused_mut)]
        let mut names = Vec::new();
        #[cfg(windows)]
        loop {
            let mut buf = [0u16; 256];
            let mut len = buf.len() as u32;
            let (reserved, class, class_len, written) = (std::ptr::null(), std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null_mut());
            let code = unsafe { RegEnumKeyExW(self.0, names.len() as u32, buf.as_mut_ptr(), &mut len, reserved, class, class_len, written) };
            if code != ERROR_SUCCESS {
                break;
            }
            names.push(String::from_utf16_lossy(&buf[..len as usize]));
        }
        names
    }

    pub(crate) fn get_string(&self, name: &str) -> Result<String, String> {
        #[cfg(windows)]
        {
            let name_wide = wide(name);
            let mut size: u32 = 0;
            let code = unsafe {
                RegQueryValueExW(
                    self.0,
                    name_wide.as_ptr(),
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                    &mut size,
                )
            };
            if code != ERROR_SUCCESS {
                return Err(registry_error(code));
            }
            let mut buf = vec![0u8; size as usize];
            let code = unsafe {
                RegQueryValueExW(
                    self.0,
                    name_wide.as_ptr(),
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                    buf.as_mut_ptr(),
                    &mut size,
                )
            };
            if code != ERROR_SUCCESS {
                return Err(registry_error(code));
            }
            let units: Vec<u16> = buf
                .chunks_exact(2)
                .map(|pair| u16::from_le_bytes([pair[0], pair[1]]))
                .collect();
            Ok(String::from_utf16_lossy(&units)
                .trim_end_matches('\0')
                .to_string())
        }
        #[cfg(not(windows))]
        {
            let _ = name;
            Err("registry unavailable on this platform".to_string())
        }
    }

    pub(crate) fn set_string(&self, name: &str, value: &str) -> Result<(), String> {
        #[cfg(windows)]
        {
            let name_wide = wide(name);
            let value_wide = wide(value);
            let code = unsafe {
                RegSetValueExW(
                    self.0,
                    name_wide.as_ptr(),
                    0,
                    REG_SZ,
                    value_wide.as_ptr() as *const u8,
                    (value_wide.len() * 2) as u32,
                )
            };
            if code != ERROR_SUCCESS {
                return Err(registry_error(code));
            }
            Ok(())
        }
        #[cfg(not(windows))]
        {
            let _ = (name, value);
            Err("registry unavailable on this platform".to_string())
        }
    }

    pub(crate) fn set_dword(&self, name: &str, value: u32) -> Result<(), String> {
        #[cfg(windows)]
        {
            let name_wide = wide(name);
            let code = unsafe {
                RegSetValueExW(
                    self.0,
                    name_wide.as_ptr(),
                    0,
                    REG_DWORD,
                    &value as *const u32 as *const u8,
                    4,
                )
            };
            if code != ERROR_SUCCESS {
                return Err(registry_error(code));
            }
            Ok(())
        }
        #[cfg(not(windows))]
        {
            let _ = (name, value);
            Err("registry unavailable on this platform".to_string())
        }
    }

    pub(crate) fn get_dword(&self, name: &str) -> Result<u32, String> {
        #[cfg(windows)]
        {
            let name_wide = wide(name);
            let mut value: u32 = 0;
            let mut size: u32 = 4;
            let code = unsafe {
                RegQueryValueExW(
                    self.0,
                    name_wide.as_ptr(),
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                    &mut value as *mut u32 as *mut u8,
                    &mut size,
                )
            };
            if code != ERROR_SUCCESS {
                return Err(registry_error(code));
            }
            Ok(value)
        }
        #[cfg(not(windows))]
        {
            let _ = name;
            Err("registry unavailable on this platform".to_string())
        }
    }

    pub(crate) fn delete_value(&self, name: &str) -> Result<(), String> {
        #[cfg(windows)]
        {
            let name_wide = wide(name);
            let code = unsafe { RegDeleteValueW(self.0, name_wide.as_ptr()) };
            if code != ERROR_SUCCESS {
                return Err(registry_error(code));
            }
            Ok(())
        }
        #[cfg(not(windows))]
        {
            let _ = name;
            Err("registry unavailable on this platform".to_string())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hkcu_open_missing_key_fails_closed() {
        // A nonsense subkey path reads as a registry error, never a
        // panic or a fabricated handle (live registry on Windows CI/dev).
        let result = hkcu_open("Software\\CharlieNoSuchProbeKey", false);
        assert!(result.is_err(), "missing key must not open");
    }
}
