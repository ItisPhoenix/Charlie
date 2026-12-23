//! Browsers as Windows knows them: the default one from the URL association,
//! and every installed one from the registered web clients.
//!
//! No browser names live here: each command line yields the executable.

use std::path::PathBuf;

/// Extract the executable path from a shell open command line.
fn exe_from_command(command: &str) -> Option<String> {
    let trimmed = command.trim();
    let path = if let Some(rest) = trimmed.strip_prefix('"') {
        rest.split('"').next()?
    } else {
        // Without quotes a folder may still hold spaces, so the path runs to the end of ".exe".
        match trimmed.to_ascii_lowercase().find(".exe") {
            Some(at) => &trimmed[..at + 4],
            None => trimmed.split_whitespace().next()?,
        }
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

/// Where every browser registers itself so Windows can offer it as the default.
#[cfg(windows)]
const WEB_CLIENTS: &str = "SOFTWARE\\Clients\\StartMenuInternet";

/// Lowercase name without folder or `.exe`.
fn stem(process: &str) -> String {
    let name = process.rsplit(['\\', '/']).next().unwrap_or(process).trim().to_lowercase();
    name.strip_suffix(".exe").unwrap_or(&name).to_string()
}

/// Program names of the default browser and every registered one.
fn installed() -> Vec<String> {
    #[allow(unused_mut)]
    let mut found: Vec<String> = process_name().iter().map(|name| stem(name)).collect();
    #[cfg(windows)]
    for open in [crate::system::registry::hklm_open, crate::system::registry::hkcu_open] {
        let Ok(clients) = open(WEB_CLIENTS, false) else { continue };
        for client in clients.subkeys() {
            let command = open(&format!("{WEB_CLIENTS}\\{client}\\shell\\open\\command"), false).and_then(|key| key.get_string(""));
            found.extend(command.ok().and_then(|command| exe_from_command(&command)).map(|path| stem(&path)));
        }
    }
    found
}

/// Whether a process is one of the installed browsers. The list is read again after a minute, so a new browser counts.
pub(crate) fn is_browser(process: &str) -> bool {
    use std::sync::Mutex;
    use std::time::{Duration, Instant};
    static KNOWN: Mutex<Option<(Instant, Vec<String>)>> = Mutex::new(None);
    let mut known = crate::lock_recovering(&KNOWN);
    if known.as_ref().is_none_or(|(at, _)| at.elapsed() > Duration::from_secs(60)) {
        // Tests must not depend on what this PC has installed.
        let names = if cfg!(test) { ["brave", "chrome", "firefox", "msedge"].map(String::from).to_vec() } else { installed() };
        *known = Some((Instant::now(), names));
    }
    let process = stem(process);
    known.as_ref().is_some_and(|(_, names)| names.contains(&process))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "reads this PC's browsers"]
    fn probe_installed_browsers() {
        let started = std::time::Instant::now();
        println!("default {:?}, installed {:?}, {:?}", process_name(), installed(), started.elapsed());
    }

    #[test]
    fn a_browser_is_matched_by_its_exact_program_name() {
        assert!(is_browser("Brave.exe") && is_browser(r"C:\Apps\firefox.exe") && is_browser("msedge"));
        assert!(!is_browser("claude.exe") && !is_browser("chromedriver.exe") && !is_browser(""));
    }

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
        assert_eq!(
            exe_from_command(r"C:\Program Files\App\app.exe"),
            Some(r"C:\Program Files\App\app.exe".to_string())
        );
        assert_eq!(exe_from_command(""), None);
        assert_eq!(exe_from_command("   "), None);
    }
}
