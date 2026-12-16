//! Hard stops: places Charlie never acts in, handing control back instead of asking for approval. Passwords, CAPTCHAs, payments and elevated (UAC) windows.

use std::sync::Mutex;

/// Why Charlie handed control back, as said to the user.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Stop {
    Password,
    Captcha,
    Payment,
    Elevated,
}

impl Stop {
    pub(crate) fn say(self) -> &'static str {
        match self {
            Self::Password => "That's a password field, so it's your turn to type it.",
            Self::Captcha => "That's a human check, so it's your turn.",
            Self::Payment => "That's a payment, so it's your turn to finish it.",
            Self::Elevated => "That window runs as administrator, so it's your turn.",
        }
    }
}

/// What the model reads when a step is refused.
pub(crate) fn refusal(stop: Stop) -> String {
    format!("{} Hand control back and tell the user.", stop.say())
}

const HUMAN_CHECK: [&str; 4] = ["i'm not a robot", "i am not a robot", "verify you are human", "are you a robot"];
const CARD_FIELDS: [&str; 6] = ["card number", "cvv", "cvc", "security code", "expiration", "expiry"];
const PAY_BUTTONS: [&str; 9] = ["pay", "pay now", "buy now", "place order", "place your order", "complete purchase", "complete order", "confirm payment", "submit payment"];

/// What the front window shows, read before each step that clicks, types or presses keys.
#[derive(Debug, Default)]
pub(crate) struct Front {
    pub process: String,
    pub class: String,
    pub title: String,
    /// Controls as (role, name), names lowercased.
    pub controls: Vec<(&'static str, String)>,
    pub elevated: bool,
}

/// Pure: the hard stop a step calls for in this window. Card fields stop typing; pay buttons stop only the click aimed at them; a human check stops everything; a "protected by reCAPTCHA" footer does not.
pub(crate) fn classify(front: &Front, action: &str, target: Option<&str>) -> Option<Stop> {
    if front.elevated || front.process.eq_ignore_ascii_case("consent.exe") || front.class == "Credential Dialog Xaml Host" {
        return Some(Stop::Elevated);
    }
    let title = front.title.to_lowercase();
    let human_check = title.contains("captcha")
        || HUMAN_CHECK.iter().any(|w| title.contains(w))
        || front.controls.iter().any(|(role, name)| HUMAN_CHECK.iter().any(|w| name.contains(w)) || (*role == "checkbox" && name.contains("captcha")));
    if human_check {
        return Some(Stop::Captcha);
    }
    let card_form = front.controls.iter().any(|(role, name)| *role == "edit" && CARD_FIELDS.iter().any(|w| name.contains(w)));
    let pay_click = action.contains("click") && target.is_some_and(|t| PAY_BUTTONS.contains(&t.trim().to_lowercase().as_str()));
    ((card_form && action == "type") || pay_click).then_some(Stop::Payment)
}

pub(crate) fn read_front((hwnd, title, process, controls): (isize, String, String, Vec<(&'static str, String)>)) -> Front {
    Front {
        class: class_of(hwnd),
        elevated: elevated_above_us(hwnd),
        process,
        title,
        controls: controls.into_iter().map(|(role, name)| (role, name.to_lowercase())).collect(),
    }
}

static PASSWORD_STOP: Mutex<bool> = Mutex::new(false);

/// Right before typing, after any click that moved focus: refuse when the focused field is a password.
pub(crate) fn password_guard() -> Result<(), String> {
    if focus_is_password() {
        *crate::lock_recovering(&PASSWORD_STOP) = true;
        return Err(refusal(Stop::Password));
    }
    Ok(())
}

pub(crate) fn take_password_stop() -> Option<Stop> {
    std::mem::take(&mut *crate::lock_recovering(&PASSWORD_STOP)).then_some(Stop::Password)
}

#[cfg(windows)]
fn class_of(hwnd: isize) -> String {
    let mut buffer = [0u16; 256];
    let length = unsafe { windows_sys::Win32::UI::WindowsAndMessaging::GetClassNameW(hwnd as _, buffer.as_mut_ptr(), buffer.len() as i32) }.max(0) as usize;
    String::from_utf16_lossy(&buffer[..length])
}

#[cfg(windows)]
fn focus_is_password() -> bool {
    use windows::Win32::System::Com::{CoCreateInstance, CoInitializeEx, CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED};
    use windows::Win32::UI::Accessibility::{CUIAutomation, IUIAutomation};
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let Ok(automation) = CoCreateInstance::<_, IUIAutomation>(&CUIAutomation, None, CLSCTX_INPROC_SERVER) else { return false };
        automation.GetFocusedElement().and_then(|e| e.CurrentIsPassword()).is_ok_and(|b| b.as_bool())
    }
}

/// An elevated window ignores Charlie's input (Windows blocks it) unless Charlie is elevated too.
#[cfg(windows)]
fn elevated_above_us(hwnd: isize) -> bool {
    let mut pid = 0u32;
    unsafe { windows_sys::Win32::UI::WindowsAndMessaging::GetWindowThreadProcessId(hwnd as _, &mut pid) };
    pid != 0 && process_elevated(pid) == Some(true) && process_elevated(std::process::id()) == Some(false)
}

/// Some(true) when elevated, or when Windows refuses even to say (only elevated processes refuse a limited query); None when unknown.
#[cfg(windows)]
fn process_elevated(pid: u32) -> Option<bool> {
    use windows_sys::Win32::Foundation::{CloseHandle, GetLastError, ERROR_ACCESS_DENIED, HANDLE};
    use windows_sys::Win32::Security::{GetTokenInformation, TokenElevation, TOKEN_ELEVATION, TOKEN_QUERY};
    use windows_sys::Win32::System::Threading::{OpenProcess, OpenProcessToken, PROCESS_QUERY_LIMITED_INFORMATION};
    let denied = || (unsafe { GetLastError() } == ERROR_ACCESS_DENIED).then_some(true);
    unsafe {
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if process.is_null() {
            return denied();
        }
        let mut token: HANDLE = std::ptr::null_mut();
        let opened = OpenProcessToken(process, TOKEN_QUERY, &mut token) != 0;
        let refused = if opened { None } else { denied() };
        CloseHandle(process);
        if !opened {
            return refused;
        }
        let mut elevation = TOKEN_ELEVATION { TokenIsElevated: 0 };
        let mut size = 0u32;
        let ok = GetTokenInformation(token, TokenElevation, (&raw mut elevation).cast(), std::mem::size_of::<TOKEN_ELEVATION>() as u32, &mut size) != 0;
        CloseHandle(token);
        ok.then_some(elevation.TokenIsElevated != 0)
    }
}

#[cfg(not(windows))]
fn class_of(_hwnd: isize) -> String {
    String::new()
}

#[cfg(not(windows))]
fn focus_is_password() -> bool {
    false
}

#[cfg(not(windows))]
fn elevated_above_us(_hwnd: isize) -> bool {
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    fn front(controls: &[(&'static str, &str)]) -> Front {
        Front { process: "chrome.exe".into(), controls: controls.iter().map(|(r, n)| (*r, n.to_string())).collect(), ..Front::default() }
    }

    #[test]
    fn human_checks_and_admin_windows_hand_back() {
        assert_eq!(classify(&front(&[("checkbox", "i'm not a robot")]), "click", None), Some(Stop::Captcha));
        assert_eq!(classify(&Front { title: "Just a CAPTCHA".into(), ..front(&[]) }, "key", None), Some(Stop::Captcha));
        assert_eq!(classify(&Front { elevated: true, ..front(&[]) }, "click", None), Some(Stop::Elevated));
        assert_eq!(classify(&Front { process: "Consent.exe".into(), ..front(&[]) }, "click", None), Some(Stop::Elevated));
    }

    #[test]
    fn a_recaptcha_footer_or_a_mail_about_orders_is_not_a_stop() {
        let contact = front(&[("text", "this site is protected by recaptcha and the google privacy policy"), ("button", "send")]);
        assert_eq!(classify(&contact, "click", Some("Send")), None);
        let inbox = front(&[("listitem", "your card number ending 1234 was charged"), ("listitem", "place order reminder")]);
        assert_eq!(classify(&inbox, "click", Some("Archive")), None);
    }

    #[test]
    fn payments_stop_card_typing_and_the_pay_click_only() {
        let checkout = front(&[("edit", "card number"), ("edit", "full name"), ("button", "pay now")]);
        assert_eq!(classify(&checkout, "type", None), Some(Stop::Payment));
        assert_eq!(classify(&checkout, "click", Some("Pay now")), Some(Stop::Payment));
        assert_eq!(classify(&checkout, "click", Some("Back to cart")), None);
    }
}
