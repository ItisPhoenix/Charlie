//! Charlie's hands, ported from Charlie Buddy: reads the front window's UI Automation elements and acts on them with the real mouse and keyboard, in process. No model here; the brain or Gemini Live decides what to do.

use serde::Deserialize;
use serde_json::{json, Value};
use std::sync::atomic::{AtomicIsize, Ordering};
use std::sync::Mutex;
use std::time::Duration;

#[path = "desktop_focus.rs"]
mod desktop_focus;
use desktop_focus::*;
#[path = "desktop_windows.rs"]
mod desktop_windows;

#[derive(Debug, Clone, PartialEq, Deserialize)] #[serde(deny_unknown_fields)] pub(crate) struct Step {
    pub action: String, // targets are element id, exact visible name, or desktop x/y on a 0..1000 scale
    #[serde(default)]
    pub id: Option<usize>,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub role: Option<String>,
    #[serde(default)]
    pub x: Option<f64>,
    #[serde(default)]
    pub y: Option<f64>,
    #[serde(default)]
    pub to_id: Option<usize>,
    #[serde(default)]
    pub to_x: Option<f64>,
    #[serde(default)]
    pub to_y: Option<f64>,
    #[serde(default)]
    pub text: Option<String>,
    #[serde(default)]
    pub keys: Vec<String>,
    #[serde(default)]
    pub direction: Option<String>,
    #[serde(default)]
    pub amount: Option<u32>,
    #[serde(default)]
    pub app: Option<String>,
    #[serde(default)]
    pub window: Option<String>,
}

pub(crate) const MAX_STEPS: usize = 10;
const MAX_ELEMENTS: usize = 120;
const TYPE_LIMIT: usize = 4000;
const NOTES_PER_APP: usize = 3;
const ROLES: [&str; 17] = [
    "button", "checkbox", "combobox", "edit", "link", "listitem", "menuitem", "radio", "slider", "tab",
    "treeitem", "item", "splitbutton", "text", "image", "document", "group",
];

#[derive(Debug, Clone, PartialEq)] struct Element {
    role: &'static str,
    name: String,
    value: String,
    rect: (i32, i32, i32, i32), // physical pixels: left, top, right, bottom
}

struct Snapshot {
    /// Lesson key: the app's exe, plus the site for a browser.
    key: String,
    /// The window the list was read from; keyboard and id steps act only while it is in front.
    window: isize,
    elements: Vec<Element>,
}

static LAST: Mutex<Option<Snapshot>> = Mutex::new(None);
/// Bumped when a question sets or clears the list, so a look still running from a cancelled act never replaces it.
static ITEMS_GEN: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
/// Last usable non-Charlie foreground window, so push-to-talk focus on Charlie's own window does not pick a random window.
static LAST_USER_WINDOW: AtomicIsize = AtomicIsize::new(0);

/// Pure validation of one step; the error names the fix.
pub(crate) fn validate(step: &Step) -> Result<(), String> {
    let has_name = step.name.as_deref().is_some_and(|name| !name.trim().is_empty());
    let target = step.id.is_some() || has_name || (step.x.is_some() && step.y.is_some());
    let in_scale = |v: Option<f64>| v.is_none_or(|v| v.is_finite() && (0.0..=1000.0).contains(&v));
    if !in_scale(step.x) || !in_scale(step.y) || !in_scale(step.to_x) || !in_scale(step.to_y) {
        return Err("x and y are positions from 0 to 1000 across the desktop, never pixels".into());
    }
    if step.x.is_some() != step.y.is_some() || step.to_x.is_some() != step.to_y.is_some() {
        return Err("x and y must be given together".into());
    }
    if let Some(name) = &step.name {
        let trimmed = name.trim();
        if trimmed.is_empty() || trimmed.chars().count() > 120 || trimmed.contains(['\n', '\r']) {
            return Err("name must be one visible element label of 1 to 120 characters".into());
        }
        if step.id.is_some() || step.x.is_some() || step.y.is_some() {
            return Err("use one target only: id, name, or x and y".into());
        }
    }
    if let Some(role) = &step.role {
        if !has_name {
            return Err("role needs name".into());
        }
        let role = role.trim().to_ascii_lowercase();
        if !ROLES.contains(&role.as_str()) {
            return Err(format!("role must be one of: {}", ROLES.join(", ")));
        }
    }
    match step.action.as_str() {
        "look" | "photo" => Ok(()),
        "focus" => match step.window.as_deref().map(str::trim) {
            Some(window) if !window.is_empty() && window.chars().count() <= 120 && !window.contains(['\n', '\r']) => Ok(()),
            _ => Err("focus needs window: a visible window title or app name from the desktop window list".into()),
        },
        "open" => match step.app.as_deref().map(str::trim) {
            Some(app) if is_command_line_app(app) => Err("open cannot start a terminal or the Run box: commands go through shell_run".into()),
            Some(app) if !app.is_empty() && app.len() <= 120 && !app.contains(['\\', '/', ':']) => Ok(()),
            _ => Err("open needs app: the app's name as the owner said it".into()),
        },
        "click" | "double_click" | "right_click" if target => Ok(()),
        "click" | "double_click" | "right_click" => Err(format!("{} needs id, name, or x and y", step.action)),
        "type" => match step.text.as_deref() {
            Some(text) if !text.is_empty() && text.chars().count() <= TYPE_LIMIT => Ok(()),
            _ => Err(format!("type needs text of 1 to {TYPE_LIMIT} characters")),
        },
        "key" => super::input::global_hotkey_vks(&step.keys).map(|_| ()),
        "scroll" => match step.direction.as_deref() {
            Some("up" | "down" | "left" | "right") => Ok(()),
            _ => Err("scroll needs direction up, down, left or right".into()),
        },
        "drag" if target && (step.to_id.is_some() || (step.to_x.is_some() && step.to_y.is_some())) => Ok(()),
        "drag" => Err("drag needs a start (id or x,y) and an end (to_id or to_x,to_y)".into()),
        "wait" => Ok(()),
        "learn" => match step.text.as_deref() {
            Some(text) if !text.trim().is_empty() && text.chars().count() <= 400 => Ok(()),
            _ => Err("learn needs text: one short lesson, at most 400 characters".into()),
        },
        other => Err(format!("unknown action {other}")),
    }
}

/// The front window as the hard-stop check reads it, fresh before each step (Charlie's own window skipped): handle, title, process and controls as (role, name).
pub(crate) fn front_elements() -> (isize, String, String, Vec<(&'static str, String)>) {
    let hwnd = front_window().map_or(0, |h| h as isize);
    match read_front_window() {
        Ok((title, process, elements)) => (hwnd, title, process, elements.into_iter().map(|e| (e.role, e.name)).collect()),
        Err(_) => (hwnd, String::new(), String::new(), Vec::new()),
    }
}

/// The name of the control a step aims at, when it names one or points at one by id.
pub(crate) fn target_name(step: &Step) -> Option<String> {
    step.name.clone().or_else(|| {
        let last = crate::lock_recovering(&LAST);
        step.id.and_then(|id| last.as_ref()?.elements.get(id.checked_sub(1)?).map(|e| e.name.clone()))
    })
}

/// Run steps in order, stop at the first failure, when the owner says stop or when `before` refuses a step, then return what happened plus the fresh element list.
pub(crate) fn run(steps: &[Step], stop: &dyn Fn() -> bool, before: &mut dyn FnMut(&Step) -> Result<(), String>) -> Result<String, String> {
    let mut report = Vec::new();
    for step in steps {
        validate(step)?;
    }
    for (index, step) in steps.iter().enumerate() {
        if stop() {
            return Err("stopped".into());
        }
        if let Err(reason) = before(step) {
            report.push(format!("Stopped before step {} ({}): {reason}", index + 1, step.action));
            break;
        }
        match perform(step, stop) {
            Ok(line) => report.push(line),
            Err(error) => {
                report.push(format!("Step {} ({}) failed: {error}. Later steps were not run.", index + 1, step.action));
                break;
            }
        }
    }
    // Let the UI settle before reading it back; after something that can load a page, wait until two reads agree.
    std::thread::sleep(Duration::from_millis(300));
    let navigated = steps.iter().any(|s| matches!(s.action.as_str(), "click" | "double_click" | "key" | "open" | "focus"));
    match look_settled(navigated) {
        Ok(elements) => report.push(elements),
        Err(error) => {
            // Steps already ran: report them, and force a photo next time instead of failing the whole call.
            *crate::lock_recovering(&LAST) = None;
            report.push(format!("The window's elements could not be read ({error}); add a photo step to see the result."));
        }
    }
    Ok(report.join("\n"))
}

fn perform(step: &Step, stop: &dyn Fn() -> bool) -> Result<String, String> {
    if window_binding(step) == WindowBinding::Listed {
        ensure_same_window()?;
    }
    match step.action.as_str() {
        "look" => Ok("Looked.".into()),
        "photo" => Ok("Photo requested.".into()),
        "open" => {
            let app = step.app.as_deref().unwrap_or_default().trim();
            let focused = focus_or_open(app);
            if focused.get("ok").and_then(Value::as_bool) == Some(true) {
                // A new window: ids from the old list no longer apply, but typing and keys may go to this one.
                *crate::lock_recovering(&LAST) = Some(Snapshot { key: String::new(), window: foreground(), elements: Vec::new() });
                Ok(format!("{app} is in front."))
            } else {
                Err(format!("{app} could not be opened or brought to the front"))
            }
        }
        "focus" => {
            let window = step.window.as_deref().unwrap_or_default().trim();
            let line = desktop_windows::focus_matching(window)?;
            *crate::lock_recovering(&LAST) = Some(Snapshot { key: String::new(), window: foreground(), elements: Vec::new() });
            Ok(line)
        }
        "click" | "double_click" | "right_click" => {
            let (px, py) = target_point(step)?;
            let coordinate = step.id.is_none() && step.name.is_none();
            let before = foreground();
            let root = if coordinate { root_window_at_point(px, py) } else { None };
            let button = if step.action == "right_click" {
                super::input::MouseButton::Right
            } else {
                super::input::MouseButton::Left
            };
            super::input::mouse_click_pixels_button(px, py, button, step.action == "double_click")?;
            if coordinate {
                sync_snapshot_to_foreground(before, root);
            }
            Ok(format!("{} {}.", step.action.replace('_', "-"), describe_target(step)))
        }
        "type" => {
            let text = step.text.as_deref().unwrap_or_default();
            let has_click_target = step.id.is_some() || step.name.is_some() || (step.x.is_some() && step.y.is_some());
            if has_click_target {
                let (px, py) = target_point(step)?;
                let coordinate_click = step.id.is_none() && step.name.is_none() && step.x.is_some() && step.y.is_some();
                let before = foreground();
                let root = if coordinate_click { root_window_at_point(px, py) } else { None };
                super::input::mouse_click_pixels_button(px, py, super::input::MouseButton::Left, false)?;
                if coordinate_click {
                    sync_snapshot_to_foreground(before, root);
                    let fg = foreground();
                    click_target_verdict(root, fg, is_charlie(fg)).map_err(str::to_owned)?;
                }
                std::thread::sleep(Duration::from_millis(120));
            }
            super::stops::password_guard()?;
            type_verified_inner(text, false, stop, false)
        }
        "key" => {
            refuse_command_line()?;
            super::input::send_global_hotkey(&step.keys)?;
            Ok(format!("Pressed {}.", step.keys.join("+")))
        }
        "scroll" => {
            let (px, py) = if step.id.is_some() || step.name.is_some() || step.x.is_some() {
                target_point(step)?
            } else {
                foreground_center().ok_or("no window to scroll")?
            };
            let direction = step.direction.as_deref().unwrap_or("down");
            scroll(px, py, direction, step.amount.unwrap_or(5).clamp(1, 30))?;
            Ok(format!("Scrolled {direction}."))
        }
        "drag" => {
            let from = target_point(step)?;
            let to = point(step.to_id, step.to_x, step.to_y)?;
            let coordinate = step.id.is_none() && step.name.is_none() && step.to_id.is_none();
            let before = foreground();
            let root = if coordinate { root_window_at_point(from.0, from.1) } else { None };
            super::input::mouse_drag_screen(fraction(from)?, fraction(to)?, super::input::MouseButton::Left, &[])?;
            if coordinate {
                sync_snapshot_to_foreground(before, root);
            }
            Ok(format!("Dragged {} to {}.", describe_target(step), describe(step.to_id)))
        }
        "wait" => {
            std::thread::sleep(Duration::from_millis(u64::from(step.amount.unwrap_or(1000).min(5000))));
            Ok("Waited.".into())
        }
        "learn" => {
            let key = crate::lock_recovering(&LAST).as_ref().map(|s| s.key.clone()).unwrap_or_default();
            if key.is_empty() {
                return Err("no app window was read yet; look first, then learn".into());
            }
            remember(&key, step.text.as_deref().unwrap_or_default().trim())?;
            Ok("Lesson saved.".into())
        }
        other => Err(format!("unknown action {other}")),
    }
}

/// After a coordinate click, drag or type-click, follow the foreground window so a following key or type step
/// reaches the window that was clicked, while element ids from the previous window are no longer accepted.
fn sync_snapshot_to_foreground(before: isize, click_root: Option<isize>) {
    settle_foreground_after_click(before, click_root);
    let fg = foreground();
    let aligned = click_alignment(click_root, fg);
    let previous = crate::lock_recovering(&LAST).as_ref().map(|snapshot| snapshot.window);
    match foreground_sync(previous, fg, is_charlie(fg) || !aligned) {
        ForegroundSync::Keep => {}
        ForegroundSync::Adopt(window) => {
            *crate::lock_recovering(&LAST) = Some(Snapshot { key: String::new(), window, elements: Vec::new() });
        }
        ForegroundSync::Clear => {
            *crate::lock_recovering(&LAST) = None;
        }
    }
}

/// Named targets match one current UI Automation element exactly (case-insensitive) on the front window.
fn matching_element_indices(elements: &[Element], name: &str, role: Option<&str>) -> Vec<usize> {
    let wanted = name.trim().to_lowercase();
    if wanted.is_empty() {
        return Vec::new();
    }
    elements
        .iter()
        .enumerate()
        .filter(|(_, element)| {
            element.name.trim().to_lowercase() == wanted
                && role.is_none_or(|role| element.role.eq_ignore_ascii_case(role.trim()))
        })
        .map(|(index, _)| index)
        .collect()
}

/// Resolve an exact visible label against a fresh read of the front window, never a stale id or coordinate.
fn named_target_point(step: &Step) -> Result<(i32, i32), String> {
    let name = step.name.as_deref().unwrap_or_default().trim();
    let role = step.role.as_deref().map(str::trim).filter(|role| !role.is_empty());
    let (_, _, elements) = read_front_window()
        .map_err(|error| format!("could not re-read the front window to find \"{name}\": {error}"))?;
    let matches = matching_element_indices(&elements, name, role);
    let role_label = role.map(str::to_ascii_lowercase).unwrap_or_else(|| "element".into());
    match matches.as_slice() {
        [] => Err(format!("no {role_label} named \"{name}\" in the front window; look again or use a photo and x,y")),
        [index] => {
            let (left, top, right, bottom) = elements[*index].rect;
            Ok(((left + right) / 2, (top + bottom) / 2))
        }
        many => Err(format!(
            "{} elements match {role_label} \"{name}\"; use an id from the last list or add a role to narrow",
            many.len()
        )),
    }
}

/// Start target for any action: id from the last list, exact live name, or desktop x/y.
fn target_point(step: &Step) -> Result<(i32, i32), String> {
    if step.id.is_some() {
        point(step.id, None, None)
    } else if step.name.is_some() {
        named_target_point(step)
    } else {
        point(None, step.x, step.y)
    }
}

fn describe_target(step: &Step) -> String {
    match step.name.as_deref() {
        Some(name) => {
            let role = step.role.as_deref().map(str::trim).filter(|role| !role.is_empty()).unwrap_or("element");
            format!("{role} \"{}\"", name.trim())
        }
        None => describe(step.id),
    }
}

/// Before an id click or keyboard input: the window the list came from must still be in front.
/// After push-to-talk Charlie's own window can hold focus; the listed window is brought back first.
fn ensure_same_window() -> Result<(), String> {
    let listed = crate::lock_recovering(&LAST).as_ref().map(|s| s.window).filter(|w| *w != 0);
    if let Some(window) = listed {
        if is_charlie(foreground()) {
            bring_to_front(window);
        }
    }
    let fg = foreground();
    same_window_verdict(fg, is_charlie(fg), listed).map_err(str::to_owned)
}

/// Terminals and the Run box execute what is typed, so typing there is a shell command.
pub(crate) fn is_command_line_app(app: &str) -> bool {
    const COMMAND_LINES: [&str; 18] = [
        "powershell", "pwsh", "cmd", "command prompt", "terminal", "windows terminal", "windowsterminal", "wt",
        "bash", "wsl", "git bash", "ubuntu", "mintty", "conhost", "openconsole", "run", "run box", "run dialog",
    ];
    let mut tokens = crate::system::system_control::tokenize(app);
    if tokens.last().is_some_and(|t| t == "exe") {
        tokens.pop();
    }
    let app = tokens.join(" ");
    COMMAND_LINES.contains(&app.as_str()) || app.ends_with(" terminal") || app.contains("powershell")
}

/// Pure: a terminal process, or the Run dialog (Explorer's "Run" box).
fn command_line_window(process: &str, class: &str, title: &str) -> bool {
    is_command_line_app(process) || (class == "#32770" && process.eq_ignore_ascii_case("explorer.exe") && title.trim() == "Run")
}

fn is_editor_host(exe: &str) -> bool {
    matches!(exe.to_ascii_lowercase().as_str(), "code.exe" | "code - insiders.exe" | "cursor.exe")
}

/// Pure: an editor host (VS Code, Cursor) whose focused element is its built-in terminal.
fn editor_terminal_focused(exe: &str, class_name: &str, name: &str, automation_id: &str) -> bool {
    is_editor_host(exe)
        && (class_name.contains("xterm-helper-textarea")
            || name.to_ascii_lowercase().starts_with("terminal")
            || automation_id.to_ascii_lowercase().contains("terminal"))
}

const COMMAND_LINE_REFUSED: &str =
    "a terminal or the Run box is in front, so nothing was typed: commands go through shell_run with the owner's exact words";

/// Keystrokes reach the foreground window; refuse when that window runs what is typed.
fn refuse_command_line() -> Result<(), String> {
    if front_is_command_line() {
        Err(COMMAND_LINE_REFUSED.into())
    } else {
        Ok(())
    }
}

/// Pure: caret positions the last pass added. A line break is one keystroke however the field stores it (\r\n, \n or a lone \r).
fn inserted_keystrokes(before: &str, after: &str) -> usize {
    let count = |s: &str| s.replace("\r\n", "\n").chars().count();
    count(after).saturating_sub(count(before))
}

fn type_verified_inner(
    text: &str,
    allow_command_line: bool,
    stop: &dyn Fn() -> bool,
    retarget_charlie: bool,
) -> Result<String, String> {
    if is_charlie(foreground()) {
        if !retarget_charlie {
            return Err("Charlie's own window is in front, so nothing was typed".into());
        }
        if let Some(window) = front_window() {
            bring_to_front(window as isize);
        }
    }
    if !allow_command_line {
        refuse_command_line()?;
    }
    let count = text.chars().filter(|c| *c != '\r').count();
    let before = focused_text().filter(|t| t.len() <= READ_BACK_LIMIT);
    let prior_text = before.as_deref().is_some_and(|old| !old.trim().is_empty());
    let prior_note = if prior_text {
        " The field already contained text before typing; typing inserted at the cursor and did not clear it, so check the whole field."
    } else {
        ""
    };
    let unicode_mode = typing_unicode_mode(text, foreground_is_notepad());
    match super::input::send_text_paced(text, super::input::TYPE_PACE, !unicode_mode, stop) {
        Ok(_) => {}
        Err(0) => return Err("typing could not start".into()),
        Err(_) => return Ok(format!("Typing stopped partway through {count} characters; check the field before typing again.")),
    }
    std::thread::sleep(Duration::from_millis(150));
    let (Some(before), Some(after)) = (before, focused_text()) else {
        return Ok(format!("Typed {count} characters (the field could not be read back, or is too long to check)."));
    };
    if typed_appeared(&before, &after, text) {
        return Ok(format!("Typed {count} characters; read back and correct.{prior_note}"));
    }
    if unicode_mode {
        return Ok(format!("Typed {count} characters, but the field did not read back with the exact text (the editor may have changed it); check it before typing again."));
    }
    // The run just inserted is the growth of the field; select exactly that run and type over it slowly.
    // Retype only when exactly our keystrokes landed but some came out wrong. Any other change means
    // someone else edited the field (the owner taking over): never select back and type over their edits.
    if inserted_keystrokes(&before, &after) != count {
        return Ok(format!("Typed {count} characters, but the field changed in other ways (perhaps edited by hand), so nothing was retyped; check it before typing again."));
    }
    let inserted = count;
    for _ in 0..inserted {
        super::input::send_global_hotkey(&["shift".to_string(), "arrowleft".to_string()])?;
    }
    if super::input::send_text_paced(text, super::input::SLOW_TYPE_PACE, true, stop).is_err() {
        return Ok("The retype stopped partway; check the field before typing again.".into());
    }
    std::thread::sleep(Duration::from_millis(150));
    Ok(if focused_text().is_some_and(|now| typed_appeared(&before, &now, text)) {
        format!("Typed {count} characters; the first pass came out wrong, so it was retyped slowly and now reads back correct.{prior_note}")
    } else {
        format!("Typed {count} characters and retyped once slowly, but the field still differs; check it.")
    })
}

/// Pure: the typed text shows up once more than before, so text already in the field cannot pass for it.
fn typed_appeared(before: &str, after: &str, typed: &str) -> bool {
    let lines = |s: &str| s.replace("\r\n", "\n").replace('\r', "\n");
    let (before, after, typed) = (lines(before), lines(after), lines(typed));
    !typed.is_empty() && after.matches(&typed).count() > before.matches(&typed).count()
}

/// Fields longer than this (bytes) are not read back: a long document would make every typing call slow.
const READ_BACK_LIMIT: usize = 200_000;

/// Multi-line text goes as unicode keystrokes unless the foreground window is WinUI Notepad, which drops unicode
/// packets: real Enter key presses trigger web code editors' auto-indent and bracket handlers, while unicode inserts
/// the text literally.
fn typing_unicode_mode(text: &str, foreground_is_notepad: bool) -> bool {
    text.contains('\n') && !foreground_is_notepad
}

#[cfg(windows)]
fn foreground_is_notepad() -> bool {
    use windows_sys::Win32::UI::WindowsAndMessaging::GetWindowThreadProcessId;
    let hwnd = foreground();
    if hwnd == 0 {
        return false;
    }
    let mut pid = 0u32;
    unsafe { GetWindowThreadProcessId(hwnd as _, &mut pid) };
    crate::system::app_control::process_exe_name(pid).eq_ignore_ascii_case("notepad.exe")
}

#[cfg(not(windows))]
fn foreground_is_notepad() -> bool {
    false
}

/// Physical pixel for an element id (its centre) or a 0..1000 desktop position.
fn point(id: Option<usize>, x: Option<f64>, y: Option<f64>) -> Result<(i32, i32), String> {
    if let Some(id) = id {
        let last = crate::lock_recovering(&LAST);
        let element = last
            .as_ref()
            .and_then(|s| id.checked_sub(1).and_then(|i| s.elements.get(i)))
            .ok_or_else(|| format!("element {id} is not in the last list; look again"))?;
        let (l, t, r, b) = element.rect;
        return Ok(((l + r) / 2, (t + b) / 2));
    }
    let (Some(x), Some(y)) = (x, y) else {
        return Err("no target given".into());
    };
    let vs = super::input::virtual_screen().ok_or("screen metrics unavailable")?;
    Ok(super::input::screen_fraction_to_pixel(x / 1000.0, y / 1000.0, vs))
}

/// Physical pixel back to the 0..1 desktop fraction the shared mouse helpers take.
fn fraction((px, py): (i32, i32)) -> Result<(f64, f64), String> {
    let vs = super::input::virtual_screen().ok_or("screen metrics unavailable")?;
    Ok((
        f64::from(px - vs.x) / f64::from(vs.width.saturating_sub(1).max(1)),
        f64::from(py - vs.y) / f64::from(vs.height.saturating_sub(1).max(1)),
    ))
}

fn describe(id: Option<usize>) -> String {
    let last = crate::lock_recovering(&LAST);
    id.and_then(|id| last.as_ref()?.elements.get(id.checked_sub(1)?).map(|e| format!("{} \"{}\"", e.role, e.name)))
        .unwrap_or_else(|| "that spot".into())
}

/// Same names in the same order and the same window title: the page has stopped changing.
fn same_view(a: &(String, String, Vec<Element>), b: &(String, String, Vec<Element>)) -> bool {
    a.0 == b.0 && a.2.len() == b.2.len() && a.2.iter().zip(&b.2).all(|(x, y)| x.role == y.role && x.name == y.name)
}

/// Read the front window's elements (after a page settles when asked), keep them for the next steps, and render them for the model.
fn look_settled(settle: bool) -> Result<String, String> {
    let generation = ITEMS_GEN.load(std::sync::atomic::Ordering::Acquire);
    // A page that is still loading makes UI Automation fail for a moment; retry briefly.
    let mut attempt = read_front_window();
    for _ in 0..3 {
        if attempt.is_ok() {
            break;
        }
        std::thread::sleep(Duration::from_millis(400));
        attempt = read_front_window();
    }
    let mut view = attempt?;
    if settle {
        // ponytail: fixed 400 ms polls, at most 2 s; an event-driven wait (UIA structure-changed) if this is too slow.
        for _ in 0..5 {
            std::thread::sleep(Duration::from_millis(400));
            let Ok(next) = read_front_window() else { break };
            let stable = same_view(&view, &next);
            view = next;
            if stable {
                break;
            }
        }
    }
    let (title, process, mut elements) = view;
    let key = lesson_key(&process, &elements);
    let notes = notes_for(&key);
    let (mut text, shown) = render_bounded(&title, &process, &elements, &notes, MAX_RENDER_CHARS, MAX_ELEMENTS);
    let overview = desktop_windows::overview();
    if !overview.is_empty() {
        text.push('\n');
        text.push_str(&overview);
    }
    elements.truncate(shown);
    let mut last = crate::lock_recovering(&LAST);
    if ITEMS_GEN.load(std::sync::atomic::Ordering::Acquire) == generation {
        *last = Some(Snapshot { key, window: front_window().map_or(0, |w| w as isize), elements });
    }
    Ok(text)
}

/// The numbered list sent with a question, not yet the list ids resolve against.
pub(crate) struct Items {
    pub text: String,
    snapshot: Snapshot,
}

/// Smaller than a look: it goes with every question.
const ITEMS_RENDER_CHARS: usize = 9_000;
const MAX_ITEMS: usize = 160;

/// What is on the asking monitor, numbered: the front window's controls there, then screen text (OCR on the question's own
/// frame) that no control already names. Read in parallel; nothing changes until `use_items`.
pub(crate) fn screen_items(monitor: (i32, i32, u32, u32), frame: Option<&crate::platform::capture_dxgi::CapturedFrame>) -> Items {
    let (front, words) = std::thread::scope(|scope| {
        let ocr = scope.spawn(|| frame.map(crate::platform::ocr::recognize_frame));
        (read_front_window(), ocr.join().ok().flatten())
    });
    let (title, process, controls) = front.unwrap_or_default();
    let lines = words.and_then(Result::ok).map(crate::platform::ocr::lines).unwrap_or_default();
    let elements = with_screen_text(on_monitor(controls, monitor), lines);
    let key = lesson_key(&process, &elements);
    let (text, shown) = render_bounded(&title, &process, &elements, &notes_for(&key), ITEMS_RENDER_CHARS, MAX_ITEMS);
    let mut elements = elements;
    elements.truncate(shown);
    Items { text, snapshot: Snapshot { key, window: front_window().map_or(0, |w| w as isize), elements } }
}

/// Makes these items the list ids resolve against, and returns their text for the model.
pub(crate) fn use_items(items: Option<Items>) -> Option<String> {
    let mut last = crate::lock_recovering(&LAST);
    ITEMS_GEN.fetch_add(1, std::sync::atomic::Ordering::AcqRel);
    // Without a list, ids from an older one must not resolve: unknown ids are then dropped (marks) or refused (acts).
    let (text, snapshot) = items.map(|items| (items.text, items.snapshot)).unzip();
    *last = snapshot;
    text
}

/// The physical rectangle of item `id` in the current list.
pub(crate) fn item_rect(id: usize) -> Option<(i32, i32, i32, i32)> {
    let last = crate::lock_recovering(&LAST);
    last.as_ref()?.elements.get(id.checked_sub(1)?).map(|element| element.rect)
}

/// Item `id` as listed, for checks.
#[cfg(test)]
pub(crate) fn item_line(id: usize) -> Option<String> {
    let last = crate::lock_recovering(&LAST);
    last.as_ref()?.elements.get(id.checked_sub(1)?).map(|e| format!("{} \"{}\"", e.role, clip(&e.name, 40)))
}

/// Controls whose centre is on the monitor.
fn on_monitor(elements: Vec<Element>, (mx, my, mw, mh): (i32, i32, u32, u32)) -> Vec<Element> {
    let (right, bottom) = (mx as i64 + mw as i64, my as i64 + mh as i64);
    elements
        .into_iter()
        .filter(|e| {
            let (cx, cy) = ((e.rect.0 as i64 + e.rect.2 as i64) / 2, (e.rect.1 as i64 + e.rect.3 as i64) / 2);
            (mx as i64..right).contains(&cx) && (my as i64..bottom).contains(&cy)
        })
        .collect()
}

/// Appends OCR lines as text items, skipping a line that sits on a control already naming it.
fn with_screen_text(mut elements: Vec<Element>, lines: Vec<crate::platform::ocr::OcrWord>) -> Vec<Element> {
    let controls = elements.len();
    for line in lines {
        let lower = clip(&line.text, usize::MAX).to_lowercase();
        let text = clip(&line.text, 120);
        let (cx, cy) = ((line.rect.0 + line.rect.2) / 2, (line.rect.1 + line.rect.3) / 2);
        let named = elements[..controls].iter().any(|e| {
            let (l, t, r, b) = e.rect;
            (l..=r).contains(&cx) && (t..=b).contains(&cy) && (e.name.to_lowercase().contains(&lower) || e.value.to_lowercase().contains(&lower))
        });
        if !named && !text.is_empty() {
            elements.push(Element { role: "text", name: text, value: String::new(), rect: line.rect });
        }
    }
    elements
}

const MAX_RENDER_CHARS: usize = 15_000;
const OMITTED_NOTE_RESERVE: usize = 120;

/// Render the front-window list in reading order, keeping whole lines within the budget and stating how many
/// elements were left out; returns the text and how many elements it actually lists.
fn render_bounded(
    title: &str,
    process: &str,
    elements: &[Element],
    notes: &[String],
    max_chars: usize,
    limit: usize,
) -> (String, usize) {
    let header = format!("Front window: \"{title}\" ({process}). Items (point at or act on by id):");
    let mut lessons = String::new();
    for note in notes {
        lessons.push_str(&format!("\nLesson from before: {note}"));
    }
    let fixed = header.chars().count() + lessons.chars().count();
    let budget = max_chars.saturating_sub(fixed);
    let mut body = String::new();
    let mut used = 0usize;
    let mut shown = 0usize;
    for (index, element) in elements.iter().take(limit).enumerate() {
        let mut line = format!("\n[{}] {} \"{}\"", index + 1, element.role, element.name);
        if !element.value.is_empty() {
            line.push_str(&format!(" = \"{}\"", element.value));
        }
        let line_chars = line.chars().count();
        let remaining = elements.len() - (index + 1);
        let reserve = if remaining > 0 { OMITTED_NOTE_RESERVE } else { 0 };
        if used + line_chars + reserve > budget {
            break;
        }
        body.push_str(&line);
        used += line_chars;
        shown += 1;
    }
    if elements.is_empty() {
        body.push_str("\n(none readable: use a photo and x,y positions)");
    } else {
        let omitted = elements.len() - shown;
        if omitted > 0 {
            body.push_str(&format!("\n({omitted} more elements not listed: scroll, or use a photo step)"));
        }
    }
    (format!("{header}{body}{lessons}"), shown)
}

#[cfg(test)]
fn render(title: &str, process: &str, elements: &[Element], notes: &[String]) -> String {
    render_bounded(title, process, elements, notes, MAX_RENDER_CHARS, MAX_ELEMENTS).0
}

/// UI Automation control type id to a short role, or None for structure the model never needs.
fn role(control_type: i32, named: bool) -> Option<&'static str> {
    Some(match control_type {
        50000 => "button",
        50002 => "checkbox",
        50003 => "combobox",
        50004 => "edit",
        50005 => "link",
        50007 => "listitem",
        50011 => "menuitem",
        50013 => "radio",
        50015 => "slider",
        50019 => "tab",
        50024 => "treeitem",
        50029 => "item",
        50031 => "splitbutton",
        50020 if named => "text",
        50006 if named => "image",
        50030 if named => "document",
        50026 if named => "group",
        _ => return None,
    })
}

fn clip(s: &str, max: usize) -> String {
    let s = s.split_whitespace().collect::<Vec<_>>().join(" ");
    if s.chars().count() <= max {
        s
    } else {
        format!("{}…", s.chars().take(max).collect::<String>())
    }
}

#[cfg(windows)] fn front_window() -> Option<windows_sys::Win32::Foundation::HWND> {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GetForegroundWindow, GetWindow, GetWindowLongW, GetWindowTextLengthW, GetWindowThreadProcessId, IsIconic,
        IsWindowVisible, GWL_EXSTYLE, GW_HWNDNEXT, GW_OWNER, WS_EX_TOOLWINDOW,
    };
    // The owner's window: the foreground one, or, when Charlie's own window has focus (push-to-talk), the next real window below it.
    let usable = |hwnd: windows_sys::Win32::Foundation::HWND| unsafe {
        let mut pid = 0u32;
        GetWindowThreadProcessId(hwnd, &mut pid);
        pid != std::process::id()
            && IsWindowVisible(hwnd) != 0
            && IsIconic(hwnd) == 0
            && GetWindowTextLengthW(hwnd) > 0
            && GetWindow(hwnd, GW_OWNER).is_null()
            && (GetWindowLongW(hwnd, GWL_EXSTYLE) as u32 & WS_EX_TOOLWINDOW) == 0
    };
    let initial = unsafe { GetForegroundWindow() };
    if !initial.is_null() && !usable(initial) && is_charlie(initial as isize) {
        let last = LAST_USER_WINDOW.load(Ordering::Relaxed);
        if last != 0 && last != initial as isize && usable(last as windows_sys::Win32::Foundation::HWND) {
            return Some(last as windows_sys::Win32::Foundation::HWND);
        }
    }
    let mut hwnd = initial;
    for _ in 0..64 {
        if hwnd.is_null() || usable(hwnd) {
            break;
        }
        hwnd = unsafe { GetWindow(hwnd, GW_HWNDNEXT) };
    }
    (!hwnd.is_null()).then_some(hwnd)
}

/// UI Automation with timeouts, so a frozen app fails the read in seconds instead of hanging Charlie.
#[cfg(windows)] fn automation() -> windows::core::Result<windows::Win32::UI::Accessibility::IUIAutomation> {
    use windows::core::Interface;
    use windows::Win32::System::Com::{CoCreateInstance, CoInitializeEx, CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED};
    use windows::Win32::UI::Accessibility::{CUIAutomation8, IUIAutomation, IUIAutomation2};
    unsafe {
        // S_FALSE (already initialised) is fine; a different apartment still lets UIA work through marshalling.
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let automation: IUIAutomation2 = CoCreateInstance(&CUIAutomation8, None, CLSCTX_INPROC_SERVER)?;
        automation.SetConnectionTimeout(2_000)?;
        automation.SetTransactionTimeout(3_000)?;
        automation.cast::<IUIAutomation>()
    }
}

#[cfg(windows)] fn foreground() -> isize {
    let hwnd = unsafe { windows_sys::Win32::UI::WindowsAndMessaging::GetForegroundWindow() as isize };
    if hwnd != 0 && !is_charlie(hwnd) {
        LAST_USER_WINDOW.store(hwnd, Ordering::Relaxed);
    }
    hwnd
}

#[cfg(windows)] fn is_charlie(hwnd: isize) -> bool {
    let mut pid = 0u32;
    unsafe { windows_sys::Win32::UI::WindowsAndMessaging::GetWindowThreadProcessId(hwnd as _, &mut pid) };
    hwnd != 0 && pid == std::process::id()
}

#[cfg(windows)] fn bring_to_front(hwnd: isize) {
    unsafe { windows_sys::Win32::UI::WindowsAndMessaging::SetForegroundWindow(hwnd as _) };
    std::thread::sleep(Duration::from_millis(120));
}

#[cfg(windows)] fn front_is_command_line() -> bool {
    use windows_sys::Win32::UI::WindowsAndMessaging::{GetClassNameW, GetForegroundWindow, GetWindowTextW, GetWindowThreadProcessId};
    let hwnd = unsafe { GetForegroundWindow() };
    if hwnd.is_null() {
        return false;
    }
    let text = |buf: &[u16], len: i32| String::from_utf16_lossy(&buf[..len.max(0) as usize]);
    let mut class_buf = [0u16; 64];
    let len = unsafe { GetClassNameW(hwnd, class_buf.as_mut_ptr(), class_buf.len() as i32) };
    let class = text(&class_buf, len);
    let mut title_buf = [0u16; 64];
    let len = unsafe { GetWindowTextW(hwnd, title_buf.as_mut_ptr(), title_buf.len() as i32) };
    let title = text(&title_buf, len);
    let mut pid = 0u32;
    unsafe { GetWindowThreadProcessId(hwnd, &mut pid) };
    let exe = crate::system::app_control::process_exe_name(pid);
    command_line_window(&exe, &class, &title) || editor_terminal_in_focus(&exe)
}

/// The focused UI Automation element of an editor host, checked against its terminal panel.
#[cfg(windows)] fn editor_terminal_in_focus(exe: &str) -> bool {
    if !is_editor_host(exe) {
        return false;
    }
    unsafe {
        let Some(element) = automation().ok().and_then(|a| a.GetFocusedElement().ok()) else { return false };
        let text = |v: windows::core::Result<windows::core::BSTR>| v.map(|b| b.to_string()).unwrap_or_default();
        editor_terminal_focused(
            exe,
            &text(element.CurrentClassName()),
            &text(element.CurrentName()),
            &text(element.CurrentAutomationId()),
        )
    }
}

#[cfg(windows)] fn foreground_center() -> Option<(i32, i32)> {
    use windows_sys::Win32::Foundation::RECT;
    use windows_sys::Win32::UI::WindowsAndMessaging::GetWindowRect;
    let hwnd = front_window()?;
    let mut r: RECT = unsafe { std::mem::zeroed() };
    (unsafe { GetWindowRect(hwnd, &mut r) } != 0).then_some(((r.left + r.right) / 2, (r.top + r.bottom) / 2))
}

#[cfg(windows)] fn read_front_window() -> Result<(String, String, Vec<Element>), String> {
    read_window(front_window().ok_or("no window is in front")?)
}

#[cfg(windows)] fn read_window(hwnd: windows_sys::Win32::Foundation::HWND) -> Result<(String, String, Vec<Element>), String> {
    use windows::core::VARIANT;
    use windows::Win32::Foundation::HWND;
    use windows::Win32::UI::Accessibility::*;
    use windows_sys::Win32::UI::WindowsAndMessaging::{GetWindowTextW, GetWindowThreadProcessId};

    let mut title = [0u16; 256];
    let len = unsafe { GetWindowTextW(hwnd, title.as_mut_ptr(), title.len() as i32) };
    let title = String::from_utf16_lossy(&title[..len.max(0) as usize]);
    let mut pid = 0u32;
    unsafe { GetWindowThreadProcessId(hwnd, &mut pid) };
    let process = crate::system::app_control::process_exe_name(pid);

    let to_err = |e: windows::core::Error| format!("UI Automation failed: {e}");
    unsafe {
        let automation = automation().map_err(to_err)?;
        let root = automation.ElementFromHandle(HWND(hwnd as _)).map_err(to_err)?;
        let window_rect = root.CurrentBoundingRectangle().map_err(to_err)?;
        let visible = automation.CreatePropertyCondition(UIA_IsOffscreenPropertyId, &VARIANT::from(false)).map_err(to_err)?;
        let control = automation.CreatePropertyCondition(UIA_IsControlElementPropertyId, &VARIANT::from(true)).map_err(to_err)?;
        let condition = automation.CreateAndCondition(&visible, &control).map_err(to_err)?;
        let cache = automation.CreateCacheRequest().map_err(to_err)?;
        for property in [UIA_NamePropertyId, UIA_ControlTypePropertyId, UIA_BoundingRectanglePropertyId, UIA_ValueValuePropertyId] {
            cache.AddProperty(property).map_err(to_err)?;
        }
        let found = root.FindAllBuildCache(TreeScope_Descendants, &condition, &cache).map_err(to_err)?;
        let mut elements = Vec::new();
        for i in 0..found.Length().map_err(to_err)? {
            let Ok(element) = found.GetElement(i) else { continue };
            let name = element.CachedName().map(|b| b.to_string()).unwrap_or_default();
            let named = !name.trim().is_empty();
            let Some(role) = role(element.CachedControlType().map(|t| t.0).unwrap_or(0), named) else { continue };
            let Ok(r) = element.CachedBoundingRectangle() else { continue };
            let inside = r.right > r.left
                && r.bottom > r.top
                && r.left < window_rect.right
                && r.right > window_rect.left
                && r.top < window_rect.bottom
                && r.bottom > window_rect.top;
            if !inside {
                continue;
            }
            let value = element
                .GetCachedPropertyValue(UIA_ValueValuePropertyId)
                .ok()
                .and_then(|v| windows::core::BSTR::try_from(&v).ok())
                .map(|b| b.to_string())
                .unwrap_or_default();
            if !named && value.is_empty() && role != "edit" {
                continue;
            }
            elements.push(Element { role, name: clip(&name, 80), value: clip(&value, 60), rect: (r.left, r.top, r.right, r.bottom) });
        }
        // Reading order; the caller keeps the first MAX_ELEMENTS and says how many it left out.
        elements.sort_by_key(|e| (e.rect.1 / 8, e.rect.0));
        elements.dedup_by(|a, b| a.role == b.role && a.name == b.name && a.rect == b.rect);
        Ok((title, process, elements))
    }
}

#[cfg(windows)] fn focused_text() -> Option<String> {
    use windows::Win32::UI::Accessibility::*;
    unsafe {
        let automation = automation().ok()?;
        let element = automation.GetFocusedElement().ok()?;
        if let Ok(pattern) = element.GetCurrentPatternAs::<IUIAutomationTextPattern>(UIA_TextPatternId) {
            if let Ok(text) = pattern.DocumentRange().and_then(|range| range.GetText(-1)) {
                return Some(text.to_string());
            }
        }
        let pattern = element.GetCurrentPatternAs::<IUIAutomationValuePattern>(UIA_ValuePatternId).ok()?;
        pattern.CurrentValue().ok().map(|value| value.to_string())
    }
}

#[cfg(windows)] fn scroll(px: i32, py: i32, direction: &str, notches: u32) -> Result<(), String> {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
        SendInput, INPUT, INPUT_0, INPUT_MOUSE, MOUSEEVENTF_HWHEEL, MOUSEEVENTF_WHEEL, MOUSEINPUT,
    };
    let (fx, fy) = fraction((px, py))?;
    super::input::mouse_move_screen(fx, fy)?;
    let (flags, sign) = match direction {
        "up" => (MOUSEEVENTF_WHEEL, 1),
        "down" => (MOUSEEVENTF_WHEEL, -1),
        "left" => (MOUSEEVENTF_HWHEEL, -1),
        _ => (MOUSEEVENTF_HWHEEL, 1),
    };
    for _ in 0..notches {
        let input = INPUT {
            r#type: INPUT_MOUSE,
            Anonymous: INPUT_0 {
                mi: MOUSEINPUT { dx: 0, dy: 0, mouseData: (sign * 120) as u32, dwFlags: flags, time: 0, dwExtraInfo: 0 },
            },
        };
        if unsafe { SendInput(1, &input, std::mem::size_of::<INPUT>() as i32) } != 1 {
            return Err("scroll was not sent".into());
        }
        std::thread::sleep(Duration::from_millis(15));
    }
    Ok(())
}

#[cfg(not(windows))] fn front_is_command_line() -> bool {
    false
}

#[cfg(not(windows))] fn foreground() -> isize {
    0
}

#[cfg(not(windows))] fn is_charlie(_hwnd: isize) -> bool {
    false
}

#[cfg(not(windows))] fn bring_to_front(_hwnd: isize) {}

#[cfg(not(windows))] fn front_window() -> Option<isize> {
    None
}

#[cfg(not(windows))] fn foreground_center() -> Option<(i32, i32)> {
    None
}

#[cfg(not(windows))] fn read_front_window() -> Result<(String, String, Vec<Element>), String> {
    Err("desktop control is only implemented on Windows".into())
}

#[cfg(not(windows))] fn focused_text() -> Option<String> {
    None
}

#[cfg(not(windows))] fn scroll(_px: i32, _py: i32, _direction: &str, _notches: u32) -> Result<(), String> {
    Err("desktop control is only implemented on Windows".into())
}

fn notes_path() -> Option<std::path::PathBuf> {
    super::notes_path()
}

/// Save one lesson for an app (or browser site), written to a temp file then renamed so a crash never leaves half a file.
fn remember(key: &str, text: &str) -> Result<(), String> {
    let path = notes_path().ok_or("notes folder unavailable")?;
    let file = with_lesson(&std::fs::read_to_string(&path).unwrap_or_default(), key, text);
    let temp = path.with_extension("jsonl.tmp");
    std::fs::write(&temp, file).and_then(|()| std::fs::rename(&temp, &path)).map_err(|e| format!("lesson not saved: {e}"))
}

/// Pure: the lessons file with one lesson added. A repeat of a saved lesson moves to newest instead of doubling,
/// each app keeps only its newest NOTES_PER_APP, and the file keeps at most 300 lines.
fn with_lesson(file: &str, key: &str, text: &str) -> String {
    let key = key.to_lowercase();
    let new = json!({"app": key, "text": text});
    let mut lines: Vec<Value> = file
        .lines()
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .filter(|v| *v != new)
        .collect();
    lines.push(new);
    let mut seen = 0usize;
    for index in (0..lines.len()).rev() {
        if lines[index]["app"] == json!(key) {
            seen += 1;
            if seen > NOTES_PER_APP {
                lines.remove(index);
            }
        }
    }
    let keep = lines.len().saturating_sub(300);
    lines[keep..].iter().map(|v| v.to_string() + "\n").collect()
}

/// Pure: lessons key on the exe; in a browser also on the site in the address bar, so each site gets its own.
fn lesson_key(process: &str, elements: &[Element]) -> String {
    const BROWSERS: [&str; 7] = ["msedge.exe", "chrome.exe", "firefox.exe", "brave.exe", "opera.exe", "vivaldi.exe", "arc.exe"];
    let process = process.to_lowercase();
    if !BROWSERS.contains(&process.as_str()) {
        return process;
    }
    let host = elements
        .iter()
        .filter(|e| e.role == "edit" && !e.value.is_empty())
        .find(|e| ["address", "url", "search or enter", "location"].iter().any(|n| e.name.to_lowercase().contains(n)))
        .map(|e| {
            let v = e.value.trim().trim_end_matches('…');
            let v = v.split_once("://").map_or(v, |(_, rest)| rest);
            v.split(['/', '?', '#']).next().unwrap_or_default().trim_start_matches("www.").to_lowercase()
        })
        .filter(|h| h.contains('.') && !h.contains(' '));
    host.map_or(process.clone(), |h| format!("{process} {h}"))
}

fn notes_for(key: &str) -> Vec<String> {
    let Some(path) = notes_path() else { return Vec::new() };
    latest_notes(&std::fs::read_to_string(path).unwrap_or_default(), key)
}

/// Pure: the newest NOTES_PER_APP lessons saved for this app, newest last.
fn latest_notes(file: &str, process: &str) -> Vec<String> {
    let app = process.to_lowercase();
    let mut notes: Vec<String> = file
        .lines()
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .filter(|v| !app.is_empty() && v["app"] == json!(app))
        .filter_map(|v| v["text"].as_str().map(str::to_owned))
        .collect();
    let skip = notes.len().saturating_sub(NOTES_PER_APP);
    notes.drain(..skip);
    notes
}

/// Whether app_control::focus brought the window to the front.
fn focus_verified(focused: &Value) -> bool {
    focused.get("ok").and_then(Value::as_bool) == Some(true)
        && focused.get("focus_verified").and_then(Value::as_bool) == Some(true)
}

/// Bring the app to the front, opening it first when it has no window; polls up to ~8s for a launched window.
fn focus_or_open(app: &str) -> Value {
    let mut focused = crate::system::app_control::focus(app);
    if focus_verified(&focused) {
        return focused;
    }
    let not_running = focused.get("state").and_then(Value::as_str) == Some("not_running");
    if not_running {
        crate::system::app_control::launch(app);
    }
    let tries = if not_running { 16 } else { 2 };
    for _ in 0..tries {
        std::thread::sleep(std::time::Duration::from_millis(500));
        focused = crate::system::app_control::focus(app);
        if focus_verified(&focused) {
            break;
        }
    }
    focused
}

#[cfg(test)]
#[path = "desktop_tests.rs"]
mod tests;
