use super::*;

fn step(action: &str) -> Step {
    serde_json::from_value(json!({ "action": action })).unwrap()
}

fn element(role: &'static str, name: &str, value: &str, rect: (i32, i32, i32, i32)) -> Element {
    Element {
        id: 0,
        role,
        name: name.into(),
        value: value.into(),
        rect,
        window: 7,
        window_title: "App".into(),
        source: ItemSource::Uia,
        runtime_id: Some("7,1".into()),
        password: false,
        enabled: true,
        offscreen: false,
    }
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
        element("edit", "Search", "lofi", (0, 0, 10, 10)),
        element("button", "Play", "", (0, 0, 10, 10)),
    ];
    let text = render("YouTube", "msedge.exe", &elements, &["Search box is at the top".into()]);
    assert!(text.contains("[1] edit \"Search\" = \"lofi\""), "{text}");
    assert!(text.contains("[2] button \"Play\""), "{text}");
    assert!(text.contains("Lesson from before: Search box is at the top"), "{text}");
    assert!(render("Game", "game.exe", &[], &[]).contains("use a photo"));
}

#[test] fn render_bounds_the_list_and_states_omissions() {
    let elements: Vec<Element> = (0..200)
        .map(|i| element("button", &format!("Button number {i}"), "", (0, 0, 10, 10)))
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
        .map(|i| element("button", &format!("Button {}", i + 1), "", (0, 0, 1, 1)))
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
        element("button", "Save", "", (0, 0, 10, 10)),
        element("link", "save", "", (0, 0, 20, 20)),
        element("edit", "Search", "", (0, 0, 30, 30)),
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
    let text = look_settled(false, LookPage::First).unwrap();
    println!("{} ms\n{text}", started.elapsed().as_millis());
}

#[test] #[ignore = "reads a live window named by PROBE_TITLE"] fn probe_read_window_by_title() {
    let wanted = std::env::var("PROBE_TITLE").unwrap();
    let listed = crate::system::app_control::list_windows();
    let window = listed["windows"].as_array().unwrap().iter().find(|w| w.to_string().contains(&wanted)).expect("window").clone();
    println!("{window}");
    let hwnd = window["window_id"].as_u64().unwrap() as usize as isize;
    let started = std::time::Instant::now();
    let (title, process, elements) = read_window_for_platform(hwnd).unwrap();
    println!("{} ms, {} elements\n{}", started.elapsed().as_millis(), elements.len(), render(&title, &process, &elements, &[]));
}

#[test] fn same_view_ignores_positions_but_not_names() {
    let el = |name: &str, x: i32| element("link", name, "", (x, 0, x + 5, 5));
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
    assert_eq!(binding(parsed(json!({"action":"type","text":"hi"}))), WindowBinding::None);
    assert_eq!(binding(parsed(json!({"action":"type","y":20.0,"text":"hi"}))), WindowBinding::None);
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
    let bar = |value: &str| element("edit", "Address and search bar", value, (0, 0, 1, 1));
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
    let control = |name: &str, rect| element("button", name, "", rect);
    let line = |text: &str, rect| crate::platform::ocr::OcrWord { text: text.into(), rect };
    let controls = on_monitor(vec![control("Save", (10, 10, 90, 40)), control("Elsewhere", (2000, 10, 2100, 40))], (0, 0, 1920, 1080));
    let text = screen_text_elements(
        vec![line("save", (20, 15, 60, 35)), line("Checkmate in 3", (500, 300, 700, 330)), line("  ", (0, 0, 5, 5))],
        |_, _| Some((7, "App".into())),
    );
    let items = with_screen_text(&controls, text);
    let names: Vec<_> = controls.iter().chain(items.iter()).map(|e| (e.role, e.name.as_str())).collect();
    assert_eq!(names, vec![("button", "Save"), ("text", "Checkmate in 3")]);
}

#[test]
fn zero_area_and_covered_controls_are_dropped() {
    let controls = vec![
        element("button", "Keep", "", (10, 10, 90, 40)),
        element("button", "Covered", "", (200, 10, 300, 40)),
        element("button", "Zero", "", (500, 500, 500, 520)),
        element("button", "Flat", "", (500, 500, 520, 500)),
        element("button", "Unknown", "", (600, 600, 700, 640)),
    ];
    let kept = visible_controls(controls, |x, _| match x {
        50 => Some(7),
        250 => Some(9),
        650 => None,
        _ => Some(11),
    });
    let names: Vec<_> = kept.iter().map(|e| e.name.as_str()).collect();
    assert_eq!(names, vec!["Keep", "Unknown"]);
}

#[test]
fn ocr_lines_are_tagged_with_the_window_at_their_centre_and_other_windows_are_shown() {
    let line = |text: &str, rect| crate::platform::ocr::OcrWord { text: text.into(), rect };
    let lines = screen_text_elements(vec![line("Front text", (10, 10, 90, 30)), line("Behind text", (110, 10, 190, 30))], |x, _| {
        if x == 50 { Some((7, "Front".into())) } else { Some((9, "Behind - Notepad".into())) }
    });
    assert_eq!(lines[0].window, 7);
    assert_eq!(lines[0].window_title, "Front");
    assert_eq!(lines[1].window, 9);
    assert_eq!(lines[1].window_title, "Behind - Notepad");
    let (text, listed) = render_items("Front", "app.exe", 7, &[], &lines, &[], &Focus::default(), None, 2_000, 20);
    assert!(text.contains("(in \"Behind - Notepad\")"), "{text}");
    assert!(!text.contains("(in \"Front\")"), "{text}");
    assert_eq!(listed[1].window, 9);
}

#[test]
fn relevance_ranks_interactive_named_and_near_items_first() {
    let elements = vec![
        element("text", "Far text", "", (900, 900, 1000, 920)),
        element("button", "Far button", "", (900, 900, 1000, 940)),
        element("edit", "", "", (40, 40, 160, 80)),
        element("button", "Near button", "", (20, 20, 120, 60)),
    ];
    let order = ranked_indices(&elements, &Focus { cursor: Some((80, 50)), region: None }, None);
    assert_eq!(order, vec![3, 2, 1, 0]);
    let region = ranked_indices(&elements, &Focus { cursor: Some((80, 50)), region: Some((880, 880, 1020, 960)) }, None);
    assert_eq!(region[0], 1, "the circled area outweighs the cursor");
    assert!(relevance(&elements[3], &Focus { cursor: Some((80, 50)), region: None }, None) > relevance(&elements[1], &Focus { cursor: Some((80, 50)), region: None }, None));
}

#[test]
fn ocr_text_keeps_at_least_a_third_of_the_budget() {
    let controls: Vec<Element> = (0..200).map(|i| element("button", &format!("Control number {i} with a long label"), "", (0, 0, 10, 10))).collect();
    let lines: Vec<Element> = (0..200).map(|i| element("text", &format!("Screen text line {i}"), "", (0, 0, 10, 10))).collect();
    let (text, listed) = render_items("Busy", "msedge.exe", 7, &controls, &lines, &[], &Focus::default(), None, 4_000, 60);
    let text_count = listed.iter().filter(|e| e.role == "text").count();
    assert!(text_count >= 20, "text kept {text_count} of 60 items");
    let fixed = "Front window: \"Busy\" (msedge.exe). Items (point at or act on by id):".chars().count() + OMITTED_NOTE_RESERVE;
    let budget = 4_000 - fixed;
    let listed_text_chars: usize = listed.iter().filter(|e| e.role == "text").map(|e| element_line(e, 999, 7).chars().count()).sum();
    assert!(listed_text_chars >= budget / 3, "text chars {listed_text_chars} vs reserve {}", budget / 3);
    assert!(text.chars().count() <= 4_000, "{} chars", text.chars().count());
    assert!(listed.len() < controls.len() + lines.len());
    assert!(text.contains("more elements not listed"), "{text}");
}

#[test]
fn unnamed_icon_boxes_become_tagged_items_and_skip_existing_and_zero_area() {
    let existing = vec![element("button", "Save", "", (100, 100, 180, 140))];
    let icons = vec![
        crate::icon_detect::IconBox { rect: (100, 100, 180, 140), confidence: 0.9 },
        crate::icon_detect::IconBox { rect: (300, 300, 360, 360), confidence: 0.8 },
        crate::icon_detect::IconBox { rect: (500, 500, 500, 560), confidence: 0.7 },
    ];
    let items = icon_elements(&icons, &existing, |x, _| Some((if x == 330 { 9 } else { 7 }, if x == 330 { "Other".into() } else { "App".into() })));
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].role, "icon");
    assert_eq!(items[0].rect, (300, 300, 360, 360));
    assert_eq!(items[0].window, 9);
    assert_eq!(items[0].window_title, "Other");
}

#[test]
fn secondary_monitor_negative_coordinates_stay_on_that_monitor() {
    let monitor = (-1920, -360, 1920, 1080);
    let rect = (-1200, -180, -1000, -120);
    let (left, top, width, height) = crate::draw::draw_ops::physical_rect_to_canvas(rect, monitor).expect("on secondary monitor");
    assert!((left - (720.0 * 1280.0 / 1920.0)).abs() < 0.01);
    assert!((top - (180.0 * 720.0 / 1080.0)).abs() < 0.01);
    assert!((width - (200.0 * 1280.0 / 1920.0)).abs() < 0.01);
    let mut ops = vec![crate::draw::draw_ops::RawDrawOp {
        kind: crate::draw::draw_ops::DrawOpKind::Circle,
        x: None,
        y: None,
        w: None,
        h: None,
        to_x: None,
        to_y: None,
        text: None,
        element: None,
        to_element: None,
        id: Some(1),
        to_id: None,
        color: None,
        fill: None,
        closed: None,
        points: None,
        line_width: None,
        delay_ms: None,
        ttl_ms: None,
    }];
    crate::draw::draw_ops::place_on_items(&mut ops, monitor, |id| (id == 1).then_some(rect));
    let validated = crate::draw::draw_ops::validate_draw_ops(ops).expect("valid mark");
    assert!((validated[0].x - (left + width * 0.5)).abs() < 0.01, "mark centred on the negative-origin monitor item");
    assert!((validated[0].y - (top + height * 0.5)).abs() < 0.01);
    let vs = crate::act::input::VirtualScreen { x: -1920, y: -360, width: 3840, height: 1440 };
    let (nx, ny) = crate::act::input::normalized_absolute(-1200, -180, vs);
    assert!(nx < 32768 && ny < 32768, "negative desktop coordinates normalize inside the virtual desktop");
    let (px, py) = crate::act::input::screen_fraction_to_pixel(f64::from(nx) / 65535.0, f64::from(ny) / 65535.0, vs);
    assert!((px - (-1200)).abs() <= 1 && (py - (-180)).abs() <= 1, "{px},{py}");
}

#[test]
fn item_windows_drive_focus_before_an_id_step() {
    assert_eq!(focus_target(9, 7), Some(9));
    assert_eq!(focus_target(7, 7), None);
    assert_eq!(focus_target(0, 7), None);
    assert!(item_window_ready(9, 9, false));
    assert!(!item_window_ready(9, 7, false));
    assert!(!item_window_ready(9, 9, true));
    assert!(!item_window_ready(0, 0, false));
}

#[test]
#[ignore = "reads the live desktop"]
fn probe_screen_items() {
    let monitor = crate::platform::monitors::active_monitor_rect().expect("monitor");
    let reading = start_items_read();
    let started = std::time::Instant::now();
    let (_, _, frame) = crate::platform::screen_capture::capture_question(monitor).expect("capture");
    let captured = started.elapsed();
    let before_items = std::time::Instant::now();
    let items = reading.finish(monitor, frame.as_ref(), &Focus::default());
    let added = before_items.elapsed();
    println!("capture {captured:?}, items {added:?}, {} chars", items.text.chars().count());
    println!("charlie items: {} in {} ms", items.snapshot.elements.len(), added.as_millis());
    let mut roles = std::collections::BTreeMap::new();
    for element in &items.snapshot.elements {
        *roles.entry(element.role).or_insert(0) += 1;
    }
    println!("{roles:?}");
}

#[test] #[ignore = "reads the live desktop; repeats capture + items + local decision"]
fn probe_local_pipeline() {
    let monitor = crate::platform::monitors::active_monitor_rect().expect("monitor");
    let mut captures = Vec::new();
    let mut item_reads = Vec::new();
    let mut decisions = Vec::new();
    let mut matched = 0usize;
    for _ in 0..5 {
        let reading = start_items_read();
        let started = std::time::Instant::now();
        let (_, _, frame) = crate::platform::screen_capture::capture_question(monitor).expect("capture");
        let captured = started.elapsed();
        let before_items = std::time::Instant::now();
        let items = reading.finish(monitor, frame.as_ref(), &Focus::default());
        let added = before_items.elapsed();
        let elements = items.snapshot.elements.len();
        let _ = crate::act::use_items(Some(items));
        let candidates = crate::act::item_candidates();
        let query = candidates.iter().find(|c| !c.name.trim().is_empty()).map(|c| c.name.clone()).unwrap_or_else(|| "Save".into());
        let before_decide = std::time::Instant::now();
        let decision = crate::fast_lane::decide("auto", &query, candidates);
        let decided = before_decide.elapsed();
        if decision.auto_click {
            matched += 1;
        }
        println!("run capture {} ms, items {} ms ({} elements), decide {} ms -> {}", captured.as_millis(), added.as_millis(), elements, decided.as_millis(), decision.reason);
        captures.push(captured.as_secs_f64() * 1000.0);
        item_reads.push(added.as_secs_f64() * 1000.0);
        decisions.push(decided.as_secs_f64() * 1000.0);
    }
    let summary = |mut v: Vec<f64>| {
        v.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
        (v[0], v[v.len() / 2], *v.last().unwrap())
    };
    let (cmin, cmed, cmax) = summary(captures);
    let (imin, imed, imax) = summary(item_reads);
    let (dmin, dmed, dmax) = summary(decisions);
    println!("benchmark 5 runs: capture min {cmin:.0} median {cmed:.0} max {cmax:.0} ms; items min {imin:.0} median {imed:.0} max {imax:.0} ms; decide min {dmin:.2} median {dmed:.2} max {dmax:.2} ms; auto {matched}/5");
}

#[test]
fn live_click_canvas_centre_lands_monitor_centre() {
    let vs = crate::act::input::VirtualScreen { x: -1920, y: 0, width: 3840, height: 1080 };
    assert_eq!(crate::act::canvas_to_desktop((500.0, 500.0), (-1920, 0, 1920, 1080), vs), (250.0, 500.0));
    assert_eq!(crate::act::canvas_to_desktop((500.0, 500.0), (0, 0, 1920, 1080), vs), (750.0, 500.0));
    let single = crate::act::input::VirtualScreen { x: 0, y: 0, width: 1920, height: 1080 };
    assert_eq!(crate::act::canvas_to_desktop((500.0, 500.0), (0, 0, 1920, 1080), single), (500.0, 500.0));
}

#[test]
fn snapshot_items_have_generation_and_source() {
    let mut control = element("button", "Save", "", (10, 10, 90, 40));
    control.enabled = false;
    control.offscreen = true;
    control.runtime_id = Some("42,7".into());
    let mut ocr = element("text", "Hello from screen", "", (200, 200, 320, 230));
    ocr.source = ItemSource::Ocr;
    ocr.runtime_id = None;
    let mut icon = element("icon", "icon", "", (130, 10, 170, 50));
    icon.source = ItemSource::Icon;
    icon.runtime_id = None;
    let rendered = render_items_page(
        "App",
        "app.exe",
        7,
        &[control],
        &[ocr, icon],
        &[],
        &Focus::default(),
        None,
        4_000,
        20,
        1,
    );
    let snapshot = snapshot_with("app.exe".into(), 7, rendered.page, rendered.elements.clone());
    assert!(snapshot.generation >= 1);
    let summary = snapshot.summary();
    assert_eq!(summary.generation, snapshot.generation);
    let _ = (&summary.focused, summary.foreground);
    assert_eq!(
        summary.items.iter().map(|item| item.id).collect::<Vec<_>>(),
        (1..=summary.items.len()).collect::<Vec<_>>()
    );
    let _: &[crate::act::ItemSnapshot] = &summary.items;
    let _: Option<crate::act::ScreenSummary> = crate::act::current_summary();
    let sources: Vec<&str> = summary.items.iter().map(|item| item.source).collect();
    assert!(sources.contains(&"uia") && sources.contains(&"ocr") && sources.contains(&"icon"), "{sources:?}");
    let uia = snapshot.elements.iter().find(|element| element.source == ItemSource::Uia).expect("uia item");
    assert_eq!(uia.runtime_id.as_deref(), Some("42,7"));
    assert!(!uia.enabled);
    assert!(uia.offscreen);
    let ocr = snapshot.elements.iter().find(|element| element.source == ItemSource::Ocr).expect("ocr item");
    assert_eq!(ocr.runtime_id, None);
    assert!(ocr.enabled && !ocr.offscreen);
    let icon = snapshot.elements.iter().find(|element| element.source == ItemSource::Icon).expect("icon item");
    assert_eq!(icon.runtime_id, None);
    assert!(icon.enabled && !icon.offscreen);
    let later = snapshot_with("app.exe".into(), 7, 1, Vec::new());
    assert!(later.generation > snapshot.generation, "{} > {}", later.generation, snapshot.generation);
    let items = Items { text: rendered.text, snapshot };
    assert_eq!(items.generation(), items.snapshot.generation);
    assert_eq!(items.summary().items, summary.items);
    assert_eq!(ItemSource::Uia.as_str(), "uia");
    assert_eq!(ItemSource::Ocr.as_str(), "ocr");
    assert_eq!(ItemSource::Icon.as_str(), "icon");
}

#[test]
fn icon_items_get_position_labels() {
    let search = element("button", "Search", "", (100, 100, 140, 140));
    let icon = |rect| {
        let mut element = element("icon", "icon", "", rect);
        element.source = ItemSource::Icon;
        element
    };
    let icons = vec![
        icon((160, 100, 200, 140)),
        icon((40, 100, 80, 140)),
        icon((100, 160, 140, 200)),
        icon((100, 40, 140, 80)),
    ];
    let (text, listed) = render_items(
        "App",
        "app.exe",
        7,
        &[search],
        &icons,
        &[],
        &Focus::default(),
        None,
        4_000,
        20,
    );
    assert!(text.contains("[2] icon \"right of #1 Search\""), "{text}");
    assert!(text.contains("[3] icon \"left of #1 Search\""), "{text}");
    assert!(text.contains("[4] icon \"below #1 Search\""), "{text}");
    assert!(text.contains("[5] icon \"above #1 Search\""), "{text}");
    assert!(listed.iter().filter(|element| element.role == "icon").all(|element| element.name.contains("#1 Search")));
    let lone = icon((10, 10, 50, 50));
    let (text, listed) = render_items("App", "app.exe", 7, &[], &[lone], &[], &Focus::default(), None, 2_000, 10);
    assert_eq!(listed[0].name, "icon");
    assert!(text.contains("[1] icon \"icon\""), "{text}");
}

#[test]
fn ranking_keeps_last_target() {
    let mut controls: Vec<Element> = (0..80)
        .map(|i| {
            let x = 10 + (i % 8) * 30;
            let y = 10 + (i / 8) * 30;
            element("button", &format!("Button {i}"), "", (x, y, x + 24, y + 20))
        })
        .collect();
    controls.push(element("button", "Far target", "", (3000, 3000, 3060, 3060)));
    let target_index = controls.len() - 1;
    let target = controls[target_index].rect;
    let focus = Focus { cursor: Some((20, 20)), region: None };
    let ranked = ranked_indices(&controls, &focus, Some(target));
    assert_eq!(ranked[0], target_index);
    assert!(relevance(&controls[target_index], &focus, Some(target)) > relevance(&controls[0], &focus, None));
    let (_, listed) = render_items("App", "app.exe", 7, &controls, &[], &[], &focus, Some(target), 4_000, 5);
    assert_eq!(listed.len(), 5);
    assert!(listed.iter().any(|element| element.name == "Far target"));
    let (_, first_only) = render_items("App", "app.exe", 7, &controls, &[], &[], &focus, Some(target), 4_000, 1);
    assert_eq!(first_only.len(), 1);
    assert_eq!(first_only[0].name, "Far target");
    assert_eq!(first_only[0].id, 1);
}

#[test]
fn item_pages_advance_and_wrap_to_first() {
    let controls: Vec<Element> = (0..7)
        .map(|i| element("button", &format!("Item {i}"), "", (i * 100, 0, i * 100 + 80, 40)))
        .collect();
    let render_page = |page| {
        render_items_page("App", "app.exe", 7, &controls, &[], &[], &Focus::default(), None, 4_000, 3, page)
    };
    let first = render_page(1);
    assert_eq!(first.page, 1);
    assert_eq!(first.elements.iter().map(|element| element.id).collect::<Vec<_>>(), vec![1, 2, 3]);
    assert_eq!(
        first.elements.iter().map(|element| element.name.as_str()).collect::<Vec<_>>(),
        vec!["Item 0", "Item 1", "Item 2"]
    );
    let second = render_page(2);
    assert_eq!(second.page, 2);
    assert_eq!(second.elements.iter().map(|element| element.id).collect::<Vec<_>>(), vec![1, 2, 3]);
    assert_eq!(
        second.elements.iter().map(|element| element.name.as_str()).collect::<Vec<_>>(),
        vec!["Item 3", "Item 4", "Item 5"]
    );
    let third = render_page(3);
    assert_eq!(third.page, 3);
    assert_eq!(third.elements.iter().map(|element| element.id).collect::<Vec<_>>(), vec![1]);
    assert_eq!(third.elements[0].name, "Item 6");
    let wrapped = render_page(9);
    assert_eq!(wrapped.page, 1);
    assert_eq!(wrapped.text, first.text);
    assert_eq!(wrapped.elements, first.elements);
    assert_eq!(look_page_number(LookPage::First, Some(4)), 1);
    assert_eq!(look_page_number(LookPage::Page(0), Some(4)), 1);
    assert_eq!(look_page_number(LookPage::Page(3), Some(1)), 3);
    assert_eq!(look_page_number(LookPage::Next, None), 1);
    assert_eq!(look_page_number(LookPage::Next, Some(2)), 3);
    let look_with_amount: Step = serde_json::from_value(json!({ "action": "look", "amount": 2 })).unwrap();
    assert_eq!(look_with_amount.amount, Some(2));
}

#[test]
fn raw_xy_outside_items_is_refused() {
    let elements = vec![element("button", "Save", "", (100, 100, 200, 200))];
    let vs = crate::act::input::VirtualScreen { x: 0, y: 0, width: 1000, height: 1000 };
    let error = resolve_xy_target(&elements, vs, 20.0, 20.0).unwrap_err();
    assert!(error.contains("target_not_in_list"), "{error}");
    assert!(error.contains("look again"), "{error}");
    assert!(resolve_xy_target(&[], vs, 150.0, 150.0).unwrap_err().contains("target_not_in_list"));
    assert!(resolve_xy_target(&elements, vs, 100.0, 100.0).is_ok(), "the top-left corner is inside");
    assert!(
        resolve_xy_target(&elements, vs, 200.0, 150.0).unwrap_err().contains("target_not_in_list"),
        "the right edge is outside"
    );
}

#[test]
fn raw_xy_inside_item_uses_item_centre() {
    let elements = vec![
        element("button", "Other", "", (0, 0, 50, 50)),
        element("button", "Save", "", (100, 100, 200, 200)),
    ];
    let vs = crate::act::input::VirtualScreen { x: 0, y: 0, width: 1000, height: 1000 };
    let (hit, point) = resolve_xy_target(&elements, vs, 115.0, 130.0).expect("inside Save");
    assert_eq!(hit.name, "Save");
    assert_eq!(point, (150, 150), "acts on the listed item's centre instead of the raw point");
    assert_ne!(point, (115, 130));
    let scaled = crate::act::input::VirtualScreen { x: 0, y: 0, width: 2000, height: 1000 };
    let elements = vec![element("button", "Wide", "", (1000, 500, 1200, 700))];
    let (hit, point) = resolve_xy_target(&elements, scaled, 550.0, 600.0).expect("scaled hit");
    assert_eq!(hit.name, "Wide");
    assert_eq!(point, (1100, 600));
}

fn snapshot_of(elements: Vec<Element>) -> Snapshot {
    snapshot_with("app.exe".into(), 7, 1, elements)
}

#[test]
fn wait_condition_reads_latest_screen_snapshot() {
    let snapshot = snapshot_of(vec![element("button", "Done", "", (10, 10, 90, 40))]);
    *crate::lock_recovering(&LAST) = Some(snapshot);
    assert!(screen_has_text("done"), "case-insensitive control label");
    assert!(screen_has_text("DONE"));
    assert!(!screen_has_text("Save"));
    *crate::lock_recovering(&LAST) = None;
    assert!(!screen_has_text("done"));
}

#[test]
fn stale_id_rematch_by_runtime_id() {
    let mut stale = element("button", "Send", "", (10, 10, 110, 50));
    stale.runtime_id = Some("7,1".into());
    let snapshot = snapshot_of(vec![stale]);
    let mut decoy = element("button", "Send", "", (10, 10, 110, 50));
    decoy.runtime_id = Some("8,2".into());
    let mut moved = element("link", "Send now", "", (400, 300, 520, 360));
    moved.runtime_id = Some("7,1".into());
    let fresh = vec![decoy, moved];
    let grounded = ground_element_with(&snapshot, 1, true, |window| {
        assert_eq!(window, 7);
        Ok(fresh)
    })
    .expect("runtime id rematch");
    assert_eq!(grounded.name, "Send now", "runtime id wins over a same-name decoy even when moved and renamed");
    assert_eq!(grounded.rect, (400, 300, 520, 360));
    assert_eq!(grounded.runtime_id.as_deref(), Some("7,1"));

    assert!(
        !snapshot_is_stale_at(&snapshot, snapshot.read_at + Duration::from_millis(1_499), snapshot.frame_seq),
        "fresh before 1.5 s"
    );
    assert!(
        snapshot_is_stale_at(&snapshot, snapshot.read_at + Duration::from_millis(1_500), snapshot.frame_seq),
        "stale at 1.5 s"
    );
    assert!(
        snapshot_is_stale_at(&snapshot, snapshot.read_at, snapshot.frame_seq + 1),
        "stale after a frame change"
    );
}

#[test]
fn stale_id_no_match_is_target_lost() {
    let mut stale = element("button", "Save", "", (10, 10, 110, 50));
    stale.runtime_id = None;
    let snapshot = snapshot_of(vec![stale]);
    let fresh = vec![element("button", "Save", "", (400, 300, 520, 360))];
    let error = ground_element_with(&snapshot, 1, true, |_| Ok(fresh)).unwrap_err();
    assert!(error.contains("target_lost"), "{error}");
    assert!(error.contains("look again"), "{error}");

    let mut stale = element("button", "Save", "", (10, 10, 110, 50));
    stale.runtime_id = Some("7,1".into());
    let snapshot = snapshot_of(vec![stale]);
    let mut other = element("button", "Save", "", (10, 10, 110, 50));
    other.runtime_id = Some("7,9".into());
    let error = ground_element_with(&snapshot, 1, true, |_| Ok(vec![other])).unwrap_err();
    assert!(error.contains("target_lost") && error.contains("look again"), "{error}");

    let mut stale = element("button", "Save", "", (0, 0, 100, 100));
    stale.runtime_id = None;
    let snapshot = snapshot_of(vec![stale]);
    let fresh = vec![element("button", "Save", "", (60, 0, 160, 100))];
    assert!(
        ground_element_with(&snapshot, 1, true, |_| Ok(fresh)).is_err(),
        "a partial overlap below IoU 0.5 is not a match"
    );
    let missing = ground_element_with(&snapshot, 2, false, |_| Ok(Vec::new())).unwrap_err();
    assert!(missing.contains("target_lost") && missing.contains("look again"), "{missing}");

    let mut old = element("button", "Save", "", (0, 0, 100, 100));
    old.runtime_id = None;
    let mut overlapping = element("button", "Save", "", (0, 0, 80, 100));
    overlapping.runtime_id = None;
    let matched = rematch_element(&old, &[overlapping]).expect("same role+name with IoU >= 0.5");
    assert_eq!(matched.rect, (0, 0, 80, 100));
}

#[test]
fn no_click_without_grounded_id() {
    let elements = vec![
        element("button", "Other", "", (0, 0, 50, 50)),
        element("button", "Save", "", (100, 100, 200, 200)),
    ];
    let vs = crate::act::input::VirtualScreen { x: 0, y: 0, width: 1000, height: 1000 };
    let click = |value: Value| serde_json::from_value::<Step>(value).unwrap();
    let bare = click(json!({ "action": "click" }));
    let error = grounded_item_id(&bare, &elements, Some(vs)).unwrap_err();
    assert!(error.contains("grounded element id") && error.contains("look again"), "{error}");
    assert!(validate(&bare).unwrap_err().contains("needs id"));
    assert_eq!(grounded_item_id(&click(json!({ "action": "click", "name": "Save" })), &elements, Some(vs)), Ok(2), "exact name resolves to snapshot id");
    let missing = grounded_item_id(&click(json!({ "action": "click", "name": "Missing" })), &elements, Some(vs)).unwrap_err();
    assert!(missing.contains("target_not_in_list") && missing.contains("look again"), "{missing}");
    let unknown = grounded_item_id(&click(json!({ "action": "click", "id": 9 })), &elements, Some(vs)).unwrap_err();
    assert!(unknown.contains("look again"), "{unknown}");
    let outside = grounded_item_id(&click(json!({ "action": "click", "x": 500.0, "y": 500.0 })), &elements, Some(vs)).unwrap_err();
    assert!(outside.contains("target_not_in_list") && outside.contains("look again"), "{outside}");
    assert_eq!(
        grounded_item_id(&click(json!({ "action": "click", "x": 115.0, "y": 130.0 })), &elements, Some(vs)),
        Ok(2),
        "raw x,y inside a listed item resolves to that item id"
    );
}

#[test]
fn no_type_without_grounded_id() {
    let elements = vec![
        element("edit", "Search", "", (100, 100, 300, 140)),
        element("edit", "Message", "", (100, 200, 300, 240)),
    ];
    let vs = crate::act::input::VirtualScreen { x: 0, y: 0, width: 1000, height: 1000 };
    let typed = |value: Value| serde_json::from_value::<Step>(value).unwrap();
    let bare = typed(json!({ "action": "type", "text": "hello" }));
    let error = grounded_item_id(&bare, &elements, Some(vs)).unwrap_err();
    assert!(error.contains("grounded element id") && error.contains("look again"), "{error}");
    assert!(validate(&bare).is_ok(), "typing into the focused field needs no target");
    assert_eq!(
        grounded_item_id(&typed(json!({ "action": "type", "id": 2, "text": "hello" })), &elements, Some(vs)),
        Ok(2)
    );
    assert_eq!(
        grounded_item_id(&typed(json!({ "action": "type", "name": "Search", "text": "hello" })), &elements, Some(vs)),
        Ok(1)
    );
    let missing = grounded_item_id(&typed(json!({ "action": "type", "name": "Nope", "text": "hello" })), &elements, Some(vs)).unwrap_err();
    assert!(missing.contains("look again"), "{missing}");
    let outside = grounded_item_id(&typed(json!({ "action": "type", "x": 900.0, "y": 900.0, "text": "hello" })), &elements, Some(vs)).unwrap_err();
    assert!(outside.contains("target_not_in_list") && outside.contains("look again"), "{outside}");
    assert_eq!(
        grounded_item_id(&typed(json!({ "action": "type", "x": 150.0, "y": 120.0, "text": "hello" })), &elements, Some(vs)),
        Ok(1),
        "raw x,y inside a listed field resolves to that field id"
    );
}

#[test]
fn below_gate_asks_instead_of_acting() {
    use crate::brain::judge::{JudgeThresholds, PickDecision, PickGate, PickResult};
    let elements = vec![
        element("button", "Save", "", (10, 20, 90, 50)),
        element("button", "Cancel", "", (100, 20, 180, 50)),
    ];
    let thresholds = JudgeThresholds::default();
    let pick = |scores: Vec<f32>, absent: f32| {
        let top = scores.first().copied().unwrap_or(0.0);
        PickResult { id: Some(0), scores, absent, confidence: top }
    };
    let low_top = pick(vec![0.84, 0.10], 0.05);
    assert_eq!(low_top.decision(thresholds), PickDecision::LookAgain { gate: PickGate::Top });
    assert!(!low_top.confident(thresholds));
    let low_margin = pick(vec![0.95, 0.92], 0.01);
    assert_eq!(low_margin.decision(thresholds), PickDecision::LookAgain { gate: PickGate::Margin });
    let none_runner_up = pick(vec![0.90], 0.87);
    let loose_absent = JudgeThresholds { absent: 0.95, ..thresholds };
    assert_eq!(none_runner_up.decision(loose_absent), PickDecision::LookAgain { gate: PickGate::Margin }, "none counts as runner-up");
    let absent_high = pick(vec![0.99], 0.5);
    assert_eq!(absent_high.decision(thresholds), PickDecision::LookAgain { gate: PickGate::Absent });
    let above = pick(vec![0.95, 0.10], 0.02);
    assert_eq!(above.decision(thresholds), PickDecision::Act(0));
    assert!(above.confident(thresholds));

    for refused in [&low_top, &low_margin, &absent_high] {
        let error = ground_named_with_judge(&elements, "Save", None, 0, thresholds, |_, _| (*refused).clone()).unwrap_err();
        assert!(error.contains("look again") || error.contains("ask"), "grounding must ask or look again: {error}");
    }
}

#[test]
fn phrase_grounding_uses_judge_and_refuses_when_unsure() {
    use crate::brain::judge::{HeuristicsJudge, Judge, JudgeThresholds, PickResult};
    let elements = vec![
        element("button", "Save", "", (10, 20, 90, 50)),
        element("button", "Cancel", "", (100, 20, 180, 50)),
    ];
    let picked = ground_named_with_judge(&elements, "save changes", None, 0, JudgeThresholds::default(), |_, _| PickResult {
        id: Some(0),
        scores: vec![0.97, 0.01],
        absent: 0.01,
        confidence: 0.97,
    })
    .expect("phrase pick");
    assert_eq!(picked.name, "Save");
    let refused = ground_named_with_judge(&elements, "Delete", None, 0, JudgeThresholds::default(), |goal, candidates| {
        HeuristicsJudge.pick(goal, candidates).unwrap_or_else(|_| PickResult::empty(candidates.len()))
    })
    .unwrap_err();
    assert!(refused.contains("target_not_in_list") && refused.contains("look again"), "{refused}");
    let duplicates = vec![element("button", "Save", "", (10, 20, 90, 50)), element("button", "Save", "", (100, 20, 180, 50))];
    let ambiguous = ground_named_with_judge(&duplicates, "Save", None, 2, JudgeThresholds::default(), |_, candidates| PickResult::empty(candidates.len())).unwrap_err();
    assert!(ambiguous.contains("ambiguous") && ambiguous.contains("look again"), "{ambiguous}");
}

fn click_step() -> Step {
    serde_json::from_value(json!({ "action": "click", "name": "Save" })).unwrap()
}

fn click_signals() -> StepSignals {
    StepSignals {
        target_present: true,
        target_name: Some("Save".into()),
        target_rect: Some((100, 100, 200, 140)),
        target_frame_rect: Some((100, 100, 200, 140)),
        ..Default::default()
    }
}

#[test]
fn verify_click_changed_by_event() {
    let step = click_step();
    let before = click_signals();
    let after = click_signals();
    let mut judge_called = false;
    let outcome = verify_step(&step, Some("Save"), &before, &after, Some("Save"), None, |action, label, _b, _a, evidence| {
        judge_called = true;
        assert_eq!(action, "click");
        assert!(label.contains("Save"), "{label}");
        assert!(evidence.contains("uia_event_target"), "{evidence}");
        false
    });
    assert_eq!(outcome, VerifyOutcome::Changed);
    assert!(outcome.is_changed());
    assert!(judge_called, "verify_step still asks judge.done with the evidence");
    let clicked = verify_step(&step, Some("Save"), &before, &after, Some("Save"), None, |_, _, _, _, _| false);
    assert_eq!(clicked, VerifyOutcome::Changed);
}

#[test]
fn verify_click_no_change() {
    let step = click_step();
    let before = click_signals();
    let after = click_signals();
    let outcome = verify_step(&step, Some("Save"), &before, &after, None, None, |_, _, _, _, evidence| {
        assert_eq!(evidence, "no_change");
        false
    });
    assert_eq!(outcome, VerifyOutcome::NoChange);
    assert!(outcome.is_no_change());
    assert!(!outcome.is_changed());
    let judged = verify_step(&step, Some("Save"), &before, &after, None, None, |_, _, _, _, _| true);
    assert_eq!(judged, VerifyOutcome::Changed);
}

#[test]
fn change_elsewhere_is_not_success() {
    let step = click_step();
    let before = click_signals();
    let after = click_signals();
    let elsewhere = crate::frame_gate::ChangedBox { left: 300, top: 300, right: 360, bottom: 360 };
    let outcome = verify_step(&step, Some("Save"), &before, &after, None, Some(elsewhere), |_, _, _, _, evidence| {
        assert!(evidence.starts_with("changed_elsewhere"), "{evidence}");
        true
    });
    assert_eq!(outcome, VerifyOutcome::ChangedElsewhere);
    assert!(!outcome.is_changed());
    assert!(outcome.is_no_change());
    let overlapping = crate::frame_gate::ChangedBox { left: 120, top: 110, right: 160, bottom: 130 };
    let changed = verify_step(&step, Some("Save"), &before, &after, None, Some(overlapping), |_, _, _, _, _| false);
    assert_eq!(changed, VerifyOutcome::Changed);
    let policy = crate::act::failure_policy(crate::behavior::ControlMode::Drive, "click", "Save", outcome, 1, true);
    assert_eq!(policy, crate::act::StepDecision::RetryViaUiaInvoke);
}

#[test]
fn done_spoken_only_after_verify_changed() {
    let step = click_step();
    let before = click_signals();
    let after = click_signals();
    let changed = verify_step(&step, Some("Save"), &before, &after, Some("Save"), None, |_, _, _, _, _| false);
    let no_change = verify_step(&step, Some("Save"), &before, &after, None, None, |_, _, _, _, _| false);
    let elsewhere = crate::frame_gate::ChangedBox { left: 300, top: 300, right: 360, bottom: 360 };
    let changed_elsewhere = verify_step(&step, Some("Save"), &before, &after, None, Some(elsewhere), |_, _, _, _, _| false);
    let lost_before = StepSignals { target_lost: true, ..before.clone() };
    let target_lost = verify_step(&step, Some("Save"), &lost_before, &after, None, None, |_, _, _, _, _| false);
    assert_eq!((changed, no_change, changed_elsewhere, target_lost), (
        VerifyOutcome::Changed,
        VerifyOutcome::NoChange,
        VerifyOutcome::ChangedElsewhere,
        VerifyOutcome::TargetLost,
    ));
    assert_eq!(crate::act::gate_success_speech("Done.", Some(changed)), "Done.");
    assert!(crate::act::claims_success("Success!"));
    for outcome in [no_change, changed_elsewhere, target_lost] {
        assert!(!crate::act::allows_success_speech(Some(outcome)));
        for claim in ["Done.", "Success!", "Task completed.", "Clicked Save."] {
            let gated = crate::act::gate_success_speech(claim, Some(outcome));
            assert!(!crate::act::claims_success(&gated), "{outcome:?} {claim} -> {gated}");
            assert!(!gated.to_lowercase().contains("done") && !gated.to_lowercase().contains("success"), "{gated}");
            assert!(gated.contains("look again"), "{gated}");
        }
    }
    assert_eq!(crate::act::gate_success_speech("Clicked Save, nothing changed.", Some(no_change)), "Clicked Save, nothing changed.");
    assert!(!crate::act::claims_success("Clicked Save, nothing changed."));
    assert!(!crate::act::allows_success_speech(None));
}

#[test]
fn keyboard_route_offered_from_item_shortcut() {
    let item = |role: &'static str, name: &str| ItemSnapshot {
        id: 1,
        source: "uia",
        role,
        name: name.into(),
        value: String::new(),
        rect: (0, 0, 120, 30),
    };
    let route = keyboard_route("Save", &[item("menuitem", "Save Ctrl+S")]).expect("shortcut route");
    assert_eq!(route.keys, vec!["ctrl", "s"]);
    assert_eq!(route.label, "Save");
    let offer = route.offer();
    assert!(offer.contains("keyboard_route") && offer.contains("Ctrl+S") && offer.contains("key"), "{offer}");
    assert!(offer.contains("ctrl"));
    assert!(keyboard_route("Save", &[item("button", "Save")]).is_none());
    assert!(keyboard_route("Save", &[item("menuitem", "Cancel Ctrl+C")]).is_none());
    let shifted = keyboard_route("Save as", &[item("menuitem", "Save as (Ctrl+Shift+S)")]).expect("paren shortcut");
    assert_eq!(shifted.keys, vec!["ctrl", "shift", "s"]);
    assert!(keyboard_route("Run", &[item("menuitem", "Run Win+R")]).is_none(), "blocked Win+R is never offered");
    let access = keyboard_route("Save", &[item("menuitem", "&Save")]).expect("access key");
    assert_eq!(access.keys, vec!["alt", "s"]);
}

#[test]
fn absent_triggers_scroll_then_ask() {
    let mut scrolls = 0usize;
    let outcome = recover_absent("Publish", 0.8, 0.5, None, || false, |_| false, || {
        scrolls += 1;
        true
    });
    assert_eq!(scrolls, 3);
    match outcome {
        AbsentOutcome::Ask(message) => {
            assert!(message.contains("Publish") && message.contains("ask the user"), "{message}");
        }
        AbsentOutcome::Found => panic!("an absent target must not be found"),
    }
    let mut expanded = None;
    let mut menu_scrolls = 0usize;
    let outcome = recover_absent(
        "Save",
        0.9,
        0.5,
        Some("File"),
        || false,
        |menu| {
            expanded = Some(menu.to_string());
            false
        },
        || {
            menu_scrolls += 1;
            true
        },
    );
    assert_eq!(expanded.as_deref(), Some("File"));
    assert_eq!(menu_scrolls, 3);
    assert!(matches!(outcome, AbsentOutcome::Ask(_)));
    let mut low_scrolls = 0usize;
    let low = recover_absent("Save", 0.2, 0.5, None, || false, |_| false, || {
        low_scrolls += 1;
        true
    });
    assert_eq!(low_scrolls, 0);
    assert!(matches!(low, AbsentOutcome::Ask(_)));
    let mut found_scrolls = 0usize;
    let found = std::cell::Cell::new(false);
    let outcome = recover_absent("Save", 0.9, 0.5, None, || found.get(), |_| false, || {
        found_scrolls += 1;
        if found_scrolls >= 2 {
            found.set(true);
        }
        true
    });
    assert_eq!(outcome, AbsentOutcome::Found);
    assert_eq!(found_scrolls, 2);
}

#[test]
fn settle_wait_uses_events_and_caps() {
    let initial = ("App".to_string(), "app.exe".to_string(), vec![element("button", "Save", "", (0, 0, 10, 10))]);
    let loaded = ("App".to_string(), "app.exe".to_string(), vec![
        element("button", "Save", "", (0, 0, 10, 10)),
        element("button", "Done", "", (20, 0, 30, 10)),
    ]);
    let mut waits = Vec::new();
    let mut reads = 0usize;
    let settled = settle_view(
        initial.clone(),
        Duration::from_secs(2),
        &|| false,
        |timeout| {
            waits.push(timeout);
            waits.len() == 1
        },
        || {
            reads += 1;
            Ok(loaded.clone())
        },
        same_view,
    );
    assert_eq!(settled, loaded);
    assert_eq!(reads, 2, "read after the event and once quiet");
    assert!(waits.iter().all(|wait| *wait <= Duration::from_millis(180)), "{waits:?}");
    let mut ham_reads = 0usize;
    let started = Instant::now();
    let capped = settle_view(
        0usize,
        Duration::from_millis(5),
        &|| false,
        |_| true,
        || {
            ham_reads += 1;
            Ok(ham_reads)
        },
        |a, b| a == b,
    );
    assert!(started.elapsed() < Duration::from_millis(100));
    assert!(ham_reads >= 1);
    assert_eq!(capped, ham_reads);
}

fn ground_frame(width: u32, height: u32) -> GroundFrame {
    let mut bgra = vec![0u8; (width as usize) * (height as usize) * 4];
    for (index, pixel) in bgra.chunks_exact_mut(4).enumerate() {
        pixel[0] = (index % 251) as u8;
        pixel[1] = ((index * 3) % 251) as u8;
        pixel[2] = ((index * 7) % 251) as u8;
        pixel[3] = 255;
    }
    GroundFrame { width, height, bgra }
}

#[test]
fn canvas_fallback_only_when_no_items() {
    let capture_calls = std::cell::Cell::new(0usize);
    let chooser_calls = std::cell::Cell::new(0usize);
    let frame = ground_frame(160, 120);
    let capture = |_rect: (i32, i32, i32, i32)| -> Result<GroundFrame, String> {
        capture_calls.set(capture_calls.get() + 1);
        Ok(frame.clone())
    };
    let choose = |request: &GridChoiceRequest| -> Result<u32, String> {
        chooser_calls.set(chooser_calls.get() + 1);
        assert_eq!((request.columns, request.rows), (8, 6));
        assert!(!request.jpeg.is_empty());
        Ok(1)
    };
    let run = |elements: Vec<Element>, name: &str| {
        capture_calls.set(0);
        chooser_calls.set(0);
        let mut snapshot = snapshot_with("app.exe".into(), 7, 1, elements);
        let result = ground_canvas_item_with(&mut snapshot, name, (0, 0, 640, 480), &capture, &choose);
        (result.is_ok(), capture_calls.get(), chooser_calls.get(), snapshot.elements.len())
    };

    let crowded = vec![
        element("button", "One", "", (10, 10, 90, 40)),
        element("button", "Two", "", (100, 10, 180, 40)),
        element("button", "Three", "", (190, 10, 270, 40)),
    ];
    let (ok, captures, choices, len) = run(crowded, "Play");
    assert!(!ok, "three usable controls block the fallback");
    assert_eq!((captures, choices, len), (0, 0, 3));

    let mut text = element("text", "Play", "", (20, 20, 120, 50));
    text.source = ItemSource::Ocr;
    let (ok, captures, choices, _) = run(vec![element("button", "Other", "", (10, 10, 90, 40)), text], "Play");
    assert!(!ok, "a matching screen text item blocks the fallback");
    assert_eq!((captures, choices), (0, 0));

    let mut icon = element("icon", "Play", "", (10, 10, 90, 40));
    icon.source = ItemSource::Icon;
    let (ok, captures, choices, _) = run(vec![element("button", "Other", "", (10, 10, 90, 40)), icon], "Play");
    assert!(!ok, "a matching icon blocks the fallback");
    assert_eq!((captures, choices), (0, 0));

    let (ok, captures, choices, _) = run(vec![element("button", "Play", "", (10, 10, 90, 40))], "Play");
    assert!(!ok, "a matching named control blocks the fallback");
    assert_eq!((captures, choices), (0, 0));

    let (ok, captures, choices, len) = run(Vec::new(), "Play");
    assert!(ok, "an empty window falls back to the picture grid");
    assert_eq!((captures, choices, len), (1, 2, 1));

    let sparse = vec![
        element("button", "Zoom", "", (10, 10, 90, 40)),
        element("button", "Share", "", (100, 10, 180, 40)),
    ];
    let (ok, captures, choices, len) = run(sparse, "Play");
    assert!(ok, "fewer than three controls with no matching name falls back");
    assert_eq!((captures, choices, len), (1, 2, 3));
}

#[test]
fn grid_pick_becomes_ground_item() {
    let window_rect = (100, 200, 900, 800);
    let mut snapshot = snapshot_with("canvas.exe".into(), 7, 5, Vec::new());
    let generation = snapshot.generation;
    let frame = ground_frame(640, 480);
    let capture = |rect: (i32, i32, i32, i32)| {
        assert_eq!(rect, window_rect);
        Ok(frame.clone())
    };
    let choices = [11u32, 15u32];
    let call = std::cell::Cell::new(0usize);
    let choose = |request: &GridChoiceRequest| -> Result<u32, String> {
        assert_eq!((request.columns, request.rows), (8, 6));
        assert_eq!(request.target, "Play");
        assert!(request.jpeg.len() > 2, "the grid picture is encoded");
        let index = call.get();
        call.set(index + 1);
        Ok(choices[index])
    };
    let element = ground_canvas_item_with(&mut snapshot, "Play", window_rect, &capture, &choose).expect("grounded item");
    assert_eq!(call.get(), 2, "one pick on the window and one refined pick on the cell");
    assert_eq!(element.id, 1);
    assert_eq!(element.source, ItemSource::Ground);
    assert_eq!(element.source.as_str(), "ground");
    assert_eq!(element.name, "Play");
    assert_eq!(element.rect, (375, 316, 387, 333));
    assert_eq!(element.window, 7);
    assert!(element.value.contains("381") && element.value.contains("324"), "{}", element.value);
    assert_eq!(snapshot.generation, generation, "the item joins the current snapshot generation");
    assert!(snapshot.elements.iter().any(|item| item.id == element.id && item.source == ItemSource::Ground));
    let summary = snapshot.summary();
    let listed = summary.items.iter().find(|item| item.id == element.id).expect("ground item in summary");
    assert_eq!((listed.source, listed.name.as_str(), listed.rect), ("ground", "Play", (375, 316, 387, 333)));
    let line = element_line(&element, element.id, 7);
    assert!(line.contains("[1] image \"Play\"") && line.contains("grounded at"), "{line}");

    let mut rejected = snapshot_with("canvas.exe".into(), 7, 5, Vec::new());
    let bad = |_request: &GridChoiceRequest| Ok(999u32);
    assert!(ground_canvas_item_with(&mut rejected, "Play", window_rect, &capture, &bad).is_err());
    assert!(rejected.elements.is_empty(), "an out-of-grid pick never becomes an item");
}

#[test]
fn ground_item_uses_id_click_path() {
    let mut snapshot = snapshot_with("canvas.exe".into(), 7, 2, vec![element("button", "Other", "", (0, 0, 50, 50))]);
    let grounded = append_ground_element(&mut snapshot, (300, 300, 400, 400), "Play");
    assert_eq!(grounded.id, 2);
    snapshot.read_at = Instant::now() - Duration::from_secs(10);
    *crate::lock_recovering(&LAST) = Some(snapshot);
    assert!(crate::lock_recovering(&LAST).as_ref().is_some_and(|snapshot| snapshot.elements.iter().any(|item| item.id == 2 && item.source == ItemSource::Ground)));

    let click: Step = serde_json::from_value(json!({ "action": "click", "id": 2 })).unwrap();
    let target = resolve_target(&click).expect("ground id resolves").expect("target");
    assert_eq!(target.point, (350, 350));
    assert_eq!(target.name, "Play");
    assert!(target.ground);
    let typed: Step = serde_json::from_value(json!({ "action": "type", "id": 2, "text": "hello" })).unwrap();
    let typed_target = resolve_target(&typed).expect("ground type id resolves").expect("target");
    assert_eq!(typed_target.point, target.point);
    assert!(validate(&typed).is_ok());
    assert!(step_targets_ground(&click));
    assert!(step_targets_ground(&typed));

    let elements = crate::lock_recovering(&LAST).as_ref().expect("snapshot").elements.clone();
    let vs = crate::act::input::VirtualScreen { x: 0, y: 0, width: 1000, height: 1000 };
    assert_eq!(grounded_item_id(&click, &elements, Some(vs)), Ok(2));
    assert_eq!(grounded_item_id(&typed, &elements, Some(vs)), Ok(2));
    *crate::lock_recovering(&LAST) = None;
}

#[test]
fn risky_ground_item_always_confirms() {
    use crate::behavior::{Behavior, ControlMode};
    use crate::confirm::{classify, ConfirmKind};
    let relaxed = Behavior {
        mode: ControlMode::Drive,
        confirm_send: false,
        confirm_delete: false,
        confirm_pay: false,
        confirm_shell: false,
        ..Behavior::default()
    };
    for kind in [ConfirmKind::Send, ConfirmKind::Delete, ConfirmKind::Pay, ConfirmKind::Shell, ConfirmKind::Credential, ConfirmKind::CloseQuit] {
        assert!(crate::act::confirm_required(kind, &Behavior::default(), true), "{kind:?}");
        assert!(crate::act::confirm_required(kind, &relaxed, true), "{kind:?} on a ground item ignores relaxed toggles");
    }
    for kind in [ConfirmKind::Send, ConfirmKind::Delete, ConfirmKind::Pay, ConfirmKind::Shell] {
        assert!(!crate::act::confirm_required(kind, &relaxed, false), "{kind:?} still relaxes for a normal item");
    }
    assert!(crate::act::confirm_required(ConfirmKind::Credential, &relaxed, false));
    assert!(crate::act::confirm_required(ConfirmKind::CloseQuit, &relaxed, false));
    assert_eq!(classify("click", Some("Send"), None, &[], "Chat", "app.exe"), Some(ConfirmKind::Send));
    assert_eq!(classify("click", Some("Delete"), None, &[], "Explorer", "explorer.exe"), Some(ConfirmKind::Delete));
}

#[test]
fn ground_verify_checks_box() {
    let step: Step = serde_json::from_value(json!({ "action": "click", "id": 3 })).unwrap();
    let signals = StepSignals {
        target_present: true,
        target_ground: true,
        target_name: Some("Play".into()),
        target_rect: Some((100, 100, 200, 200)),
        target_frame_rect: Some((120, 120, 160, 160)),
        ..Default::default()
    };
    let inside = crate::frame_gate::ChangedBox { left: 130, top: 130, right: 140, bottom: 140 };
    let changed = verify_step(&step, Some("Play"), &signals, &signals, None, Some(inside), |_, _, _, _, _| {
        panic!("ground verification is decided by the changed box")
    });
    assert_eq!(changed, VerifyOutcome::Changed);

    let overlapping = crate::frame_gate::ChangedBox { left: 150, top: 150, right: 190, bottom: 190 };
    assert_eq!(
        verify_step(&step, Some("Play"), &signals, &signals, None, Some(overlapping), |_, _, _, _, _| false),
        VerifyOutcome::Changed
    );

    let elsewhere = crate::frame_gate::ChangedBox { left: 300, top: 300, right: 360, bottom: 360 };
    assert_eq!(
        verify_step(&step, Some("Play"), &signals, &signals, None, Some(elsewhere), |_, _, _, _, _| true),
        VerifyOutcome::ChangedElsewhere,
        "a change only outside the grounded box is not success"
    );

    assert_eq!(
        verify_step(&step, Some("Play"), &signals, &signals, None, None, |_, _, _, _, _| true),
        VerifyOutcome::NoChange,
        "no frame change cannot verify a grounded target"
    );

    let lost = StepSignals { target_lost: true, ..signals.clone() };
    assert_eq!(
        verify_step(&step, Some("Play"), &lost, &signals, None, Some(inside), |_, _, _, _, _| false),
        VerifyOutcome::TargetLost
    );
}
