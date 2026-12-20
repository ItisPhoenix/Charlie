//! Default browser discovery from the Windows URL association.
//!
//! No browser names live here: the handler is whatever the OS registers
//! for http/https, and its command line yields the executable.

use std::path::PathBuf;

/// Extract the executable path from a shell open command line.
fn exe_from_command(command: &str) -> Option<String> {
    let trimmed = command.trim();
    let path = if let Some(rest) = trimmed.strip_prefix('"') {
        rest.split('"').next()?
    } else {
        trimmed.split_whitespace().next()?
    };
    let path = path.trim();
    (!path.is_empty()).then(|| path.to_string())
}

/// Unset environment variables leave the raw path, which then fails the
/// file check instead of resolving to a wrong executable.
fn expand(path: &str) -> String {
    let mut out = path.to_string();
    for (name, value) in std::env::vars() {
        let token = format!("%{name}%");
        if out.to_lowercase().contains(&token.to_lowercase()) {
            out = out.replace(&token, &value);
        }
    }
    out
}

#[cfg(windows)]
fn association_exe(scheme: &str) -> Option<PathBuf> {
    let user_choice = format!(
        "Software\\Microsoft\\Windows\\Shell\\Associations\\UrlAssociations\\{scheme}\\UserChoice"
    );
    let prog_id = crate::system::registry::hkcu_open(&user_choice, false)
        .ok()?
        .get_string("ProgId")
        .ok()?;
    let prog_id = prog_id.trim();
    if prog_id.is_empty() || prog_id.bytes().any(|b| b == b'\\' || b == b'/') {
        return None;
    }
    let command_key = format!("Software\\Classes\\{prog_id}\\shell\\open\\command");
    let command = crate::system::registry::hkcu_open(&command_key, false)
        .ok()
        .and_then(|key| key.get_string("").ok())
        .or_else(|| {
            crate::system::registry::hklm_open(&command_key, false)
                .ok()
                .and_then(|key| key.get_string("").ok())
        })?;
    let path = expand(&exe_from_command(&command)?);
    let path = PathBuf::from(path);
    path.is_file().then_some(path)
}

/// Executable of the OS default browser, from the https then http handler.
pub fn executable() -> Option<PathBuf> {
    #[cfg(windows)]
    {
        association_exe("https").or_else(|| association_exe("http"))
    }
    #[cfg(not(windows))]
    {
        None
    }
}

/// Lowercase process image file name of the default browser, for window
/// matching without browser-specific classes or title rules.
pub fn process_name() -> Option<String> {
    executable()
        .and_then(|path| {
            path.file_name()
                .map(|name| name.to_string_lossy().to_lowercase())
        })
        .filter(|name| !name.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn command_line_parsing_takes_only_the_executable() {
        assert_eq!(
            exe_from_command(r#""C:\Program Files\App\app.exe" --single-argument %1"#),
            Some(r"C:\Program Files\App\app.exe".to_string())
        );
        assert_eq!(
            exe_from_command(r#"C:\App\app.exe %1"#),
            Some(r"C:\App\app.exe".to_string())
        );
        assert_eq!(exe_from_command(""), None);
        assert_eq!(exe_from_command("   "), None);
    }
}
