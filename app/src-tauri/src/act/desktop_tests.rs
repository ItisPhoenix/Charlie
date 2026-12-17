use super::*;

fn step(action: &str) -> Step {
    serde_json::from_value(json!({ "action": action })).unwrap()
}

#[test] fn validation_names_the_missing_piece() {
    assert!(validate(&step("look")).is_ok());
    assert!(validate(&step("click")).unwrap_err().contains("needs id"));
    let mut click = step("click");
    click.id = Some(3);
    assert!(validate(&click).is_ok());
    let mut pixels = step("click");
    pixels.x = Some(1920.0);
    pixels.y = Some(500.0);
    assert!(validate(&pixels).unwrap_err().contains("never pixels"));
    assert!(validate(&step("scroll")).unwrap_err().contains("direction"));
    assert!(validate(&step("fly")).unwrap_err().contains("unknown action"));
    let mut blocked = step("key");
    blocked.keys = vec!["win".into(), "r".into()];
    assert!(validate(&blocked).is_err(), "Win+R stays blocked");
}

#[test] fn roles_skip_unnamed_structure() {
    assert_eq!(role(50000, false), Some("button"));
    assert_eq!(role(50020, false), None);
    assert_eq!(role(50020, true), Some("text"));
    assert_eq!(role(50033, true), None, "panes never listed");
}

#[test] fn render_lists_ids_values_and_lessons() {
    let elements = vec![
        Element { role: "edit", name: "Search".into(), value: "lofi".into(), rect: (0, 0, 10, 10) },
        Element { role: "button", name: "Play".into(), value: String::new(), rect: (0, 0, 10, 10) },
    ];
    let text = render("YouTube", "msedge.exe", &elements, &["Search box is at the top".into()]);
    assert!(text.contains("[1] edit \"Search\" = \"lofi\""), "{text}");
    assert!(text.contains("[2] button \"Play\""), "{text}");
    assert!(text.contains("Lesson from before: Search box is at the top"), "{text}");
    assert!(render("Game", "game.exe", &[], &[]).contains("use a photo"));
}

#[test] fn render_bounds_the_list_and_states_omissions() {
    let elements: Vec<Element> = (0..200)
        .map(|i| Element { role: "button", name: format!("Button number {i}"), value: String::new(), rect: (0, 0, 10, 10) })
        .collect();
    let (text, shown) = render_bounded("Busy", "msedge.exe", &elements, &[], 900, MAX_ELEMENTS);
    assert!(shown > 0 && shown < elements.len());
    assert!(text.chars().count() <= 900, "{} chars", text.chars().count());
    assert!(text.contains(&format!("({} more elements not listed", elements.len() - shown)), "{text}");
    let ids: Vec<usize> = text
        .lines()
        .filter_map(|line| line.strip_prefix('[').and_then(|s| s.split(']').next()).and_then(|n| n.parse().ok()))
        .collect();
    assert_eq!(ids, (1..=shown).collect::<Vec<_>>());
    assert!(text.lines().filter(|line| line.starts_with('[')).all(|line| line.ends_with('"')), "{text}");

    let typical: Vec<Element> = (0..MAX_ELEMENTS)
        .map(|i| Element { role: "button", name: format!("Button {}", i + 1), value: String::new(), rect: (0, 0, 1, 1) })
        .collect();
    let (full, full_shown) = render_bounded("Busy", "msedge.exe", &typical, &[], MAX_RENDER_CHARS, MAX_ELEMENTS);
    assert_eq!(full_shown, MAX_ELEMENTS);
    assert!(!full.contains("more elements not listed"));
    assert_eq!(full, render("Busy", "msedge.exe", &typical, &[]));

    let (limited, limited_shown) = render_bounded("Big", "app.exe", &elements, &[], MAX_RENDER_CHARS, MAX_ELEMENTS);
    assert_eq!(limited_shown, MAX_ELEMENTS);
    assert!(limited.contains(&format!("({} more elements not listed", elements.len() - MAX_ELEMENTS)));
    assert!(limited.chars().count() <= MAX_RENDER_CHARS);
}

#[test] fn named_role_and_focus_steps_validate_and_match_exact_names() {
    let mut named = step("click");
    named.name = Some("Run Code".into());
    assert!(validate(&named).is_ok());
    let mut ambiguous = named.clone();
    ambiguous.id = Some(2);
    assert!(validate(&ambiguous).unwrap_err().contains("one target"));
    let mut role = step("click");
    role.name = Some("Run Code".into());
    role.role = Some("button".into());
    assert!(validate(&role).is_ok());
    role.role = Some("widget".into());
    assert!(validate(&role).unwrap_err().contains("role must be"));
    let mut role_only = step("click");
    role_only.id = Some(1);
    role_only.role = Some("button".into());
    assert!(validate(&role_only).unwrap_err().contains("needs name"));
    let mut blank = step("click");
    blank.name = Some("  ".into());
    assert!(validate(&blank).unwrap_err().contains("name must be"));
    let mut focus = step("focus");
    assert!(validate(&focus).unwrap_err().contains("focus needs window"));
    focus.window = Some("for-loop.txt - Notepad".into());
    assert!(validate(&focus).is_ok());

    let elements = vec![
        Element { role: "button", name: "Save".into(), value: String::new(), rect: (0, 0, 10, 10) },
        Element { role: "link", name: "save".into(), value: String::new(), rect: (0, 0, 20, 20) },
        Element { role: "edit", name: "Search".into(), value: String::new(), rect: (0, 0, 30, 30) },
    ];
    assert_eq!(matching_element_indices(&elements, "Save", None), vec![0, 1]);
    assert_eq!(matching_element_indices(&elements, "save", Some("button")), vec![0]);
    assert_eq!(matching_element_indices(&elements, "SAVE", Some("link")), vec![1]);
    assert!(matching_element_indices(&elements, "Missing", None).is_empty());
    assert!(matching_element_indices(&elements, " ", None).is_empty());
}

#[test] fn latest_notes_keep_the_newest_per_app() {
    let file = (1..=5).map(|i| json!({"app":"msedge.exe","text":format!("n{i}")}).to_string()).collect::<Vec<_>>().join("\n")
        + "\n{\"app\":\"notepad.exe\",\"text\":\"other\"}\nnot json";
    assert_eq!(latest_notes(&file, "MSEdge.exe"), vec!["n3", "n4", "n5"]);
    assert!(latest_notes(&file, "").is_empty());
}

#[test] #[ignore = "reads the live desktop"] fn probe_look_front_window() {
    let started = std::time::Instant::now();
    let text = look_settled(false).unwrap();
    println!("{} ms\n{text}", started.elapsed().as_millis());
}

#[test] #[ignore = "reads a live window named by PROBE_TITLE"] fn probe_read_window_by_title() {
    let wanted = std::env::var("PROBE_TITLE").unwrap();
    let listed = crate::system::app_control::list_windows();
    let window = listed["windows"].as_array().unwrap().iter().find(|w| w.to_string().contains(&wanted)).expect("window").clone();
    println!("{window}");
    let hwnd = window["window_id"].as_u64().unwrap() as usize as windows_sys::Win32::Foundation::HWND;
    let started = std::time::Instant::now();
    let (title, process, elements) = read_window(hwnd).unwrap();
    println!("{} ms, {} elements\n{}", started.elapsed().as_millis(), elements.len(), render(&title, &process, &elements, &[]));
}

#[test] fn same_view_ignores_positions_but_not_names() {
    let el = |name: &str, x: i32| Element { role: "link", name: name.into(), value: String::new(), rect: (x, 0, x + 5, 5) };
    let a = ("YouTube".to_string(), "msedge.exe".to_string(), vec![el("Home", 0), el("lofi", 10)]);
    let moved = ("YouTube".to_string(), "msedge.exe".to_string(), vec![el("Home", 3), el("lofi", 13)]);
    let loaded = ("YouTube".to_string(), "msedge.exe".to_string(), vec![el("Home", 0), el("lofi", 10), el("next", 20)]);
    assert!(same_view(&a, &moved));
    assert!(!same_view(&a, &loaded));
}

#[test] #[ignore = "live probe: types into a new Notepad tab on the owner desktop"] fn probe_typing_methods_in_notepad() {
    let paragraph = "\nArtificial intelligence has evolved from rule-based programs in the 1950s to systems that learn from data. Early researchers, such as Turing and McCarthy, asked whether machines could think. Today, neural networks write, see and speak; however, they still make mistakes. The next decade will test whether we can build AI that is useful, safe and fair. ";
    let text = paragraph.repeat(5);
    assert!(crate::system::app_control::focus("Notepad").get("ok") == Some(&json!(true)), "open Notepad first");
    for real_keys in [false, true] {
        crate::act::input::send_global_hotkey(&["ctrl".into(), "n".into()]).unwrap();
        std::thread::sleep(Duration::from_millis(800));
        let started = std::time::Instant::now();
        crate::act::input::send_text_paced(&text, crate::act::input::TYPE_PACE, real_keys, &|| false).unwrap();
        std::thread::sleep(Duration::from_millis(500));
        let field = focused_text().unwrap_or_default().replace('\r', "\n");
        assert!(!real_keys || typed_appeared("", &focused_text().unwrap_or_default(), &text), "real keys keep every line break");
        let wrong = field.chars().zip(text.chars()).filter(|(a, b)| a != b).count() + field.chars().count().abs_diff(text.chars().count());
        eprintln!("real_keys={real_keys} exact={} typed={} chars={} wrong_positions={wrong} secs={:.1}", typed_appeared("", &field, &text), text.chars().count(), field.chars().count(), started.elapsed().as_secs_f32());
    }
}

#[test] fn typed_text_must_be_new_not_already_there() {
    assert!(typed_appeared("intro", "intro\r\nhello\r\nworld", "hello\nworld"));
    assert!(typed_appeared("", "Title\r\rFirst paragraph.\rSecond.", "Title\n\nFirst paragraph.\nSecond."));
    assert!(!typed_appeared("", "First paragraph.Second.", "First paragraph.\nSecond."));
    assert!(!typed_appeared("hello world", "hello world", "hello"), "text already in the field is not proof");
    assert!(typed_appeared("hello world", "hello world hello", "hello"));
}

#[test] fn a_listed_window_step_acts_only_while_that_window_is_in_front() {
    assert!(same_window_verdict(7, false, Some(7)).is_ok());
    assert!(same_window_verdict(9, false, Some(7)).unwrap_err().contains("look again"));
    assert!(same_window_verdict(7, true, Some(7)).unwrap_err().contains("Charlie's own window"));
    assert!(same_window_verdict(9, false, None).unwrap_err().contains("look first"));
}

#[test] fn coordinate_steps_do_not_need_the_listed_window() {
    let parsed = |value: Value| serde_json::from_value::<Step>(value).unwrap();
    let binding = |step: Step| window_binding(&step);
    assert_eq!(binding(parsed(json!({"action":"click","x":10.0,"y":20.0}))), WindowBinding::None);
    assert_eq!(binding(parsed(json!({"action":"double_click","x":10.0,"y":20.0}))), WindowBinding::None);
    assert_eq!(binding(parsed(json!({"action":"right_click","x":10.0,"y":20.0}))), WindowBinding::None);
    assert_eq!(binding(parsed(json!({"action":"click","id":3}))), WindowBinding::Listed);
    assert_eq!(binding(parsed(json!({"action":"type","x":10.0,"y":20.0,"text":"hi"}))), WindowBinding::None);
    assert_eq!(binding(parsed(json!({"action":"type","id":3,"text":"hi"}))), WindowBinding::Listed);
    assert_eq!(binding(parsed(json!({"action":"type","text":"hi"}))), WindowBinding::Listed);
    assert_eq!(binding(parsed(json!({"action":"type","y":20.0,"text":"hi"}))), WindowBinding::Listed);
    assert_eq!(binding(parsed(json!({"action":"drag","x":1.0,"y":2.0,"to_x":3.0,"to_y":4.0}))), WindowBinding::None);
    assert_eq!(binding(parsed(json!({"action":"drag","id":1,"x":2.0,"y":3.0,"to_x":4.0,"to_y":5.0}))), WindowBinding::Listed);
    assert_eq!(binding(parsed(json!({"action":"scroll","x":10.0,"y":20.0}))), WindowBinding::None);
    assert_eq!(binding(parsed(json!({"action":"scroll","id":3}))), WindowBinding::Listed);
    assert_eq!(binding(parsed(json!({"action":"key","keys":["ctrl","a"]}))), WindowBinding::Listed);
    assert_eq!(binding(parsed(json!({"action":"click","name":"Run Code"}))), WindowBinding::Listed);
    assert_eq!(binding(parsed(json!({"action":"focus","window":"Notepad"}))), WindowBinding::None);
    assert_eq!(binding(step("photo")), WindowBinding::None);
}

#[test] fn coordinate_actions_follow_a_new_foreground_window() {
    assert_eq!(foreground_sync(Some(7), 7, false), ForegroundSync::Keep);
    assert_eq!(foreground_sync(Some(7), 9, false), ForegroundSync::Adopt(9));
    assert_eq!(foreground_sync(None, 9, false), ForegroundSync::Adopt(9));
    assert_eq!(foreground_sync(Some(7), 7, true), ForegroundSync::Clear, "Charlie in front");
    assert_eq!(foreground_sync(Some(7), 0, false), ForegroundSync::Clear, "no foreground window");
}

#[test] fn coordinate_typing_requires_the_clicked_window_to_be_in_front() {
    assert!(click_target_verdict(Some(9), 9, false).is_ok());
    assert!(click_target_verdict(Some(9), 7, false).is_err());
    assert!(click_target_verdict(Some(9), 9, true).is_err(), "Charlie in front");
    assert!(click_target_verdict(None, 9, false).is_err());
    assert!(!click_alignment(Some(0), 9));
    assert!(click_alignment(Some(9), 9));
    assert!(!click_alignment(Some(9), 7));
}

#[test] fn partial_coordinates_are_rejected_for_typing() {
    let mut partial = step("type");
    partial.text = Some("hi".into());
    partial.x = Some(500.0);
    assert!(validate(&partial).unwrap_err().contains("x and y must be given together"));
    partial.y = Some(250.0);
    assert!(validate(&partial).is_ok());
}

#[test] fn lessons_dedupe_and_keep_the_newest_per_app() {
    let mut file = String::new();
    for i in 1..=5 {
        file = with_lesson(&file, "Notepad.exe", &format!("n{i}"));
    }
    file = with_lesson(&file, "msedge.exe youtube.com", "search is at the top");
    file = with_lesson(&file, "notepad.exe", "n3");
    assert_eq!(latest_notes(&file, "notepad.exe"), vec!["n4", "n5", "n3"]);
    assert_eq!(file.lines().count(), 4, "{file}");
    assert_eq!(latest_notes(&file, "msedge.exe youtube.com"), vec!["search is at the top"]);
}

#[test] fn browser_lessons_key_on_the_site() {
    let bar = |value: &str| Element { role: "edit", name: "Address and search bar".into(), value: value.into(), rect: (0, 0, 1, 1) };
    assert_eq!(lesson_key("msedge.exe", &[bar("https://www.youtube.com/watch?v=1")]), "msedge.exe youtube.com");
    assert_eq!(lesson_key("chrome.exe", &[bar("github.com/user/repo")]), "chrome.exe github.com");
    assert_eq!(lesson_key("msedge.exe", &[bar("lofi music")]), "msedge.exe", "a search, not a site");
    assert_eq!(lesson_key("Notepad.exe", &[bar("x.com")]), "notepad.exe");
}

#[test] fn open_refuses_terminals_and_the_step_runner_honors_stop() {
    let mut open = step("open");
    open.app = Some("PowerShell".into());
    assert!(validate(&open).unwrap_err().contains("shell_run"));
    open.app = Some("Notepad".into());
    assert!(validate(&open).is_ok());
    assert_eq!(run(&[step("wait")], &|| true, &mut |_| Ok(())), Err("stopped".into()));
}

#[test] fn multiline_typing_avoids_real_enter_keys_except_in_notepad() {
    assert!(typing_unicode_mode("line one\nline two", false));
    assert!(!typing_unicode_mode("line one", false));
    assert!(!typing_unicode_mode("line one\nline two", true));
}

#[test] fn retype_counts_keystrokes_not_stored_line_breaks() {
    assert_eq!(inserted_keystrokes("intro", "intro hello\r\nworld"), 12);
    assert_eq!(inserted_keystrokes("a\r\nb", "a\r\nb\rc"), 2);
    assert_eq!(inserted_keystrokes("long text", "short"), 0);
}

#[test] fn terminals_and_the_run_box_count_as_command_lines() {
    for app in ["PowerShell", "powershell.exe", "pwsh.exe", "cmd.exe", "WindowsTerminal.exe", "Windows Terminal", "wsl", "Ubuntu", "Run"] {
        assert!(is_command_line_app(app), "{app}");
    }
    for app in ["Notepad", "notepad.exe", "msedge.exe", "Spotify", "Word"] {
        assert!(!is_command_line_app(app), "{app}");
    }
    assert!(command_line_window("explorer.exe", "#32770", "Run"));
    assert!(!command_line_window("explorer.exe", "CabinetWClass", "Run"));
    assert!(command_line_window("cmd.exe", "ConsoleWindowClass", "C:\\WINDOWS\\system32\\cmd.exe"));
}

#[test] fn editor_terminal_panels_count_as_command_lines() {
    assert!(editor_terminal_focused("code.exe", "xterm-helper-textarea", "Terminal 1", ""));
    assert!(editor_terminal_focused("cursor.exe", "", "Terminal 2, PowerShell", ""));
    assert!(editor_terminal_focused("code.exe", "", "", "workbench.panel.terminal"));
    assert!(!editor_terminal_focused("code.exe", "monaco-editor", "main.rs", ""));
    assert!(!editor_terminal_focused("notepad.exe", "xterm-helper-textarea", "", ""));
}

#[test] fn clip_flattens_and_bounds_text() {
    assert_eq!(clip("a\n  b", 10), "a b");
    assert_eq!(clip("abcdef", 3), "abc…");
}

#[test]
fn screen_items_keep_controls_on_the_monitor_and_add_text_no_control_names() {
    let control = |name: &str, rect| Element { role: "button", name: name.into(), value: String::new(), rect };
    let line = |text: &str, rect| crate::platform::ocr::OcrWord { text: text.into(), rect };
    let controls = on_monitor(vec![control("Save", (10, 10, 90, 40)), control("Elsewhere", (2000, 10, 2100, 40))], (0, 0, 1920, 1080));
    let items = with_screen_text(controls, vec![line("save", (20, 15, 60, 35)), line("Checkmate in 3", (500, 300, 700, 330)), line("  ", (0, 0, 5, 5))]);
    let names: Vec<_> = items.iter().map(|e| (e.role, e.name.as_str())).collect();
    assert_eq!(names, vec![("button", "Save"), ("text", "Checkmate in 3")]);
}

#[test]
#[ignore = "reads the live desktop"]
fn probe_screen_items() {
    let monitor = crate::platform::monitors::active_monitor_rect().expect("monitor");
    let started = std::time::Instant::now();
    let (_, _, frame) = crate::platform::screen_capture::capture_question(monitor).expect("capture");
    let captured = started.elapsed();
    let items = screen_items(monitor, frame.as_ref());
    println!("capture {captured:?}, items {:?}, {} chars", started.elapsed() - captured, items.text.chars().count());
    let mut roles = std::collections::BTreeMap::new();
    for element in &items.snapshot.elements {
        *roles.entry(element.role).or_insert(0) += 1;
    }
    println!("{roles:?}");
}
