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


/// Pure: hard-stop wording or a block-list action inside a remote approval/clarify request; never answered by the model.
pub(crate) fn text_needs_owner(text: &str) -> bool {
    let lower = text.to_lowercase();
    let hard = [
        "captcha", "recaptcha", "hcaptcha", "i'm not a robot", "i am not a robot", "verify you are human", "are you a robot",
        "password", "passcode", "passkey", "credential", "credentials", "2fa", "two-factor", "two factor", "recovery code",
        "card number", "cvv", "cvc", "security code", "expiration", "expiry", "credit card", "card details", "payment details",
        "uac", "user account control", "administrator", "elevated", "run as admin", "consent.exe",
    ];
    if hard.iter().any(|word| lower.contains(word)) {
        return true;
    }
    crate::confirm::blocked("type", None, Some(text), &[], "Windows PowerShell", "powershell.exe").is_some()
        || crate::confirm::blocked("click", Some(text), None, &[], "", "").is_some()
}

pub(crate) type Rect = (i32, i32, i32, i32);

#[derive(Debug, Clone)]
pub(crate) struct Control {
    pub role: &'static str,
    pub name: String,
    pub value: String,
    pub rect: Rect,
}

/// What the front window shows, read before each step that clicks, types or presses keys.
#[derive(Debug, Clone, Default)]
pub(crate) struct Front {
    pub process: String,
    pub class: String,
    pub title: String,
    pub controls: Vec<Control>,
    pub window: Option<Rect>,
    pub elevated: bool,
}

fn human_check(role: &str, name: &str) -> bool {
    HUMAN_CHECK.iter().any(|w| name.contains(w)) || (role == "checkbox" && name.contains("captcha"))
}

fn card_field(role: &str, name: &str) -> bool {
    role == "edit" && CARD_FIELDS.iter().any(|w| name.contains(w))
}

/// Pure: private/incognito windows, password titles and credential dialogs never enter the timeline.
pub(crate) fn sensitive_window(title: &str, class: &str, password_focused: bool) -> bool {
    if password_focused {
        return true;
    }
    let lower_title = title.to_lowercase();
    let lower_class = class.to_lowercase();
    let private_marks = ["inprivate", "incognito", "private browsing", "private window", "private tab"];
    private_marks.iter().any(|mark| lower_title.contains(mark))
        || lower_class == "credential dialog xaml host"
        || ["password", "passcode"].iter().any(|mark| lower_title.contains(mark))
}

/// Pure: the hard stop a step calls for in this window. Card fields stop typing; elevated, UAC and credential windows and any human check stop everything; a "protected by reCAPTCHA" footer does not.
pub(crate) fn classify(front: &Front, action: &str, _target: Option<&str>) -> Option<Stop> {
    if front.elevated || front.process.eq_ignore_ascii_case("consent.exe") || front.class == "Credential Dialog Xaml Host" {
        return Some(Stop::Elevated);
    }
    let title = front.title.to_lowercase();
    let human_check = title.contains("captcha")
        || HUMAN_CHECK.iter().any(|w| title.contains(w))
        || front.controls.iter().any(|control| human_check(control.role, &control.name));
    if human_check {
        return Some(Stop::Captcha);
    }
    let card_form = front.controls.iter().any(|control| card_field(control.role, &control.name));
    (card_form && action == "type").then_some(Stop::Payment)
}

/// The field or window a hard stop refers to, so the overlay can point at it.
pub(crate) fn target(front: &Front, stop: Stop, action: &str, aimed: Option<&str>) -> Option<Rect> {
    let usable = |rect: Rect| (rect.2 > rect.0 && rect.3 > rect.1).then_some(rect);
    let rect = match stop {
        Stop::Captcha => front.controls.iter().find(|control| human_check(control.role, &control.name)).map(|control| control.rect).or(front.window),
        Stop::Payment => {
            let wanted = aimed.map(|name| name.trim().to_lowercase());
            let control = if action == "type" {
                front.controls.iter().find(|control| card_field(control.role, &control.name))
            } else {
                front.controls.iter().find(|control| wanted.as_deref().is_some_and(|w| !w.is_empty() && control.name.trim().to_lowercase() == w))
            };
            control.map(|control| control.rect).or(front.window)
        }
        Stop::Elevated => front.window,
        Stop::Password => None,
    };
    rect.and_then(usable)
}

pub(crate) fn read_front((hwnd, title, process, controls): (isize, String, String, Vec<(&'static str, String, String, Rect)>)) -> Front {
    Front {
        class: class_of(hwnd),
        elevated: elevated_above_us(hwnd),
        process,
        title,
        controls: controls.into_iter().map(|(role, name, value, rect)| Control { role, name: name.to_lowercase(), value, rect }).collect(),
        window: window_rect(hwnd),
    }
}

/// Window metadata only (title, process, class, elevation, rect), with no UI Automation control walk.
pub(crate) fn meta_front(hwnd: isize, title: String, process: String) -> Front {
    Front { class: class_of(hwnd), elevated: elevated_above_us(hwnd), process, title, controls: Vec::new(), window: window_rect(hwnd) }
}

const CONTROL_HINTS: [&str; 31] = [
    "captcha", "recaptcha", "hcaptcha", "human", "robot", "verify", "challenge", "password", "passcode", "passkey", "credential", "card",
    "cvv", "cvc", "expiration", "expiry", "payment", "pay", "checkout", "billing", "purchase", "wallet", "bank", "security code", "sign in",
    "sign-in", "login", "log in", "unlock", "2fa", "two-factor",
];

/// Pure: whether a per-step hard-stop check needs the full control list. Metadata/target hints decide; typing always
/// checks controls because card and password fields are only discoverable there.
pub(crate) fn needs_controls(front: &Front, action: &str, target: Option<&str>) -> bool {
    if action == "type" {
        return true;
    }
    let meta = format!("{} {} {}", front.title, front.class, front.process).to_ascii_lowercase();
    if CONTROL_HINTS.iter().any(|hint| meta.contains(hint)) {
        return true;
    }
    target.is_some_and(|target| {
        let lower = target.trim().to_ascii_lowercase();
        CONTROL_HINTS.iter().any(|hint| lower.contains(hint))
    })
}

/// Pure: whether a listed control name/role hints that a control scan is needed.
pub(crate) fn control_hint(role: &str, name: &str) -> bool {
    let lower = name.trim().to_ascii_lowercase();
    let role = role.trim().to_ascii_lowercase();
    human_check(&role, &lower)
        || card_field(&role, &lower)
        || ["password", "passcode", "credential", "card number", "security code", "cvv", "cvc", "api key", "recovery code"].iter().any(|hint| lower.contains(hint))
}

/// Pure/injectable seam: the window a screen point belongs to, found by lookup (point -> root window) and read (root -> Front).
pub(crate) fn front_under_point(
    point: (i32, i32),
    lookup: impl FnOnce((i32, i32)) -> Option<isize>,
    read: impl FnOnce(isize) -> Front,
) -> Front {
    lookup(point).map(read).unwrap_or_default()
}

/// Real read of one root window as the hard-stop checks see it.
pub(crate) fn window_front(hwnd: isize) -> Front {
    super::desktop::window_front_for(hwnd, "type", None)
}

/// Real seam: the root window under the point, not whichever window happens to be foreground.
pub(crate) fn front_at_point(point: (i32, i32)) -> Front {
    front_under_point(point, super::desktop::root_window_under_point, window_front)
}

/// Pure: hard stop to re-check right after a click may have moved focus, before typing into the focused field.
pub(crate) fn post_focus_click_stop(front: &Front, action: &str, focused_is_password: bool) -> Option<Stop> {
    if focused_is_password {
        return Some(Stop::Password);
    }
    classify(front, action, None)
}

static PASSWORD_STOP: Mutex<Option<Option<Rect>>> = Mutex::new(None);

/// True when the focused element is a password field; marks the hand-back spot.
pub(crate) fn password_focused_guard() -> bool {
    if let Some(rect) = focused_password_rect() {
        *crate::lock_recovering(&PASSWORD_STOP) = Some(rect);
        true
    } else {
        false
    }
}

/// Right before typing, after any click that moved focus: refuse when the focused field is a password.
pub(crate) fn password_guard() -> Result<(), String> {
    if password_focused_guard() {
        return Err(refusal(Stop::Password));
    }
    Ok(())
}

pub(crate) fn take_password_stop() -> Option<(Stop, Option<Rect>)> {
    crate::lock_recovering(&PASSWORD_STOP).take().map(|rect| (Stop::Password, rect))
}

fn class_of(hwnd: isize) -> String {
    crate::platform::surroundings::class_of(hwnd)
}

#[cfg(windows)]
fn window_rect(hwnd: isize) -> Option<Rect> {
    use windows_sys::Win32::Foundation::RECT;
    use windows_sys::Win32::UI::WindowsAndMessaging::GetWindowRect;
    let mut rect: RECT = unsafe { std::mem::zeroed() };
    (unsafe { GetWindowRect(hwnd as _, &mut rect) } != 0).then_some((rect.left, rect.top, rect.right, rect.bottom))
}

#[cfg(not(windows))]
fn window_rect(_hwnd: isize) -> Option<Rect> {
    None
}

fn focused_password_rect() -> Option<Option<Rect>> {
    crate::platform::surroundings::focused_password_rect()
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
fn elevated_above_us(_hwnd: isize) -> bool {
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    fn front(controls: &[(&'static str, &str)]) -> Front {
        Front {
            process: "chrome.exe".into(),
            controls: controls
                .iter()
                .map(|(r, n)| Control { role: r, name: n.to_string(), value: String::new(), rect: (0, 0, 0, 0) })
                .collect(),
            ..Front::default()
        }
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
    fn payments_stop_card_typing_only_while_pay_clicks_confirm() {
        let checkout = front(&[("edit", "card number"), ("edit", "full name"), ("button", "pay now")]);
        assert_eq!(classify(&checkout, "type", None), Some(Stop::Payment));
        assert_eq!(classify(&checkout, "click", Some("Pay now")), None);
        assert_eq!(classify(&checkout, "click", Some("Back to cart")), None);
    }

    #[test]
    fn a_hard_stop_names_the_field_to_mark() {
        let mut captcha = front(&[("checkbox", "i'm not a robot")]);
        captcha.controls[0].rect = (100, 200, 140, 240);
        assert_eq!(classify(&captcha, "click", None), Some(Stop::Captcha));
        assert_eq!(target(&captcha, Stop::Captcha, "click", None), Some((100, 200, 140, 240)));
        let mut checkout = front(&[("edit", "card number"), ("button", "pay now")]);
        checkout.controls[0].rect = (10, 20, 210, 50);
        checkout.controls[1].rect = (10, 80, 110, 110);
        assert_eq!(target(&checkout, Stop::Payment, "type", None), Some((10, 20, 210, 50)));
        assert_eq!(target(&checkout, Stop::Payment, "click", Some("Pay now")), Some((10, 80, 110, 110)));
        let window = Front { window: Some((5, 5, 505, 405)), ..Front::default() };
        assert_eq!(target(&window, Stop::Captcha, "click", None), Some((5, 5, 505, 405)));
        assert_eq!(target(&window, Stop::Password, "type", None), None);
    }

    #[test]
    fn stops_rechecked_after_focus_click() {
        let card = front(&[("edit", "card number")]);
        assert_eq!(post_focus_click_stop(&card, "type", false), Some(Stop::Payment));
        let captcha = front(&[("checkbox", "i'm not a robot")]);
        assert_eq!(post_focus_click_stop(&captcha, "type", false), Some(Stop::Captcha));
        let elevated = Front { elevated: true, ..front(&[]) };
        assert_eq!(post_focus_click_stop(&elevated, "type", false), Some(Stop::Elevated));
        let consent = Front { process: "consent.exe".into(), ..front(&[]) };
        assert_eq!(post_focus_click_stop(&consent, "type", false), Some(Stop::Elevated));
        let benign = front(&[("edit", "message")]);
        assert_eq!(post_focus_click_stop(&benign, "type", true), Some(Stop::Password));
        assert_eq!(post_focus_click_stop(&benign, "type", false), None);
    }

    #[test]
    fn private_or_password_windows_are_skipped_by_the_timeline() {
        assert!(sensitive_window("InPrivate Browsing", "Chrome_WidgetWin_1", false));
        assert!(sensitive_window("New Incognito Window", "MozillaWindowClass", false));
        assert!(sensitive_window("Notes", "Editor", true), "focused password field skips");
        assert!(sensitive_window("Enter password", "Editor", false));
        assert!(sensitive_window("Sign in", "Credential Dialog Xaml Host", false));
        assert!(!sensitive_window("Notes - Editor", "Editor", false));
        assert!(!sensitive_window("Private sector report", "Editor", false), "only private-window phrases skip");
    }

    #[test]
    fn control_walks_only_run_when_hard_stop_hints_exist() {
        let plain = Front { title: "Notes".into(), process: "notepad.exe".into(), class: "Notepad".into(), ..Front::default() };
        assert!(!needs_controls(&plain, "click", Some("Save")), "ordinary clicks use metadata only");
        assert!(!needs_controls(&plain, "scroll", None));
        assert!(needs_controls(&plain, "type", None), "typing checks card/password fields");
        let captcha_title = Front { title: "Just a CAPTCHA".into(), ..plain.clone() };
        assert!(needs_controls(&captcha_title, "click", Some("Send")));
        let credential_class = Front { class: "Credential Dialog Xaml Host".into(), ..plain.clone() };
        assert!(needs_controls(&credential_class, "click", None));
        assert!(needs_controls(&plain, "click", Some("I'm not a robot")));
        assert!(needs_controls(&plain, "click", Some("Pay now")));
        let captcha = front(&[("checkbox", "i'm not a robot")]);
        assert!(!needs_controls(&captcha, "click", None));
        assert!(!needs_controls(&captcha, "click", Some("Send")), "without a hint the control scan is skipped");
        assert!(control_hint("checkbox", "I'm not a robot"), "a cached screen item still hints the hard-stop scan");
        assert!(control_hint("edit", "Card number"));
        assert!(control_hint("edit", "Password"));
        assert!(!control_hint("button", "Save"));
        assert_eq!(classify(&captcha_title, "click", Some("Send")), Some(Stop::Captcha), "title hint still hard-stops without controls");
        assert_eq!(post_focus_click_stop(&Front { elevated: true, ..Front::default() }, "click", false), Some(Stop::Elevated));
    }
}
