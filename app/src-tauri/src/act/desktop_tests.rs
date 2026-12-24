use super::*;
use crate::act::typing::typed_appeared;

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
    click.name = Some("Save".into());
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

#[test] fn open_step_text_opens_only_http_urls_without_whitespace() {
    assert_eq!(open_text_url(Some("https://humanbenchmark.com/tests/reactiontime")), Some("https://humanbenchmark.com/tests/reactiontime"));
    assert_eq!(open_text_url(Some("http://example.test/")), Some("http://example.test/"));
    assert_eq!(open_text_url(Some("HTTPS://Example.test/Path")), Some("HTTPS://Example.test/Path"));
    for bad in ["", "Notepad", "ftp://example.test/file", "https://example.test/a b", "https://example.test/\n", "https://example.test/\0", " https://example.test", "javascript:alert(1)"] {
        assert_eq!(open_text_url(Some(bad)), None, "{bad:?}");
    }
    assert_eq!(open_text_url(Some("https://example.test/é")), Some("https://example.test/é"));
    assert_eq!(open_text_url(None), None);
    let prefix = format!("https://example.test/{}", "a".repeat(2048 - "https://example.test/".len()));
    assert_eq!(open_text_url(Some(&prefix)), Some(prefix.as_str()));
    let too_long = format!("{prefix}a");
    assert_eq!(open_text_url(Some(&too_long)), None);
    let unicode_prefix = format!("https://example.test/{}", "é".repeat(2048 - "https://example.test/".len()));
    assert_eq!(open_text_url(Some(&unicode_prefix)), Some(unicode_prefix.as_str()));
    let mut open = step("open");
    open.app = Some("Brave".into());
    open.text = Some("https://example.test/".into());
    assert!(validate(&open).is_ok());
    open.text = Some("not a url".into());
    assert!(validate(&open).is_ok(), "non-URL text on open stays ignored as before");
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

#[test] fn named_role_and_focus_steps_validate_and_match_exact_names() {
    let mut named = step("click");
    named.name = Some("Run Code".into());
    assert!(validate(&named).is_ok());
    let mut with_id = named.clone();
    with_id.id = Some(2);
    assert!(validate(&with_id).is_ok(), "an id may carry its name");
    let mut ambiguous = with_id.clone();
    (ambiguous.x, ambiguous.y) = (Some(10.0), Some(10.0));
    assert!(validate(&ambiguous).is_ok(), "an id wins over an extra point");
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
    let err = matching_element_indices(&elements, " ", None);
    assert!(err.is_empty());
}

#[test]
fn checked_click_snaps_near_or_unique_and_refuses_wrong_element() {
    let elements = vec![
        element("button", "Polish", "", (200, 200, 300, 240)),
        element("edit", "Describe your changes", "", (0, 200, 190, 240)),
        element("button", "Approve", "", (400, 100, 480, 140)),
        element("button", "Approve", "", (800, 100, 880, 140)),
    ];
    let mut both = step("click");
    both.name = Some("Polish".into());
    both.x = Some(100.0);
    both.y = Some(220.0);
    assert!(validate(&both).is_ok(), "name + x,y is now allowed for checked clicks");

    // On target directly
    let hit = check_aim_against_elements(&elements, "Polish", None, (250, 220)).expect("hit");
    assert_eq!(hit.name, "Polish");

    // Aimed 100 px off onto the nearby edit box -> snaps to Polish within 160 px
    let snapped = check_aim_against_elements(&elements, "Polish", None, (150, 220)).expect("snap near");
    assert_eq!(snapped.name, "Polish");

    // Aimed far away from a unique match -> snaps to the only Polish button
    let far = check_aim_against_elements(&elements, "Polish", None, (1000, 800)).expect("unique match");
    assert_eq!(far.name, "Polish");

    // Wrong element under point and no matching name -> refuses with what is there
    let missed = check_aim_against_elements(&elements, "Export", None, (100, 220)).unwrap_err();
    assert!(missed.contains("aim_missed") && missed.contains("Describe your changes"), "{missed}");

    // Duplicate "Approve" aimed near the left one -> picks left (not right)
    let left = check_aim_against_elements(&elements, "Approve", None, (420, 120)).expect("left approve");
    assert_eq!(left.rect, (400, 100, 480, 140));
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

#[test] #[ignore = "live probe: types into the window named by PROBE_TITLE on the owner desktop"] fn probe_long_typing() {
    let text = std::fs::read_to_string(std::env::var("PROBE_TEXT").expect("PROBE_TEXT")).unwrap().replace("\r\n", "\n").trim_end().to_string();
    let title = std::env::var("PROBE_TITLE").expect("PROBE_TITLE");
    let mut focus = step("focus");
    focus.window = Some(title);
    println!("{}", perform(&focus, &|| false).unwrap());
    std::thread::sleep(Duration::from_millis(500));
    // The same text again, as a model unsure of the result sends it, must add nothing; another text must leave the first in place.
    let other = "Second note. This text comes right after the first one and must not remove it. ".repeat(4).trim_end().to_string();
    for text in [&text, &text, &other] {
        let started = Instant::now();
        println!("{}", type_verified_inner(text, None, false, &|| false, false).unwrap());
        println!("{} characters in {:.1} s; Focused reader={:?}", text.chars().count(), started.elapsed().as_secs_f32(), focused_text().map(|now| now.chars().take(60).collect::<String>()));
    }
}

#[test] #[ignore = "live probe: runs the act calls in the JSON file PROBE_STEPS with the owner's real mouse and keyboard"] fn probe_steps() {
    let calls: Vec<Vec<Step>> = serde_json::from_str(&std::fs::read_to_string(std::env::var("PROBE_STEPS").expect("PROBE_STEPS")).unwrap()).unwrap();
    for steps in calls {
        let started = Instant::now();
        let result = crate::act::run(&steps, &|| false, &|_| {});
        println!("[{} ms] {}\nKeyboard in: {:?}, field {:?}\n", started.elapsed().as_millis(), result.unwrap_or_else(|error| format!("ERROR {error}")), focused_descriptor(), text_cursor());
    }
}

#[test] fn typed_text_must_be_new_not_already_there() {
    assert!(typed_appeared("intro", "intro\r\nhello\r\nworld", "hello\nworld"));
    assert!(typed_appeared("", "Title\r\rFirst paragraph.\rSecond.", "Title\n\nFirst paragraph.\nSecond."));
    assert!(!typed_appeared("", "First paragraph.Second.", "First paragraph.\nSecond."));
    assert!(!typed_appeared("hello world", "hello world", "hello"), "text already in the field is not proof");
    assert!(typed_appeared("hello world", "hello world hello", "hello"));
}

#[test] fn every_type_shape_replaces_by_default_and_append_keeps_text() {
    let focused = step("type");
    assert_eq!(TypeMode::of(&focused), TypeMode::Replace, "click-then-type with no target replaces");
    for value in [
        json!({"action": "type", "id": 2, "name": "Your answer", "text": "new"}),
        json!({"action": "type", "name": "Your answer", "text": "new"}),
        json!({"action": "type", "x": 10.0, "y": 20.0, "text": "new"}),
    ] {
        let typed: Step = serde_json::from_value(value).unwrap();
        assert_eq!(TypeMode::of(&typed), TypeMode::Replace);
        let mut appended = typed.clone();
        appended.state = Some("append".into());
        assert_eq!(TypeMode::of(&appended), TypeMode::Append);
    }
}

#[test] fn type_verification_requires_exact_replace_and_rejects_accumulated_old_text() {
    let mut typed = step("type");
    typed.text = Some("new".into());
    let before = StepSignals { focused_value: "old".into(), ..Default::default() };
    let exact = StepSignals { focused_value: "new".into(), ..Default::default() };
    assert!(uia_evidence(&typed, &before, &exact, "", None).contains(&"typed_readback_matches"));
    let accumulated = StepSignals { focused_value: "oldnew".into(), ..Default::default() };
    assert!(!uia_evidence(&typed, &before, &accumulated, "", None).contains(&"typed_readback_matches"));
    let target_evidence = StepSignals { target_value: "new".into(), ..Default::default() };
    assert!(uia_evidence(&typed, &before, &target_evidence, "", None).contains(&"typed_readback_matches"));
    typed.state = Some("append".into());
    assert!(uia_evidence(&typed, &before, &accumulated, "", None).contains(&"typed_readback_matches"));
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
    assert_eq!(binding(parsed(json!({"action":"click","id":3,"name":"Save"}))), WindowBinding::Listed);
    assert_eq!(binding(parsed(json!({"action":"type","x":10.0,"y":20.0,"text":"hi"}))), WindowBinding::None);
    assert_eq!(binding(parsed(json!({"action":"type","id":3,"name":"Search","text":"hi"}))), WindowBinding::Listed);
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

#[test] fn stray_partial_coordinates_on_typing_are_ignored() {
    let mut partial = step("type");
    partial.text = Some("hi".into());
    partial.x = Some(500.0);
    assert!(validate(&partial).is_ok(), "a lone x on a type step must not reject the whole batch");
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
    let with_secret = with_lesson(&file, "notepad.exe", "my password is hunter2");
    assert!(latest_notes(&with_secret, "notepad.exe").iter().all(|note| !note.contains("hunter2")));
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
    assert!(validate(&open).unwrap_err().contains("system op command"));
    open.app = Some("Notepad".into());
    assert!(validate(&open).is_ok());
    assert_eq!(
        run_reporting_traced(&[step("wait")], &|| true, &mut |_, _| Ok(()), &|_| {}, &mut |_| {}).0,
        Err("stopped".into())
    );
}

#[test] fn multiline_typing_avoids_real_enter_keys_except_in_notepad() {
    assert!(!typing_pace("line one\nline two", false).1);
    assert!(typing_pace("line one", false).1);
    assert_eq!(typing_pace("line one\nline two", true), (crate::act::input::NOTEPAD_PACE, true));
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
    assert!(terminal_panel_focused("xterm-helper-textarea", "", ""));
    assert!(terminal_panel_focused("", "Terminal 2, PowerShell", ""));
    assert!(terminal_panel_focused("", "", "workbench.panel.terminal"));
    assert!(!terminal_panel_focused("monaco-editor", "main.rs", ""));
    assert!(!terminal_panel_focused("", "Terminal and gate", ""));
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
    let front = items.snapshot.window;
    let looked = std::time::Instant::now();
    let on_top = read_other_windows(front, &items.snapshot.elements).0.len();
    println!("windows on top: {on_top} controls in {:?}", looked.elapsed());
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
    assert_eq!(crate::act::space_to_desktop((500.0, 500.0), (-1920, 0, 1920, 1080), vs), (250.0, 500.0));
    assert_eq!(crate::act::space_to_desktop((500.0, 500.0), (0, 0, 1920, 1080), vs), (750.0, 500.0));
    let single = crate::act::input::VirtualScreen { x: 0, y: 0, width: 1920, height: 1080 };
    assert_eq!(crate::act::space_to_desktop((500.0, 500.0), (0, 0, 1920, 1080), single), (500.0, 500.0));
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
    let generation = snapshot.generation;
    let items = Items { text: rendered.text, snapshot };
    assert_eq!(items.snapshot.generation, generation);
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
fn a_wait_for_words_prefers_an_item_with_that_very_name() {
    let soon = Duration::from_millis(10);
    assert!(!has_appeared(false, false, EXACT_NAME_WAIT));
    assert!(has_appeared(true, true, soon));
    assert!(!has_appeared(true, false, soon), "part of a longer text that was already there");
    assert!(has_appeared(true, false, EXACT_NAME_WAIT));
}

#[test]
fn a_menu_entry_and_its_own_label_are_one_control() {
    let entry = element("menuitem", "Folder", "", (10, 10, 200, 40));
    let label = element("text", "Folder", "", (40, 15, 90, 35));
    let elsewhere = element("text", "Folder", "", (400, 15, 490, 35));
    let second = element("button", "Folder", "", (12, 12, 60, 38));
    let elements = [label, entry, elsewhere, second];
    assert!(is_one_control(&elements, &[0, 1]));
    assert!(!is_one_control(&elements, &[0, 1, 2]), "another one stands somewhere else");
    assert!(!is_one_control(&elements, &[1, 3]), "two controls");
    assert!(!is_one_control(&elements, &[0, 2]), "no control");
}

#[test]
fn a_click_may_hold_only_ctrl_shift_or_alt() {
    let click = |keys: Value| validate(&serde_json::from_value(json!({ "action": "click", "id": 1, "name": "a", "keys": keys })).unwrap());
    assert!(click(json!(["ctrl"])).is_ok());
    assert!(click(json!(["ctrl", "shift"])).is_ok());
    for bad in [json!(["win"]), json!(["enter"]), json!(["ctrl", "a"])] {
        assert!(click(bad.clone()).is_err(), "{bad}");
    }
}

#[test]
fn the_highest_window_that_covers_a_point_is_found() {
    let windows = [(1, (10, 10, 20, 20)), (2, (0, 0, 100, 100))];
    let at = |x, y| super::desktop_focus::highest_at(&windows, x, y);
    assert_eq!((at(10, 10), at(20, 20), at(100, 100)), (Some(1), Some(2), None));
}

#[test]
fn a_name_the_list_had_no_room_for_is_still_found() {
    let controls: Vec<Element> = (0..6).map(|n| element("listitem", &format!("file {n}"), "", (0, n * 20, 90, n * 20 + 18))).collect();
    let page = render_items_page("App", "app.exe", 7, &controls, &[], &[], &Focus::default(), None, 4_000, 4, 1);
    assert_eq!((page.elements.len(), page.unlisted.len()), (4, 2));
    let mut snapshot = Snapshot { unlisted: page.unlisted, ..snapshot_of(page.elements) };
    bring_in_unlisted(&mut snapshot, "file 1", None);
    assert_eq!(snapshot.elements.len(), 4, "a listed name brings in nothing");
    bring_in_unlisted(&mut snapshot, "file 5", None);
    assert_eq!((snapshot.elements.len(), snapshot.elements[4].name.as_str(), snapshot.elements[4].id), (5, "file 5", 5));
    assert_eq!(snapshot.elements[3].name, "file 3", "given numbers stay");
    snapshot.unlisted = vec![element("button", "More", "", (0, 200, 90, 218)), element("button", "More", "", (0, 300, 90, 318))];
    bring_in_unlisted(&mut snapshot, "More", None);
    assert_eq!((snapshot.elements[5].rect.1, snapshot.elements[6].rect.1), (200, 300), "twins keep their order");
    snapshot.unlisted = vec![element("button", "file 4", "", (0, 80, 90, 98))];

    *crate::lock_recovering(&LAST) = Some(snapshot);
    assert!(screen_has_text("file 4") && screen_has_exact_name("file 4"));
    *crate::lock_recovering(&LAST) = None;
}

#[test]
fn an_open_menu_is_found_over_the_window_it_belongs_to() {
    let controls = [
        element("button", "New", "", (0, 0, 20, 20)),
        element("menuitem", "Folder", "", (100, 0, 120, 20)),
        element("menuitem", "Shortcut", "", (100, 0, 120, 20)),
        element("listitem", "a", "", (200, 0, 220, 20)),
        element("text", "", "", (300, 0, 300, 0)),
    ];
    let top = |x: i32, _| Some(if x < 100 { 7 } else if x < 200 { 8 } else { 9 });
    assert_eq!(windows_on_top(&controls, 7, top, |window| window == 8), vec![8], "another app's window is not read");
}

#[test]
fn a_drag_without_a_start_takes_what_was_just_clicked() {
    let plan = |steps: Value| crate::act::drags_what_was_clicked(serde_json::from_value(steps).unwrap());
    let steps = plan(json!([
        { "action": "click", "id": 3, "name": "a" },
        { "action": "click", "id": 5, "name": "c", "keys": ["shift"] },
        { "action": "drag", "to_id": 9, "to_name": "box" },
    ]));
    assert_eq!((steps[2].id, steps[2].name.as_deref()), (Some(5), Some("c")));
    assert!(steps[2].keys.is_empty());
    let own = plan(json!([{ "action": "click", "id": 3, "name": "a" }, { "action": "drag", "id": 4, "name": "b", "to_id": 9, "to_name": "box" }]));
    assert_eq!(own[1].id, Some(4));
    let typed = plan(json!([{ "action": "click", "id": 3, "name": "a" }, { "action": "key", "keys": ["enter"] }, { "action": "drag", "to_id": 9, "to_name": "box" }]));
    assert_eq!(typed[2].id, None, "another screen may be open after Enter");
}

#[test]
fn a_plan_that_is_cut_off_names_the_steps_that_ran() {
    assert_eq!(crate::act::cut_off_report("stopped", &[]), "Not done: stopped.");
    let report = crate::act::cut_off_report("stopped", &["Activated Save. [20 ms]".into()]);
    assert!(report.starts_with("Not done: stopped.") && report.contains("Activated Save."), "{report}");
}

#[test]
fn a_name_that_is_not_there_yet_is_looked_for_again_after_a_step() {
    let list = |name: &str| Some(snapshot_of(vec![element("listitem", name, "", (10, 10, 90, 40))]));
    let reads = std::cell::Cell::new(0);
    let read = || {
        reads.set(reads.get() + 1);
        *crate::lock_recovering(&LAST) = list(if reads.get() < 3 { "New folder" } else { "Folder" });
    };
    *crate::lock_recovering(&LAST) = list("New folder");
    await_exact_name("Folder", None, false, read);
    assert_eq!(reads.get(), 0, "nothing was just done, so nothing can still be opening");
    await_exact_name("Folder", None, true, read);
    assert_eq!(reads.get(), 3);
    await_exact_name("Folder", None, true, read);
    assert_eq!(reads.get(), 3, "a listed name costs no time");
    *crate::lock_recovering(&LAST) = None;
}

#[test]
fn the_background_refuses_a_held_key() {
    let held: Step = serde_json::from_value(json!({ "action": "click", "name": "a", "keys": ["ctrl"] })).unwrap();
    assert!(crate::act::background_resolve(&held).unwrap_err().contains("held"));
}

#[test]
fn a_list_gets_a_moment_to_open_its_name_box() {
    use crate::act::typing::Holder;
    let reads = std::cell::Cell::new(0);
    let opens = || {
        reads.set(reads.get() + 1);
        if reads.get() < 4 { Holder::Row } else { Holder::Field }
    };
    assert_eq!(holder_once_ready(opens, &|| false), Holder::Field);
    assert_eq!(holder_once_ready(|| Holder::Row, &|| true), Holder::Row);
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
    let mut moved = element("button", "Save", "", (400, 300, 520, 360));
    moved.runtime_id = Some("7,9".into());
    let error = ground_element_with(&snapshot, 1, true, |_| Ok(vec![moved])).unwrap_err();
    assert!(error.contains("target_lost") && error.contains("look again"), "a new id somewhere else is not the target: {error}");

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
fn a_rebuilt_web_control_with_a_new_runtime_id_is_found_by_role_name_and_place() {
    let mut old = element("button", " Generate Admit Card", "", (0, 0, 100, 40));
    old.runtime_id = Some("42.1".into());
    let mut rebuilt = element("button", " Generate Admit Card", "", (0, 0, 100, 40));
    rebuilt.runtime_id = Some("42.9".into());
    let matched = rematch_element(&old, &[rebuilt]).expect("a re-rendered control is still the target");
    assert_eq!(matched.runtime_id.as_deref(), Some("42.9"));
    let mut elsewhere = element("button", "Cancel", "", (0, 0, 100, 40));
    elsewhere.runtime_id = Some("42.9".into());
    assert!(rematch_element(&old, &[elsewhere]).is_none(), "a different control in the same place is not the target");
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
    assert!(ambiguous.contains("ambiguous") && ambiguous.contains("Choices: #1 button \"Save\"") && ambiguous.contains("#2 button"), "{ambiguous}");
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
    let outcome = verify_step(&step, Some("Save"), &before, &after, Some("Save"), None, |_, _, _, _, _| {
        panic!("judge.done must not run when UI Automation already verified the step");
    });
    assert_eq!(outcome, VerifyOutcome::Changed);
    assert!(outcome.is_changed());
    assert!(uia_verified(&step, &before, &after, Some("Save"), Some("Save")));
    let clicked = verify_step(&step, Some("Save"), &before, &after, Some("Save"), None, |_, _, _, _, _| false);
    assert_eq!(clicked, VerifyOutcome::Changed);
    assert!(!uia_verified(&step, &before, &after, Some("Save"), None), "no UIA evidence leaves frame/judge work");
    assert!(should_settle(true, Some(VerifyOutcome::NoChange)), "a failed click still settles before re-reading");
    assert!(!should_settle(true, Some(VerifyOutcome::Changed)), "a verified change skips the settle re-read");
    assert!(!should_settle(false, None));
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
    let outcome = verify_step(&step, Some("Save"), &before, &after, None, Some(elsewhere), |_, _, _, _, _| {
        panic!("judge.done must not run when changes are only elsewhere");
    });
    assert_eq!(outcome, VerifyOutcome::ChangedElsewhere);
    assert!(!outcome.is_changed());
    let overlapping = crate::frame_gate::ChangedBox { left: 120, top: 110, right: 160, bottom: 130 };
    let changed = verify_step(&step, Some("Save"), &before, &after, None, Some(overlapping), |_, _, _, _, _| false);
    assert_eq!(changed, VerifyOutcome::Changed);
}

#[test]
fn a_row_is_read_from_left_to_right_also_when_its_button_is_taller_than_its_text() {
    let mut items = vec![
        element("document", "Shop", "", (0, 0, 900, 700)),
        element("button", "Add", "", (300, 96, 380, 130)),
        element("text", "Blue bag", "", (20, 104, 200, 122)),
        element("button", "Add", "", (300, 136, 380, 170)),
        element("text", "Green bag", "", (20, 144, 200, 162)),
        element("text", "Total", "", (20, 200, 200, 218)),
    ];
    sort_for_reading(&mut items);
    let names: Vec<_> = items.iter().map(|item| item.name.as_str()).collect();
    assert_eq!(names, ["Shop", "Blue bag", "Add", "Green bag", "Add", "Total"]);
}

#[test]
fn a_changed_word_shows_that_a_press_arrived() {
    let listed = [element("text", "Page 3 of 5", "", (0, 0, 90, 20)), element("button", "Next", "", (0, 30, 90, 50))];
    let mut now = listed.to_vec();
    assert!(!words_changed(&listed, &now));
    now[1].rect = (0, 34, 90, 54);
    assert!(!words_changed(&listed, &now), "a page that moved a little says nothing");
    now[0].name = "Page 4 of 5".into();
    assert!(words_changed(&listed, &now));
    let mut seen = listed.to_vec();
    seen[0].source = ItemSource::Ocr;
    assert!(!words_changed(&seen, &now), "text read from the picture is not in the new list anyway");
}

#[test]
fn a_shortcut_at_the_end_gets_time_to_show() {
    let plan = |actions: &[&str]| actions.iter().map(|action| step(action)).collect::<Vec<_>>();
    assert!(ends_with_a_shortcut(&plan(&["click", "key"])));
    assert!(!ends_with_a_shortcut(&plan(&["key", "click"])));
}

#[test]
fn a_step_in_the_words_of_the_list_is_read_as_meant() {
    let read = |value: Value| lift_point(serde_json::from_value(value).unwrap());
    assert_eq!(read(json!({ "action": "click", "id": 27, "name": "tab \"Notes - 415 MB\"" })).name.as_deref(), Some("Notes - 415 MB"));
    assert_eq!(read(json!({ "action": "click", "name": "Open \"Notes\"" })).name.as_deref(), Some("Open \"Notes\""));
    for action in ["keyboard_press", "hotkey", "shortcut"] {
        assert_eq!(read(json!({ "action": action, "keys": ["ctrl", "n"] })).action, "key", "{action}");
    }
    assert_eq!(read(json!({ "action": "hotkey" })).action, "hotkey", "without keys there is nothing to press");
}

#[test]
fn non_uia_sources_never_attach_pattern_target() {
    for source in [ItemSource::Ocr, ItemSource::Icon, ItemSource::Ground] {
        let element = Element {
            id: 1,
            role: "button",
            name: "Save".into(),
            value: String::new(),
            rect: (10, 10, 90, 40),
            window: 7,
            window_title: "App".into(),
            source,
            runtime_id: Some("7,42".into()),
            password: false,
            enabled: true,
            offscreen: false,
        };
        assert!(ResolvedTarget::from_element(&element).uia.is_none(), "{source:?} must never use UIA patterns");
    }
    let uia_element = Element {
        id: 2,
        role: "button",
        name: "Save".into(),
        value: String::new(),
        rect: (10, 10, 90, 40),
        window: 7,
        window_title: "App".into(),
        source: ItemSource::Uia,
        runtime_id: Some("7,42".into()),
        password: false,
        enabled: true,
        offscreen: false,
    };
    let resolved = ResolvedTarget::from_element(&uia_element);
    let bg = resolved.uia.expect("UIA element with runtime id attaches pattern target");
    assert_eq!(bg.runtime_id, "7,42");
    assert_eq!(bg.rect, (10, 10, 90, 40));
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
    for outcome in [no_change, changed_elsewhere, target_lost] {
        assert!(!crate::act::allows_success_speech(Some(outcome)));
        for claim in ["Done.", "Success!", "Task completed.", "Clicked Save."] {
            let gated = crate::act::gate_success_speech(claim, Some(outcome));
            assert!(!gated.to_lowercase().contains("done") && !gated.to_lowercase().contains("success"), "{outcome:?} {claim} -> {gated}");
            assert!(gated.contains("look again"), "{gated}");
        }
    }
    assert_eq!(crate::act::gate_success_speech("Clicked Save, nothing changed.", Some(no_change)), "Clicked Save, nothing changed.");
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

    let click: Step = serde_json::from_value(json!({ "action": "click", "id": 2, "name": "Play" })).unwrap();
    let target = resolve_target(&click).expect("ground id resolves").expect("target");
    assert_eq!(target.point, (350, 350));
    assert_eq!(target.name, "Play");
    let typed: Step = serde_json::from_value(json!({ "action": "type", "id": 2, "name": "Play", "text": "hello" })).unwrap();
    let typed_target = resolve_target(&typed).expect("ground type id resolves").expect("target");
    assert_eq!(typed_target.point, target.point);
    assert!(validate(&typed).is_ok());
    assert!(step_targets_ground(&click));
    assert!(step_targets_ground(&typed));
    *crate::lock_recovering(&LAST) = None;
}

#[test]
fn ground_verify_checks_box() {
    let step: Step = serde_json::from_value(json!({ "action": "click", "id": 3, "name": "Play" })).unwrap();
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

#[test]
fn phrase_match_finds_one_whole_word_label_only() {
    let elements = vec![
        element("button", "Reload this page", "", (0, 0, 40, 40)),
        element("button", "Reloaded", "", (50, 0, 90, 40)),
    ];
    assert_eq!(phrase_matching_indices(&elements, "reload", None), vec![0]);
    assert_eq!(phrase_matching_indices(&elements, "this page", None), vec![0]);
    assert!(phrase_matching_indices(&elements, "load", None).is_empty(), "part of a word never matches");
}

#[test]
fn ambiguous_choices_list_ids_top_to_bottom() {
    let lower = element("button", "Approve", "", (0, 300, 80, 340));
    let upper = element("button", "Approve", "", (0, 100, 80, 140));
    let other = element("link", "Help", "", (0, 0, 40, 20));
    let ranked = vec![(4, &lower, 0.9), (2, &upper, 0.9), (0, &other, 0.0)];
    let text = choice_list(&ranked);
    assert!(text.starts_with(" Choices: #3 button \"Approve\" (1 of 2"), "{text}");
    assert!(text.contains("#5 button \"Approve\" (2 of 2"), "{text}");
    assert!(!text.contains("Help"), "zero-score items are left out: {text}");
    assert_eq!(choice_list(&[]), "");
}

#[test]
fn untargeted_keys_and_scrolls_skip_the_target_check() {
    let step = |value: serde_json::Value| -> Step { serde_json::from_value(value).unwrap() };
    assert!(!verifiable_action(&step(json!({ "action": "key", "keys": ["up"] }))), "a game's arrow key has no target to check");
    assert!(!verifiable_action(&step(json!({ "action": "scroll", "direction": "down" }))));
    assert!(!verifiable_action(&step(json!({ "action": "scroll", "direction": "down", "id": 3 }))), "a page starts to glide later than a button answers, so a scroll has its own check");
    assert!(verifiable_action(&step(json!({ "action": "click", "id": 3, "name": "Save" }))));
    assert!(verifiable_action(&step(json!({ "action": "type", "text": "hi" }))));
}

#[test]
fn a_watch_needs_a_spot_and_marks_the_next_step_as_the_reaction() {
    let step = |value: serde_json::Value| -> Step { serde_json::from_value(value).unwrap() };
    let watch = step(json!({ "action": "wait", "state": "change", "x": 500, "y": 500, "amount": 8000 }));
    assert!(validate(&watch).is_ok());
    assert!(validate(&step(json!({ "action": "wait", "state": "change" }))).unwrap_err().contains("needs x and y"));
    assert!(reacts_to_watch(&watch));
    assert!(!reacts_to_watch(&step(json!({ "action": "wait", "text": "Done", "state": "appear" }))));
}

#[test]
fn wide_tabs_are_clicked_near_their_start() {
    assert_eq!(aim_point("tab", (0, 100, 240, 132)), (32, 116), "vertical tab: near the icon, not the middle");
    assert_eq!(aim_point("tab", (0, 0, 80, 32)), (20, 16), "narrow tab: left quarter, never the mute icon in its middle");
    assert_eq!(aim_point("tab", (0, 0, 40, 32)), (10, 16), "squeezed tab still left of centre");
    assert_eq!(aim_point("button", (0, 0, 240, 32)), (120, 16));
}

#[test]
fn press_repeats_single_keys_within_limits() {
    let step = |value: serde_json::Value| -> Step { serde_json::from_value(value).unwrap() };
    assert!(validate(&step(json!({ "action": "press", "keys": ["up", "right", "down", "left"], "amount": 50 }))).is_ok());
    assert!(validate(&step(json!({ "action": "press", "keys": [] }))).is_err());
    assert!(validate(&step(json!({ "action": "press", "keys": ["up"], "amount": 0 }))).is_err());
    assert!(validate(&step(json!({ "action": "press", "keys": ["up"], "amount": 301 }))).is_err());
}

#[test]
fn a_plan_ending_on_a_watch_reacts_with_a_click_on_that_spot() {
    let step = |value: serde_json::Value| -> Step { serde_json::from_value(value).unwrap() };
    let plan = vec![step(json!({ "action": "wait", "state": "change", "x": 500, "y": 200, "amount": 5000 }))];
    let reacted = with_reaction(&plan);
    assert_eq!(reacted.len(), 2);
    assert_eq!(reacted[1].action, "click");
    assert_eq!((reacted[1].x, reacted[1].y, reacted[1].state.as_deref()), (Some(500.0), Some(200.0), None));
    let clicked = vec![plan[0].clone(), step(json!({ "action": "click", "x": 1, "y": 1 }))];
    assert_eq!(with_reaction(&clicked).len(), 2, "a plan that already reacts is unchanged");
}

#[test]
fn assist_and_system_steps_require_bounded_object_args() {
    let step = |value: serde_json::Value| -> Step { serde_json::from_value(value).unwrap() };
    assert!(validate(&step(json!({"action": "assist"}))).unwrap_err().contains("needs args"));
    assert!(validate(&step(json!({"action": "assist", "args": "timer"}))).unwrap_err().contains("needs args"));
    assert!(validate(&step(json!({"action": "system", "args": [1, 2]}))).unwrap_err().contains("needs args"));
    assert!(validate(&step(json!({"action": "system", "args": {"op": "volume", "state": "set", "percent": 30}}))).is_ok());
    assert!(validate(&step(json!({"action": "assist", "args": {"action": "timer", "seconds": 600, "label": "tea"}}))).is_ok());
    let huge = json!({"action": "system", "args": {"op": "clipboard_write", "text": "x".repeat(MAX_ARGS_BYTES)}});
    assert!(validate(&step(huge)).unwrap_err().contains("at most"));
    assert!(!verifiable_action(&step(json!({"action": "assist", "args": {"action": "now"}}))));
    assert!(!verifiable_action(&step(json!({"action": "system", "args": {"op": "volume", "state": "mute"}}))));
    let plan = vec![
        step(json!({"action": "assist", "args": {"action": "now"}})),
        step(json!({"action": "system", "args": {"op": "volume", "state": "mute"}})),
    ];
    assert!(skips_closing_look(&plan));
    assert!(skips_closing_look(&[step(json!({"action": "wait", "amount": 10}))]));
    assert!(!skips_closing_look(&[step(json!({"action": "click", "name": "Save"}))]));
}

#[test]
fn a_scroll_says_whether_the_page_moved() {
    assert_eq!(scroll_report("down", 5, true), "Scrolled down.");
    assert_eq!(scroll_report("up", 5000, true), "Scrolled up. 30 is the most for one step.");
    assert!(scroll_report("down", 5, false).starts_with("The page did not seem to move down"));
}

#[test]
fn assist_and_system_steps_return_their_tool_report_without_screen_verification() {
    let step = |value: serde_json::Value| -> Step { serde_json::from_value(value).unwrap() };
    let now = perform(&step(json!({"action": "assist", "args": {"action": "now"}})), &|| false).unwrap();
    assert!(now.contains("UTC"), "{now}");
    let unknown = perform(&step(json!({"action": "system", "args": {"op": "nope"}})), &|| false).unwrap();
    assert!(unknown.starts_with("Unknown system op"), "{unknown}");
    let report = run_reporting_traced(
        &[step(json!({"action": "system", "args": {"op": "nope"}}))],
        &|| false,
        &mut |_, _| Ok(()),
        &|_| {},
        &mut |_| {},
    )
    .0
    .unwrap();
    assert!(report.contains("Unknown system op"), "{report}");
}

#[test]
fn a_stale_id_is_caught_by_its_name() {
    assert!(id_matches_name("2048 • Play the Free Online Game", "2048"));
    assert!(!id_matches_name("What user context does the scheduled task run as?", "2048"));
    assert!(id_matches_name("Anything", ""), "no name given: trust the id");
}

#[test]
fn file_explorer_names_match_case_insensitively() {
    for name in ["explorer", "Explorer", "explorer.exe", "file explorer", "FILE EXPLORER", "files", "Files", "this pc", "This PC"] {
        assert!(is_file_explorer(name), "{name}");
    }
    for name in ["notepad", "chrome", "", "file", "explorer window"] {
        assert!(!is_file_explorer(name), "{name}");
    }
}

#[test]
fn cut_off_and_valued_names_still_match_their_id() {
    let full = "Which part of the assessment brief tells the tester when to stop?";
    assert!(id_matches_name(full, "Which part of the assessment brief tells the tester when to \u{2026}"));
    assert!(id_matches_name(full, &format!("{full} = \"stop_after\"")));
    assert!(!id_matches_name("Check", "Which part of the assessment brief"));
}

#[test]
fn press_with_a_modifier_repeats_one_shortcut() {
    let mut step = step("press");
    step.keys = vec!["ctrl".into(), "tab".into()];
    step.amount = Some(3);
    assert!(validate(&step).is_ok());
    assert!(crate::act::input::has_modifier(&step.keys));
}

#[test]
fn repeat_until_validates_conditions_steps_and_limits() {
    let parse = |value: serde_json::Value| -> Step { serde_json::from_value(value).unwrap() };
    let plan = |until: serde_json::Value| json!({
        "action": "repeat",
        "steps": [{"action": "wait", "amount": 1}],
        "until": until,
    });
    for until in [
        json!({"text": "Done"}),
        json!({"gone": "Busy"}),
        json!({"change": {"x": 10, "y": 20, "w": 30, "h": 40}}),
        json!({"color": "#00ff00", "x": 500, "y": 500, "tolerance": 30}),
        json!({"color": "#00ff00", "x": 500, "y": 500, "w": 100, "h": 50}),
    ] {
        assert!(validate(&parse(plan(until.clone()))).is_ok(), "{until}");
    }
    assert!(validate(&parse(json!({"action": "repeat", "steps": [], "until": {"text": "Done"}})))
        .unwrap_err()
        .contains("1 to 8"));
    let nine: Vec<serde_json::Value> = (0..9).map(|_| json!({"action": "wait", "amount": 1})).collect();
    assert!(validate(&parse(json!({"action": "repeat", "steps": nine, "until": {"text": "Done"}})))
        .unwrap_err()
        .contains("1 to 8"));
    let nested = json!({
        "action": "repeat",
        "steps": [{"action": "repeat", "steps": [{"action": "wait", "amount": 1}], "until": {"text": "Done"}}],
        "until": {"text": "Done"},
    });
    assert!(validate(&parse(nested)).unwrap_err().contains("another repeat"));
    assert!(validate(&parse(json!({"action": "repeat", "steps": [{"action": "wait", "amount": 1}]})))
        .unwrap_err()
        .contains("needs until"));
    assert!(validate(&parse(plan(json!({})))).unwrap_err().contains("exactly one"));
    assert!(validate(&parse(plan(json!({"text": "Done", "gone": "Busy"})))).unwrap_err().contains("exactly one"));
    assert!(validate(&parse(plan(json!({"change": {"x": 0, "y": 0, "w": 0, "h": 10}})))).is_err());
    assert!(validate(&parse(plan(json!({"change": {"x": 900, "y": 0, "w": 200, "h": 10}})))).is_err());
    assert!(validate(&parse(plan(json!({"color": "red", "x": 1, "y": 1})))).unwrap_err().contains("#rrggbb"));
    assert!(validate(&parse(plan(json!({"color": "#ffffff", "x": 1, "y": 1, "tolerance": 256}))))
        .unwrap_err()
        .contains("0 to 255"));
    assert!(validate(&parse(plan(json!({"text": ""})))).is_err());
    assert!(validate(&parse(json!({"action": "repeat", "steps": [{"action": "wait", "amount": 1}], "until": {"text": "Done"}, "amount": 201})))
        .unwrap_err()
        .contains("max rounds"));
    assert!(validate(&parse(json!({"action": "repeat", "steps": [{"action": "wait", "amount": 1}], "until": {"text": "Done"}, "duration": 120001})))
        .unwrap_err()
        .contains("max milliseconds"));
    assert!(validate(&parse(json!({"action": "repeat", "steps": [{"action": "wait", "amount": 1}], "until": {"text": "Done"}, "duration": 0}))).is_err());
}

#[test]
fn generalized_wait_conditions_validate_and_react_to_watches() {
    let parse = |value: serde_json::Value| -> Step { serde_json::from_value(value).unwrap() };
    assert!(validate(&parse(json!({"action": "wait", "state": "color", "color": "#ff0000", "x": 500, "y": 500, "tolerance": 40, "amount": 1000}))).is_ok());
    assert!(validate(&parse(json!({"action": "wait", "state": "color", "color": "#ff0000", "x": 100, "y": 100, "w": 50, "h": 50, "amount": 1000}))).is_ok());
    assert!(validate(&parse(json!({"action": "wait", "state": "color", "color": "nope", "x": 1, "y": 1}))).unwrap_err().contains("#rrggbb"));
    assert!(validate(&parse(json!({"action": "wait", "state": "color", "color": "#ffffff", "x": 1, "y": 1, "tolerance": 999}))).unwrap_err().contains("0 to 255"));
    assert!(validate(&parse(json!({"action": "wait", "state": "color", "color": "#ffffff"}))).is_err());
    assert!(validate(&parse(json!({"action": "wait", "state": "sound", "amount": 5000}))).is_ok());
    assert!(validate(&parse(json!({"action": "wait", "state": "sound", "amount": 0}))).is_err());
    assert!(validate(&parse(json!({"action": "wait", "state": "appear", "text": "Done", "amount": 1000}))).is_ok());
    assert!(validate(&parse(json!({"action": "wait", "state": "appear"}))).unwrap_err().contains("needs text"));
    assert!(validate(&parse(json!({"action": "wait", "state": "disappear", "text": "Busy"}))).is_ok());
    assert!(validate(&parse(json!({"action": "wait", "state": "change", "x": 10, "y": 20, "w": 100, "h": 50}))).is_ok());
    assert!(validate(&parse(json!({"action": "wait", "state": "change", "x": 10, "y": 20, "w": 0, "h": 50}))).is_err());
    assert!(validate(&parse(json!({"action": "wait", "state": "bogus"}))).unwrap_err().contains("appear, disappear, change, color or sound"));
    let color_watch = parse(json!({"action": "wait", "state": "color", "color": "#ffffff", "x": 500, "y": 500}));
    assert!(reacts_to_watch(&color_watch));
    assert!(!reacts_to_watch(&parse(json!({"action": "wait", "state": "sound", "amount": 1000}))));
    let reacted = with_reaction(&[color_watch]);
    assert_eq!(reacted.len(), 2);
    assert_eq!((reacted[1].x, reacted[1].y), (Some(500.0), Some(500.0)));
    assert!(validate(&reacted[1]).is_ok(), "the appended reaction click validates");
    let region = parse(json!({"action": "wait", "state": "color", "color": "#ffffff", "x": 100, "y": 200, "w": 100, "h": 50}));
    let reacted_region = with_reaction(&[region]);
    assert_eq!((reacted_region[1].x, reacted_region[1].y), (Some(150.0), Some(225.0)));
}

#[test]
fn track_validation_requires_region_then_and_line() {
    let parse = |value: serde_json::Value| -> Step { serde_json::from_value(value).unwrap() };
    assert!(validate(&parse(json!({"action": "track", "x": 100, "y": 100, "w": 200, "h": 100, "duration": 2000, "then": "report"}))).is_ok());
    assert!(validate(&parse(json!({"action": "track", "x": 100, "y": 100, "w": 200, "h": 100, "then": "follow"}))).is_ok());
    assert!(validate(&parse(json!({"action": "track", "x": 100, "y": 100, "w": 200, "h": 100, "then": "click_at_predicted", "at": {"x": 500}}))).is_ok());
    assert!(validate(&parse(json!({"action": "track", "x": 100, "y": 100, "w": 200, "h": 100, "then": "click_at_predicted", "at": {"y": 500}}))).is_ok());
    assert!(validate(&parse(json!({"action": "track", "x": 100, "y": 100, "w": 200, "then": "report"})))
        .unwrap_err()
        .contains("w and h must be given together"));
    assert!(validate(&parse(json!({"action": "track", "x": 100, "y": 100, "then": "report"})))
        .unwrap_err()
        .contains("needs x, y, w and h"));
    assert!(validate(&parse(json!({"action": "track", "x": 100, "y": 100, "w": 200, "h": 100, "then": "report", "duration": 0}))).is_err());
    assert!(validate(&parse(json!({"action": "track", "x": 100, "y": 100, "w": 200, "h": 100, "then": "report", "duration": 30001})))
        .unwrap_err()
        .contains("1 to 30000"));
    assert!(validate(&parse(json!({"action": "track", "x": 100, "y": 100, "w": 200, "h": 100})))
        .unwrap_err()
        .contains("needs then"));
    assert!(validate(&parse(json!({"action": "track", "x": 100, "y": 100, "w": 200, "h": 100, "then": "explode"})))
        .unwrap_err()
        .contains("then must be"));
    assert!(validate(&parse(json!({"action": "track", "x": 100, "y": 100, "w": 200, "h": 100, "then": "click_at_predicted"})))
        .unwrap_err()
        .contains("needs at"));
    assert!(validate(&parse(json!({"action": "track", "x": 100, "y": 100, "w": 200, "h": 100, "then": "click_at_predicted", "at": {"x": 500, "y": 500}})))
        .unwrap_err()
        .contains("exactly one"));
    assert!(validate(&parse(json!({"action": "track", "x": 100, "y": 100, "w": 200, "h": 100, "then": "click_at_predicted", "at": {"x": 1001}})))
        .unwrap_err()
        .contains("line"));
    assert!(validate(&parse(json!({"action": "track", "x": 100, "y": 100, "w": 200, "h": 100, "then": "follow", "at": {"x": 500}})))
        .unwrap_err()
        .contains("only for click_at_predicted"));
}

#[test]
fn press_beat_needs_amount_keys_and_valid_on_flag() {
    let parse = |value: serde_json::Value| -> Step { serde_json::from_value(value).unwrap() };
    assert!(validate(&parse(json!({"action": "press", "on": "beat", "keys": ["space"], "amount": 8, "duration": 15000}))).is_ok());
    assert!(validate(&parse(json!({"action": "press", "on": "beat", "keys": ["space"]})))
        .unwrap_err()
        .contains("needs amount"));
    assert!(validate(&parse(json!({"action": "press", "on": "tap", "keys": ["space"], "amount": 2})))
        .unwrap_err()
        .contains("only"));
    assert!(validate(&parse(json!({"action": "press", "keys": ["space"], "duration": 1000})))
        .unwrap_err()
        .contains("on beat"));
    assert!(validate(&parse(json!({"action": "press", "on": "beat", "keys": ["space"], "amount": 2, "duration": 0}))).is_err());
    assert!(validate(&parse(json!({"action": "click", "name": "Save", "on": "beat"})))
        .unwrap_err()
        .contains("only for press"));
}

#[test]
fn repeat_and_track_skip_or_require_the_closing_look() {
    let parse = |value: serde_json::Value| -> Step { serde_json::from_value(value).unwrap() };
    let wait_repeat = parse(json!({"action": "repeat", "steps": [{"action": "wait", "amount": 1}], "until": {"text": "Done"}}));
    assert!(skips_closing_look(&[wait_repeat]));
    let click_repeat = parse(json!({"action": "repeat", "steps": [{"action": "click", "name": "Next"}], "until": {"text": "Done"}}));
    assert!(!skips_closing_look(std::slice::from_ref(&click_repeat)));
    assert!(step_navigates(&click_repeat));
    let track = parse(json!({"action": "track", "x": 100, "y": 100, "w": 200, "h": 100, "then": "report"}));
    assert!(skips_closing_look(&[track]));
}

#[test]
fn clicking_a_text_field_counts_as_focus_and_id_wins_over_extra_point() {
    assert!(is_text_field_role("edit") && !is_text_field_role("button"));
    let mut click = step("click");
    click.id = Some(3);
    click.name = Some("Link".into());
    click.x = Some(10.0);
    click.y = Some(10.0);
    assert!(validate(&click).is_ok());
}

#[test]
fn an_id_without_its_name_is_refused() {
    for action in ["click", "double_click", "right_click", "type"] {
        let mut with_action = step(action);
        with_action.id = Some(32);
        assert!(validate(&with_action).is_err(), "{action} with only id must be refused");
        with_action.name = Some("   ".into());
        assert!(validate(&with_action).unwrap_err().contains("name"), "{action} with blank name is refused");
        with_action.name = None;
        with_action.x = Some(10.0);
        with_action.y = Some(20.0);
        assert!(validate(&with_action).unwrap_err().contains("id needs its name too"), "{action} with id and point");
        with_action.name = Some("New game".into());
        if action == "type" {
            with_action.text = Some("hello".into());
        }
        assert!(validate(&with_action).is_ok(), "{action} with id and name is accepted");
    }
    let mut click = step("click");
    click.id = Some(32);
    click.role = Some("button".into());
    assert!(validate(&click).unwrap_err().contains("needs name"));
    let mut type_only = step("type");
    type_only.text = Some("hello".into());
    assert!(validate(&type_only).is_ok(), "typing into the focused field needs no target");
}

#[test]
fn open_url_resolver_uses_named_exe_or_default_browser_plan() {
    assert_eq!(url_launch_plan(Some("C:/Apps/Brave.exe"), "https://example.test/"), UrlLaunch {
        file: "C:/Apps/Brave.exe".into(),
        parameters: Some("https://example.test/".into()),
    });
    assert_eq!(url_launch_plan(None, "https://example.test/"), UrlLaunch {
        file: "https://example.test/".into(),
        parameters: None,
    });
    let dir = std::env::temp_dir().join(format!("charlie-open-url-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    let exe = dir.join("Browser.EXE");
    std::fs::write(&exe, b"not run").unwrap();
    let script = dir.join("browser.bat");
    std::fs::write(&script, b"not run").unwrap();
    let folder = dir.join("Folder.exe");
    std::fs::create_dir_all(&folder).unwrap();
    assert_eq!(exe_candidate(exe.to_str().unwrap()), Some(exe.to_string_lossy().to_string()));
    assert_eq!(exe_candidate(script.to_str().unwrap()), None);
    assert_eq!(exe_candidate(folder.to_str().unwrap()), None, "a folder is not an executable");
    assert_eq!(exe_candidate(dir.join("missing.exe").to_str().unwrap()), None);
    assert_eq!(exe_candidate("not a path"), None);
    let _ = std::fs::remove_dir_all(&dir);

    for bad in [
        "",
        " https://example.test/",
        "https://example.test/a b",
        "https://example.test/\u{2003}",
        "https://example.test/\u{0000}",
        "https://example.test/\u{0007}",
        "https://example.test/\n",
        "ftp://example.test/",
        "javascript:alert(1)",
        "https://example.test/é",
    ] {
        let verdict = open_text_url(Some(bad));
        if bad == "https://example.test/é" {
            assert_eq!(verdict, Some(bad), "unicode path characters are allowed");
        } else {
            assert_eq!(verdict, None, "{bad:?}");
        }
    }
}

fn field_target(name: &str, id: &str, rect: (i32, i32, i32, i32)) -> crate::act::background::ResolvedTarget {
    crate::act::background::ResolvedTarget { root: 1, runtime_id: id.into(), role: "edit".into(), name: name.into(), rect, password: false }
}

#[test]
fn a_click_that_leaves_the_keyboard_in_another_field_is_noticed() {
    let title = field_target("Title", "7,1", (10, 10, 200, 40));
    let cursor = |id: &str, name: &str, rect| Cursor { id: id.into(), role: "edit".into(), name: name.into(), rect };
    let page = cursor("7,2", "Page", (0, 100, 800, 900));
    assert!(cursor_stayed(&page, &page, &title));
    assert!(!cursor_stayed(&page, &cursor("7,1", "Title", title.rect), &title), "the clicked field has it");
    assert!(!cursor_stayed(&page, &cursor("7,3", "Search", (0, 50, 800, 90)), &title), "the click opened another field");
    let inner = cursor("7,4", "", (12, 12, 180, 38));
    assert!(!cursor_stayed(&inner, &inner, &title), "a field inside the clicked one");
    let twin = cursor("7,5", "Title", (0, 0, 0, 0));
    assert!(!cursor_stayed(&twin, &twin, &title), "a hidden field that takes the keys for the clicked one");
}

#[test]
fn long_text_sent_with_no_field_is_never_reported_as_typed() {
    let story = "Once upon a time. ".repeat(20);
    let page = Cursor { id: "7,2".into(), role: "edit".into(), name: "Page".into(), rect: (0, 0, 9, 9) };
    assert!(may_be_lost(&story, None, None));
    assert!(!may_be_lost(&story, Some(&page), None), "a page that hides its text still has the keyboard");
    assert!(!may_be_lost(&story, None, Some(&story)), "an editor that is no plain text field shows it");
    assert!(!may_be_lost("crane", None, None), "a game takes keys without a field");
}

#[test]
fn a_target_is_found_again_by_what_it_is_not_by_its_old_number() {
    let mut share = element("button", "Share", "", (900, 10, 990, 40));
    share.runtime_id = Some("7,9".into());
    let mut title = element("edit", "Title", "", (10, 10, 200, 40));
    title.runtime_id = Some("7,1".into());
    let target = field_target("Title", "7,1", (10, 10, 200, 40));
    assert_eq!(listed_again(&[share.clone(), title], &target).unwrap().name, "Title");
    assert!(listed_again(&[share], &target).is_none(), "another item with the old number is not the target");
}

#[test]
fn text_with_a_field_over_it_means_the_field() {
    let text = (10, 10, 200, 40);
    assert!(field_over_text(text, "edit", (8, 8, 204, 42)));
    assert!(!field_over_text(text, "button", (8, 8, 204, 42)), "another control covers the text");
    assert!(!field_over_text(text, "edit", (0, 0, 900, 700)), "a page over the text is not its field");
}

#[test]
fn a_button_that_vanishes_after_its_pattern_press_worked() {
    // Window 0 has no elements, so the target reads as missing the way a pressed button does once its page moved on.
    let target = crate::act::background::ResolvedTarget {
        root: 0,
        runtime_id: "7,42".into(),
        role: "button".into(),
        name: "Next".into(),
        rect: (10, 10, 90, 40),
        password: false,
    };
    let step = click_step();
    let after = observe_background_signals(&step, Some(&target), true);
    assert_eq!(verify_step(&step, Some("Next"), &click_signals(), &after, None, None, |_, _, _, _, _| false), VerifyOutcome::Changed);
    assert!(observe_background_signals(&step, Some(&target), false).target_lost, "missing before the press is still a lost target");
}

#[test]
fn a_click_where_typing_already_goes_is_done_even_when_nothing_changes() {
    let screen = (0, 0, 1920, 1080);
    let visible = (100, 200, 500, 240);
    assert!(typing_field_at((300, 220), "edit", visible, screen));
    assert!(!typing_field_at((300, 600), "document", visible, screen), "the keyboard is in another field on the screen");
    let hidden = (41, -9936, 666, -9918);
    assert!(typing_field_at((480, 270), "document", hidden, screen), "an editor that draws its own page hides its field");
    assert!(typing_field_at((480, 270), "", hidden, screen));
    assert!(!typing_field_at((480, 270), "button", hidden, screen), "a button that did nothing is still a failed click");
    assert!(!plain_click_can_type(&click_step(), None));
}

#[test]
fn a_step_message_names_the_action_once() {
    let step: Step = serde_json::from_value(json!({"action": "click", "x": 250.0, "y": 250.0})).unwrap();
    assert_eq!(step_label(&step), "that spot");
    let step: Step = serde_json::from_value(json!({"action": "click", "x": 250.0, "y": 250.0, "target": "page body"})).unwrap();
    assert_eq!(step_label(&step), "page body");
}

#[test]
fn verification_accepts_text_field_clicks_but_never_target_lost() {
    assert!(verification_passed(&click_step(), VerifyOutcome::Changed, None));
    let mut typed = click_step();
    typed.action = "type".into();
    assert!(!verification_passed(&typed, VerifyOutcome::NoChange, Some("edit")));
    let mut click = click_step();
    click.action = "double_click".into();
    assert!(!verification_passed(&click, VerifyOutcome::NoChange, Some("edit")));
    for role in ["edit", "combobox", "combo box", "search", "textbox", "text field", "searchbox", " EDIT "] {
        assert!(is_text_field_role(role), "{role}");
        let mut single = click_step();
        single.action = "click".into();
        assert!(verification_passed(&single, VerifyOutcome::NoChange, Some(role)), "{role}");
        assert!(verification_passed(&single, VerifyOutcome::ChangedElsewhere, Some(role)), "{role}");
        assert!(!verification_passed(&single, VerifyOutcome::TargetLost, Some(role)), "a lost text field is not success");
    }
    for role in ["button", "link", "checkbox", "", "custom"] {
        assert!(!is_text_field_role(role), "{role}");
        assert!(!verification_passed(&click_step(), VerifyOutcome::NoChange, Some(role)), "{role}");
    }
    assert!(!verification_passed(&click_step(), VerifyOutcome::NoChange, None));
}

#[test]
fn step_validation_bounds_nan_unicode_and_empty_values() {
    let valid = |value: Value| serde_json::from_value::<Step>(value).is_ok_and(|parsed| validate(&parsed).is_ok());
    let invalid = |value: Value| serde_json::from_value::<Step>(value).map_or(true, |parsed| validate(&parsed).is_err());

    for action in ["look", "photo"] {
        assert!(valid(json!({"action": action})));
    }
    assert!(invalid(json!({"action": ""})));
    assert!(invalid(json!({"action": "LOOK"})));
    assert!(invalid(json!({"action": "look", "extra": 1})), "unknown fields are refused");
    let mut nan = step("click");
    nan.name = Some("Save".into());
    for bad in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY, -0.0001, 1000.0001] {
        let mut step = nan.clone();
        step.x = Some(bad);
        step.y = Some(10.0);
        assert!(validate(&step).is_err(), "x={bad}");
        let mut step = nan.clone();
        step.w = Some(bad);
        step.h = Some(10.0);
        step.x = Some(10.0);
        step.y = Some(10.0);
        assert!(validate(&step).is_err(), "w={bad}");
        let mut step = nan.clone();
        step.to_x = Some(bad);
        step.to_y = Some(10.0);
        step.action = "drag".into();
        assert!(validate(&step).is_err(), "to_x={bad}");
    }
    assert!(valid(json!({"action": "click", "x": 0, "y": 1000})));
    assert!(invalid(json!({"action": "click", "x": 10})));
    assert!(invalid(json!({"action": "click", "name": "Save", "w": 10})));
    assert!(invalid(json!({"action": "click", "name": "Save", "x": 0, "y": 0, "w": 10, "h": 10})));
    assert!(invalid(json!({"action": "click", "name": "Save", "x": 999, "y": 0, "w": 2, "h": 1})));
    assert!(valid(json!({"action": "wait", "state": "change", "x": 0, "y": 0, "w": 1000, "h": 1000})));

    let unicode_name = "é".repeat(120);
    let mut named = step("click");
    named.name = Some(unicode_name.clone());
    assert!(validate(&named).is_ok(), "120 unicode chars are accepted");
    named.name = Some(format!("{unicode_name}é"));
    assert!(validate(&named).unwrap_err().contains("120"));
    named.name = Some("Save\nNext".into());
    assert!(validate(&named).unwrap_err().contains("visible element label"));
    assert!(valid(json!({"action": "click", "name": "  Save  "})));
    assert!(invalid(json!({"action": "click", "name": "   "})));
    let mut role = step("click");
    role.name = Some("Save".into());
    role.role = Some(" BUTTON ".into());
    assert!(validate(&role).is_ok());
    role.role = Some("buttón".into());
    assert!(invalid(json!({"action": "click", "name": "Save", "role": "buttón"})));

    let long = "é".repeat(TYPE_LIMIT);
    assert!(valid(json!({"action": "type", "text": long})));
    assert!(invalid(json!({"action": "type", "text": format!("{long}é")})));
    assert!(invalid(json!({"action": "type", "text": ""})));
    assert!(valid(json!({"action": "type", "text": "  ", "state": "append"})));
    assert!(valid(json!({"action": "type", "text": "hi", "state": "replace"})), "replace is the default and never refused");
    assert!(invalid(json!({"action": "type", "id": 1, "name": "Search", "text": "x", "state": "other"})));

    assert!(invalid(json!({"action": "focus", "window": ""})));
    assert!(invalid(json!({"action": "focus", "window": "a\nb"})));
    assert!(valid(json!({"action": "focus", "window": "é".repeat(120)})));
    assert!(valid(json!({"action": "snap", "state": "maximize"})));
    assert!(invalid(json!({"action": "snap", "state": "MAXIMIZE"})));
    assert!(invalid(json!({"action": "snap", "state": "flip"})));

    for app in ["cmd", "PowerShell", "Windows Terminal", "wt", "Run", "cmd.exe", "C:\\evil.exe", "a/b", "c:d", ""] {
        assert!(invalid(json!({"action": "open", "app": app})), "{app}");
    }
    assert!(valid(json!({"action": "open", "app": "é".repeat(120)})));
    assert!(invalid(json!({"action": "open", "app": "é".repeat(121)})));

    assert!(valid(json!({"action": "key", "keys": ["ctrl", "s"]})));
    assert!(invalid(json!({"action": "key", "keys": []})));
    assert!(invalid(json!({"action": "key", "keys": ["win", "r"]})));
    assert!(valid(json!({"action": "key", "keys": ["ctrl", "alt", "delete"]})), "system keys validate; confirm blocks them before acting");
    assert!(crate::confirm::blocked("key", None, None, &["ctrl".into(), "alt".into(), "delete".into()], "", "").is_some());
    assert!(valid(json!({"action": "scroll", "direction": "up"})));
    assert!(invalid(json!({"action": "scroll", "direction": "UP"})));
    assert!(invalid(json!({"action": "scroll", "direction": "sideways"})));
    assert!(valid(json!({"action": "drag", "id": 1, "to_id": 2})));
    assert!(valid(json!({"action": "drag", "x": 0, "y": 0, "to_x": 10, "to_y": 10})));
    assert!(invalid(json!({"action": "drag", "x": 0, "to_x": 10, "to_y": 10})));
    assert!(invalid(json!({"action": "drag", "name": "Save"})));

    assert!(valid(json!({"action": "learn", "text": "é".repeat(400)})));
    assert!(invalid(json!({"action": "learn", "text": format!("{}é", "é".repeat(400))})));
    assert!(invalid(json!({"action": "learn", "text": "   "})));
    assert!(valid(json!({"action": "wait", "text": "é".repeat(200), "state": "appear"})));
    assert!(invalid(json!({"action": "wait", "text": format!("{}é", "é".repeat(200)), "state": "appear"})));
    assert!(invalid(json!({"action": "wait", "text": "Done\nNow", "state": "appear"})));
    assert!(valid(json!({"action": "wait", "text": "Done", "state": "disappear", "x": 1})), "stray geometry on a text wait is ignored");

    assert!(valid(json!({"action": "wait", "state": "color", "color": "00FF80", "x": 100, "y": 100, "w": 10, "h": 10, "tolerance": 0})));
    assert!(valid(json!({"action": "wait", "state": "color", "color": "#00ff80", "x": 100, "y": 100, "tolerance": 255})));
    assert!(invalid(json!({"action": "wait", "state": "color", "color": "#00ff80", "x": 100, "y": 100, "tolerance": 256})));
    assert!(invalid(json!({"action": "wait", "state": "color", "color": "#00ff8", "x": 100, "y": 100})));
    assert!(invalid(json!({"action": "wait", "state": "color", "color": "#00ff80", "x": 100, "y": 100, "tolerance": -1})));
    assert!(invalid(json!({"action": "wait", "state": "color", "color": "#00ff80", "x": 100.5, "y": 100, "w": 1000, "h": 1})));
    assert!(valid(json!({"action": "wait", "state": "color", "color": "#00ff80", "x": 100, "y": 100, "w": 10})), "a lone w falls back to the default sample box");
    assert!(invalid(json!({"action": "wait", "state": "sound", "amount": -1})));
    assert!(invalid(json!({"action": "wait", "state": "sound", "amount": 4294967296.0})));

    assert!(valid(json!({"action": "repeat", "steps": [{"action": "wait", "amount": 1}], "until": {"color": "#00ff80", "x": 0, "y": 0, "w": 1000, "h": 1000, "tolerance": 255}})));
    assert!(invalid(json!({"action": "repeat", "steps": [{"action": "wait", "amount": 1}], "until": {"color": "#00ff80", "x": 0, "y": 0, "w": 1001, "h": 10}})));
    assert!(invalid(json!({"action": "repeat", "steps": [{"action": "wait", "amount": 1}], "until": {"color": "#00ff80", "x": 0, "y": 0, "w": 10, "h": 10, "tolerance": 256}})));
    assert!(invalid(json!({"action": "repeat", "steps": [{"action": "wait", "amount": 1}], "until": [{"text": "Done"}]})));
    assert!(invalid(json!({"action": "repeat", "steps": [{"action": "wait", "amount": 1}], "until": {"text": "Done", "color": "#00ff80"}})));
    assert!(invalid(json!({"action": "repeat", "steps": [{"action": "look"}], "until": {"text": "Done"}})));
    assert!(invalid(json!({"action": "repeat", "steps": [{"action": "photo"}], "until": {"text": "Done"}})));
    assert!(invalid(json!({"action": "repeat", "steps": [{"action": "wait", "amount": 1}], "until": {"gone": "Busy", "x": 10}})));
    let mut track_at = step("track");
    (track_at.x, track_at.y, track_at.w, track_at.h) = (Some(0.0), Some(0.0), Some(100.0), Some(100.0));
    track_at.then = Some("click_at_predicted".into());
    track_at.at = Some(crate::act::conditions::At { x: Some(f64::NAN), y: None });
    assert!(validate(&track_at).is_err(), "NaN track line is refused");

    assert!(valid(json!({"action": "press", "keys": ["up", "down"], "amount": 1})));
    assert!(valid(json!({"action": "press", "keys": ["ctrl", "tab"], "amount": 300})));
    assert!(invalid(json!({"action": "press", "keys": ["up"], "amount": 301})));
    assert!(invalid(json!({"action": "press", "keys": ["up"], "amount": 0})));
    let nine: Vec<&str> = vec!["a"; 9];
    assert!(invalid(json!({"action": "press", "keys": nine})));
}


#[test]
fn a_click_point_sent_as_at_becomes_the_steps_point() {
    let step: Step = serde_json::from_value(serde_json::json!({ "action": "click", "at": { "x": 500, "y": 400 } })).unwrap();
    let step = lift_point(step);
    assert_eq!((step.x, step.y), (Some(500.0), Some(400.0)));
    assert!(step.at.is_none());
    let track: Step = serde_json::from_value(serde_json::json!({ "action": "track", "at": { "x": 500 } })).unwrap();
    assert!(lift_point(track).at.is_some());
}

#[test]
fn a_repeated_ambiguous_name_takes_the_top_most_clickable_match() {
    let elements = vec![
        element("text", "Musa", "", (0, 10, 50, 20)),
        element("link", "Musa", "", (0, 300, 50, 310)),
        element("link", "Musa", "", (0, 100, 50, 110)),
    ];
    assert_eq!(first_clickable(&elements, &[0, 1, 2]), 2, "the top-most link, not the plain text above it");
    assert_eq!(first_clickable(&elements, &[0]), 0, "no clickable match falls back to the top-most");
}

#[test]
fn url_opens_in_named_or_front_browser_and_report_is_honest() {
    assert_eq!(url_browser("Chrome", Some("brave.exe")), "Chrome", "a named browser wins");
    assert_eq!(url_browser("", Some("brave.exe")), "brave", "no name uses the default browser");
    assert_eq!(url_browser("browser", None), "", "Windows decides when it names no default");
    let open = |value: serde_json::Value| validate(&serde_json::from_value::<Step>(value).unwrap());
    assert!(open(json!({ "action": "open", "text": "https://a.b" })).is_ok(), "an address needs no app name");
    assert!(open(json!({ "action": "open", "text": "a.b" })).is_err());
    assert_eq!(
        opened_url_report("https://a.b", "brave", "A - Brave", "brave.exe"),
        "Opened https://a.b in brave; \"A - Brave\" (brave.exe) is in front."
    );
    assert!(opened_url_report("https://a.b", "chrome", "A - Brave", "brave.exe").starts_with("Asked chrome to open https://a.b, but"));
    assert!(opened_url_report("https://a.b", "", "Doc", "notepad.exe").contains("still in front"));
    assert!(opened_url_report("https://a.b", "", "A", "msedge.exe").starts_with("Opened https://a.b in the default browser"));
}

#[test]
fn reaction_click_is_a_point_click_armed_before_the_watch() {
    let step = |value: serde_json::Value| -> Step { serde_json::from_value(value).unwrap() };
    assert!(is_point_click(&step(json!({ "action": "click", "x": 500, "y": 250 }))));
    assert!(!is_point_click(&step(json!({ "action": "click", "id": 3, "name": "Go" }))));
    assert!(!is_point_click(&step(json!({ "action": "key", "keys": ["space"] }))));
}

#[test]
fn a_stale_id_with_an_ambiguous_name_takes_the_match_listed_nearest_it() {
    let elements = vec![
        element("link", "Image", "", (0, 10, 50, 20)),
        element("button", "Other", "", (0, 30, 50, 40)),
        element("image", "Image", "", (0, 50, 50, 60)),
        element("link", "Image", "", (0, 70, 50, 80)),
    ];
    assert_eq!(nearest_listed(&elements, &[0, 2, 3], 3), Some(2), "id 3 is listed exactly");
    assert_eq!(nearest_listed(&elements, &[0, 2, 3], 9), Some(3), "a drifted id takes the closest listing");
    assert_eq!(nearest_listed(&[element("image", "A", "", (0, 0, 1, 1)), element("link", "A", "", (0, 9, 1, 10))], &[0, 1], 1), Some(0));
    assert_eq!(nearest_listed(&elements, &[], 3), None);
}

#[test]
fn a_background_frame_read_never_renumbers_the_list_the_model_holds() {
    let listed = |name: &str| Items { text: format!("[1] button \"{name}\""), snapshot: snapshot_with("app.exe".into(), 7, 1, vec![element("button", name, "", (0, 0, 10, 10))]) };
    let mut held = None;
    assert_eq!(offer_into(&mut held, Some(listed("Play"))).as_deref(), Some("[1] button \"Play\""));
    assert_eq!(held.as_ref().unwrap().elements[0].name, "Play", "with no list held, the frame's list is installed");
    let text = offer_into(&mut held, Some(listed("Ad")));
    assert_eq!(text.as_deref(), Some("[1] button \"Ad\""));
    assert_eq!(held.as_ref().unwrap().elements[0].name, "Play", "the model's ids keep pointing at the list it saw");
}

#[test]
fn a_tabs_close_button_is_told_from_the_pages_own() {
    let mut items = vec![
        element("tab", "Inbox", "", (0, 100, 240, 140)),
        element("button", "Close", "", (210, 108, 234, 132)),
        element("button", "Close", "", (900, 500, 930, 530)),
        element("button", "Mute", "", (180, 108, 204, 132)),
    ];
    name_tab_close_buttons(&mut items);
    assert_eq!(items.iter().map(|e| e.name.as_str()).collect::<Vec<_>>(), ["Inbox", "Close the tab Inbox", "Close", "Mute"]);
}

#[test]
fn window_caption_buttons_are_named_as_window_buttons() {
    let window = (0, 0, 1920, 1080);
    assert_eq!(caption_button_name("button", "Close", (1874, 0, 1920, 40), window).as_deref(), Some("Close whole app"));
    assert_eq!(caption_button_name("button", "Minimize", (1782, 0, 1828, 40), window).as_deref(), Some("Minimize whole app"));
    assert_eq!(caption_button_name("button", "Close", (900, 500, 960, 530), window), None, "a dialog's own Close stays");
    assert_eq!(caption_button_name("tab", "Close", (1874, 0, 1920, 40), window), None);
    assert_eq!(caption_button_name("button", "Close tab", (1874, 0, 1920, 40), window), None);
}

fn bench_item_id(look_text: &str, wanted: &str) -> Option<u32> {
    let needle = wanted.to_ascii_lowercase();
    let mut partial = None;
    for line in look_text.lines() {
        let Some(rest) = line.trim_start().strip_prefix('[') else { continue };
        let Some((id_text, after_id)) = rest.split_once(']') else { continue };
        let Ok(id) = id_text.parse::<u32>() else { continue };
        let Some((_, quoted)) = after_id.split_once('"') else { continue };
        let Some((name, _)) = quoted.split_once('"') else { continue };
        let lower = name.to_ascii_lowercase();
        if lower == needle {
            return Some(id);
        }
        if partial.is_none() && lower.contains(&needle) {
            partial = Some(id);
        }
    }
    partial
}

fn bench_run_chunk(
    steps: Vec<Step>,
    start_index: usize,
) -> (Result<String, String>, Vec<(usize, String, crate::act::stages::StageMs)>) {
    let actions: Vec<String> = steps.iter().map(|s| s.action.clone()).collect();
    crate::platform::com::on_com_thread(move || {
        crate::act::take_back::start();
        let stop = || false;
        let mut before = |step: &Step, _inner: bool| -> Result<(), String> {
            crate::act::take_back::check()?;
            if matches!(
                step.action.as_str(),
                "click" | "double_click" | "right_click" | "type" | "key" | "press" | "drag" | "scroll"
            ) {
                focus_item_window(step)?;
                let target = match crate::act::stages::timed(crate::act::stages::Stage::Resolve, || resolve_target(step)) {
                    Ok(target) => target,
                    Err(error) => {
                        if error.starts_with("target_lost") {
                            reread_after_target_lost();
                        }
                        if let Some(route) = step.name.as_deref().and_then(keyboard_route_for) {
                            return Err(route.offer());
                        }
                        return Err(error);
                    }
                };
                let aimed = target.as_ref().map(|target| target.name.clone());
                let point = target.as_ref().map(|target| target.point).or_else(foreground_center);
                let front = match point {
                    Some(point) => crate::act::stops::front_under_point(point, root_window_under_point, |hwnd| {
                        window_front_for(hwnd, &step.action, aimed.as_deref())
                    }),
                    None => crate::act::stops::Front::default(),
                };
                if let Some(hard) = crate::act::stops::classify(&front, &step.action, aimed.as_deref()) {
                    return Err(crate::act::stops::refusal(hard));
                }
                if let Some(reason) = crate::confirm::blocked(&step.action, aimed.as_deref(), step.text.as_deref(), &step.keys, &front.title, &front.process) {
                    return Err(format!("{} was not done: {reason}.", crate::act::describe(step)));
                }
                cache_resolved_target(target);
            }
            Ok(())
        };
        let (result, trace) = run_reporting_traced(&steps, &stop, &mut before, &|_| {}, &mut |_| {});
        let rows = trace
            .step_ms
            .into_iter()
            .enumerate()
            .map(|(offset, ms)| {
                let action = actions.get(offset).cloned().unwrap_or_default();
                (start_index + offset, action, ms)
            })
            .collect();
        (result, rows)
    })
}

fn bench_append_jsonl(rows: &[serde_json::Value]) {
    use std::io::Write;
    let dir = crate::downloads::app_data_dir();
    let _ = std::fs::create_dir_all(&dir);
    let path = dir.join("bench.jsonl");
    let mut file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&path)
        .expect("open bench.jsonl");
    for row in rows {
        writeln!(file, "{row}").expect("write bench.jsonl row");
    }
}

fn bench_report_plan(plan: &str, label: &str, rows: &[(usize, String, crate::act::stages::StageMs)]) {
    let mut json_rows = Vec::with_capacity(rows.len() + 2);
    let (mut see, mut read, mut resolve, mut act, mut check, mut settle, mut total) = (0u64, 0u64, 0u64, 0u64, 0u64, 0u64, 0u64);
    let mut max_total = 0u64;
    for (index, action, ms) in rows {
        println!(
            "plan={plan} index={index} action={action} see={} read={} resolve={} act={} check={} settle={} total={}",
            ms.see, ms.read, ms.resolve, ms.act, ms.check, ms.settle, ms.total
        );
        json_rows.push(json!({
            "label": label,
            "plan": plan,
            "index": index,
            "action": action,
            "see": ms.see,
            "read": ms.read,
            "resolve": ms.resolve,
            "act": ms.act,
            "check": ms.check,
            "settle": ms.settle,
            "total": ms.total,
        }));
        see += ms.see;
        read += ms.read;
        resolve += ms.resolve;
        act += ms.act;
        check += ms.check;
        settle += ms.settle;
        total += ms.total;
        max_total = max_total.max(ms.total);
    }
    let count = rows.len().max(1) as u64;
    let avg = (see / count, read / count, resolve / count, act / count, check / count, settle / count, total / count);
    println!(
        "plan={plan} avg see={} read={} resolve={} act={} check={} settle={} total={} max_total={max_total}",
        avg.0, avg.1, avg.2, avg.3, avg.4, avg.5, avg.6
    );
    json_rows.push(json!({
        "label": label,
        "plan": plan,
        "row": "avg",
        "see": avg.0,
        "read": avg.1,
        "resolve": avg.2,
        "act": avg.3,
        "check": avg.4,
        "settle": avg.5,
        "total": avg.6,
    }));
    json_rows.push(json!({
        "label": label,
        "plan": plan,
        "row": "max",
        "total": max_total,
    }));
    bench_append_jsonl(&json_rows);
}

fn bench_click_step(look_text: &str, name: &str) -> Step {
    let value = match bench_item_id(look_text, name) {
        Some(id) => json!({ "action": "click", "id": id, "name": name }),
        None => json!({ "action": "click", "name": name }),
    };
    serde_json::from_value(value).unwrap()
}

#[test]
#[ignore = "live benchmark: drives Notepad and Edge on the owner desktop"]
fn bench_notepad_and_edge_steps() {
    let label = std::env::var("CHARLIE_BENCH_LABEL").unwrap_or_else(|_| "run".into());
    let html_path = std::env::temp_dir().join("charlie-bench.html");
    let paragraphs: String = (1..=30)
        .map(|i| format!("<p>Paragraph {i}: local benchmark filler text for scrolling without network access.</p>\n"))
        .collect();
    let html = format!(
        "<!doctype html>\n<html lang=\"en\"><head><meta charset=\"utf-8\"><title>Charlie Bench</title></head>\n\
        <body><h1>Charlie Live Benchmark</h1>\n\
        <label for=\"name\">Name</label><input id=\"name\" type=\"text\">\n\
        <button id=\"add\" type=\"button\">Add</button>\n\
        <ul id=\"items\"></ul>\n\
        <label><input id=\"done\" type=\"checkbox\">Done</label>\n\
        {paragraphs}\n\
        <script>document.getElementById('add').addEventListener('click',()=>{{const input=document.getElementById('name');const li=document.createElement('li');li.textContent=input.value;document.getElementById('items').appendChild(li);input.value='';}});</script>\n\
        </body></html>\n"
    );
    std::fs::write(&html_path, html).expect("write charlie-bench.html");
    // Charlie opens only http(s) links, so the page is served from a one-file server on localhost.
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind bench server");
    let file_url = format!("http://127.0.0.1:{}/charlie-bench.html", listener.local_addr().unwrap().port());
    let page = std::fs::read(&html_path).expect("read charlie-bench.html");
    std::thread::spawn(move || {
        use std::io::{Read, Write};
        for mut stream in listener.incoming().flatten() {
            let mut request = [0u8; 1024];
            let _ = stream.read(&mut request);
            let _ = write!(stream, "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", page.len());
            let _ = stream.write_all(&page);
        }
    });

    let parse = |value: serde_json::Value| -> Step { serde_json::from_value(value).unwrap() };

    let notepad_steps = vec![
        parse(json!({ "action": "open", "app": "notepad" })),
        parse(json!({ "action": "wait", "amount": 500 })),
        parse(json!({ "action": "type", "text": "First benchmark line.\nSecond benchmark line." })),
        parse(json!({ "action": "key", "keys": ["ctrl", "a"] })),
        parse(json!({ "action": "key", "keys": ["ctrl", "c"] })),
        parse(json!({ "action": "key", "keys": ["end"] })),
        parse(json!({ "action": "type", "text": " More text.", "state": "append" })),
        parse(json!({ "action": "key", "keys": ["ctrl", "z"] })),
        parse(json!({ "action": "look" })),
        parse(json!({ "action": "key", "keys": ["escape"] })),
    ];
    let (notepad_result, notepad_rows) = bench_run_chunk(notepad_steps, 1);
    bench_report_plan("notepad", &label, &notepad_rows);
    let notepad_report = notepad_result.unwrap_or_else(|error| panic!("notepad plan error: {error}"));
    println!("notepad report:\n{notepad_report}");
    assert!(!notepad_report.contains("failed") && !notepad_report.contains("Stopped"), "notepad report had failure:\n{notepad_report}");

    let edge_open_steps = vec![
        parse(json!({ "action": "open", "app": "msedge", "text": file_url })),
        parse(json!({ "action": "look" })),
    ];
    let (edge_open_result, mut edge_rows) = bench_run_chunk(edge_open_steps, 1);
    let edge_open_report = match edge_open_result {
        Ok(report) => report,
        Err(error) => {
            bench_report_plan("edge", &label, &edge_rows);
            panic!("edge open/look error: {error}");
        }
    };
    let edge_rest_steps = vec![
        bench_click_step(&edge_open_report, "Name"),
        parse(json!({ "action": "type", "text": "Ada" })),
        bench_click_step(&edge_open_report, "Add"),
        bench_click_step(&edge_open_report, "Done"),
        parse(json!({ "action": "scroll", "direction": "down" })),
        parse(json!({ "action": "scroll", "direction": "up" })),
        parse(json!({ "action": "look" })),
        parse(json!({ "action": "key", "keys": ["ctrl", "w"] })),
    ];
    let (edge_rest_result, edge_rest_rows) = bench_run_chunk(edge_rest_steps, 3);
    edge_rows.extend(edge_rest_rows);
    bench_report_plan("edge", &label, &edge_rows);
    let edge_rest_report = edge_rest_result.unwrap_or_else(|error| panic!("edge plan error: {error}"));
    let edge_report = format!("{edge_open_report}\n{edge_rest_report}");
    println!("edge report:\n{edge_report}");
    assert!(!edge_report.contains("failed") && !edge_report.contains("Stopped"), "edge report had failure:\n{edge_report}");
}

#[test]
fn runtime_id_formatting_matches_safearray_path() {
    let sample = [42, 1001, -7, 0];
    let formatted = format_runtime_id(&sample);
    assert_eq!(formatted.as_deref(), Some("42,1001,-7,0"));
    assert_eq!(format_runtime_id(&[]), None);

    #[cfg(windows)]
    {
        use windows::Win32::System::Com::SAFEARRAYBOUND;
        use windows::Win32::System::Ole::{SafeArrayCreate, SafeArrayDestroy, SafeArrayPutElement};
        use windows::Win32::System::Variant::VT_I4;
        unsafe {
            let bounds = SAFEARRAYBOUND { cElements: sample.len() as u32, lLbound: 0 };
            let array = SafeArrayCreate(VT_I4, 1, &bounds);
            assert!(!array.is_null());
            for (i, val) in sample.iter().enumerate() {
                let index = i as i32;
                let hr = SafeArrayPutElement(array, &index, val as *const i32 as *const core::ffi::c_void);
                assert!(hr.is_ok(), "SafeArrayPutElement failed: {hr:?}");
            }
            let from_array = read_safearray_i32(array as *const _);
            let _ = SafeArrayDestroy(array);
            assert_eq!(from_array, formatted);
        }
    }
}

#[test]
fn point_element_acceptance_rule() {
    let target_rect = (100, 100, 200, 140); // area 4000
    let ids = |slice: &[&str]| slice.iter().map(|s| s.to_string()).collect::<Vec<_>>();

    // Exact match.
    assert!(point_element_matches("t", target_rect, &ids(&["t"]), &ids(&["t"]), target_rect));

    // Point element is a descendant of target within 5 parent hops.
    assert!(point_element_matches(
        "t",
        target_rect,
        &ids(&["p0", "p1", "p2", "p3", "p4", "t"]),
        &ids(&["t"]),
        (110, 110, 150, 130),
    ));

    // Beyond 5 parent hops is rejected.
    assert!(!point_element_matches(
        "t",
        target_rect,
        &ids(&["p0", "p1", "p2", "p3", "p4", "p5", "t"]),
        &ids(&["t"]),
        (110, 110, 150, 130),
    ));

    // Target is a descendant of point element within 2x target area -> accepted.
    assert!(point_element_matches(
        "t",
        target_rect,
        &ids(&["parent"]),
        &ids(&["t", "parent"]),
        (90, 90, 210, 150), // 120 * 60 = 7200 <= 8000
    ));

    // Target is a descendant of point element larger than 2x target area -> rejected.
    assert!(!point_element_matches(
        "t",
        target_rect,
        &ids(&["parent"]),
        &ids(&["t", "parent"]),
        (0, 0, 300, 200), // 60000 > 8000
    ));

    // Unrelated element is rejected.
    assert!(!point_element_matches(
        "t",
        target_rect,
        &ids(&["other", "window"]),
        &ids(&["t", "window"]),
        target_rect,
    ));
}

#[test]
fn plain_point_snap_rule() {
    let requested = (102, 105);
    let small_button = (100, 100, 180, 140); // 80 * 40 = 3200 < 16000
    assert_eq!(snap_plain_point(requested, "button", "Save", small_button), aim_point("button", small_button));

    // Large clickable control (>= 200x80) keeps exact x,y.
    let large_button = (0, 0, 200, 80);
    assert_eq!(snap_plain_point(requested, "button", "Canvas", large_button), requested);

    // Unnamed clickable control keeps exact x,y.
    assert_eq!(snap_plain_point(requested, "button", "   ", small_button), requested);

    // Small non-clickable control keeps exact x,y.
    assert_eq!(snap_plain_point(requested, "document", "Editor", small_button), requested);

    // Ground/OCR/icon point check rejects a different named control and never snaps.
    assert!(check_ground_point_name("Save", "button", "Save").is_ok());
    assert!(check_ground_point_name("Save", "pane", "").is_ok());
    let mismatch = check_ground_point_name("Save", "button", "Delete").unwrap_err();
    assert!(mismatch.starts_with("aim_missed:"), "{mismatch}");
}

#[test]
fn settle_timing_rule() {
    let start = Instant::now();
    assert!(!settle_complete(start, start, start, false));
    assert!(!settle_complete(start, start, start + Duration::from_millis(49), false));
    assert!(settle_complete(start, start, start + Duration::from_millis(50), false));

    // Activity every 30 ms prevents settling until the 350 ms cap (normal).
    let active_320 = start + Duration::from_millis(320);
    assert!(!settle_complete(start, active_320, start + Duration::from_millis(349), false));
    assert!(settle_complete(start, active_320, start + Duration::from_millis(350), false));

    // Navigating stays waiting past 350 ms while active, settles at 3000 ms cap or after 50 ms quiet.
    assert!(!settle_complete(start, active_320, start + Duration::from_millis(350), true));
    assert!(settle_complete(start, active_320, start + Duration::from_millis(370), true));
    let active_2980 = start + Duration::from_millis(2980);
    assert!(!settle_complete(start, active_2980, start + Duration::from_millis(2999), true));
    assert!(settle_complete(start, active_2980, start + Duration::from_millis(3000), true));
}

#[test]
fn settle_ignores_endless_repaints_after_the_base_cap() {
    assert!(settle_activity(Duration::from_millis(100), false, true));
    assert!(!settle_activity(SETTLE_CAP, false, true), "a video or animation must not hold a click for 3 s");
    assert!(settle_activity(Duration::from_millis(2000), true, false), "a page that is still loading keeps settling");
}

#[test]
fn aim_missed_counts_as_failure() {
    assert!(crate::act::is_step_failure("aim_missed: expected button \"Save\""));
    assert!(!crate::act::is_step_failure("target_lost: button \"Save\" is gone"));
    let second = crate::act::failure_policy(
        crate::behavior::ControlMode::Drive,
        "click",
        "Save",
        VerifyOutcome::NoChange,
        2,
        false,
        false,
    );
    match second {
        crate::act::StepDecision::StopAndAsk { prompt } => assert!(prompt.contains("failed twice"), "{prompt}"),
        other => panic!("expected StopAndAsk, got {other:?}"),
    }
}

#[test]
fn expand_state_change_is_verified() {
    let step = click_step();
    let before = StepSignals {
        target_present: true,
        target_name: Some("More".into()),
        target_expanded: Some(false),
        ..Default::default()
    };
    let after = StepSignals {
        target_present: true,
        target_name: Some("More".into()),
        target_expanded: Some(true),
        ..Default::default()
    };
    assert!(uia_evidence(&step, &before, &after, "More", None).contains(&"expand_state_changed"));
    let outcome = verify_step(&step, Some("More"), &before, &after, None, None, |_, _, _, _, _| {
        panic!("judge.done must not run when expand state changed");
    });
    assert_eq!(outcome, VerifyOutcome::Changed);
}

#[test]
fn stray_geometry_is_ignored_on_non_geometric_and_wait_steps() {
    let parse = |value: serde_json::Value| -> Step { lift_point(serde_json::from_value(value).unwrap()) };
    // The exact failure pattern from act.jsonl: wait change with x, y, and stray w without h.
    let wait_change = parse(json!({"action": "wait", "amount": 5000, "state": "change", "w": 200, "x": 500, "y": 200}));
    assert!(validate(&wait_change).is_ok());
    assert_eq!((wait_change.x, wait_change.y, wait_change.w, wait_change.h), (Some(500.0), Some(200.0), None, None));

    // Actions ignoring geometry drop stray x/y/w/h instead of rejecting the batch.
    for step in [
        parse(json!({"action": "wait", "amount": 200, "x": 100, "w": 50})),
        parse(json!({"action": "key", "keys": ["esc"], "x": 500, "y": 400, "w": 100})),
        parse(json!({"action": "press", "keys": ["space"], "w": 200})),
        parse(json!({"action": "type", "text": "hello", "x": 100, "w": 200})),
    ] {
        assert!(validate(&step).is_ok(), "expected {:?} to validate", step.action);
    }

    // Track still strictly requires paired w and h.
    let bad_track = parse(json!({"action": "track", "x": 100, "y": 100, "w": 200, "then": "report"}));
    assert!(validate(&bad_track).unwrap_err().contains("w and h must be given together"));
}

#[test]
fn already_selected_item_click_is_success() {
    let step = click_step();
    let before = StepSignals {
        target_present: true,
        target_name: Some("Inbox".into()),
        target_selected: Some(true),
        ..Default::default()
    };
    let after = StepSignals {
        target_present: true,
        target_name: Some("Inbox".into()),
        target_selected: Some(true),
        ..Default::default()
    };
    assert!(is_already_selected_click(&step, &before, &after));
    assert!(uia_evidence(&step, &before, &after, "Inbox", None).contains(&"already_selected"));
    let outcome = verify_step(&step, Some("Inbox"), &before, &after, None, None, |_, _, _, _, _| {
        panic!("judge.done must not run for an already-selected click");
    });
    assert_eq!(outcome, VerifyOutcome::Changed);

    // A non-selected item with no change is still NoChange.
    let unselected_before = StepSignals { target_selected: Some(false), ..before.clone() };
    let unselected_after = StepSignals { target_selected: Some(false), ..after.clone() };
    assert!(!is_already_selected_click(&step, &unselected_before, &unselected_after));
    assert_eq!(verify_step(&step, Some("Inbox"), &unselected_before, &unselected_after, None, None, |_, _, _, _, _| false), VerifyOutcome::NoChange);
}

#[test]
fn tolerant_prefix_matching_requires_boundary_min_len_and_uniqueness() {
    let make = |id: usize, role: &'static str, name: &str| Element {
        id,
        role,
        name: name.into(),
        value: String::new(),
        rect: (10, 10, 110, 40),
        window: 1,
        window_title: String::new(),
        source: ItemSource::Uia,
        runtime_id: None,
        password: false,
        enabled: true,
        offscreen: false,
    };
    // Hover suffix appended to a tab name still matches uniquely in both directions.
    assert!(prefix_name_matches("Project Dashboard - Memory usage - 99.8 MB", "Project Dashboard"));
    assert!(prefix_name_matches("Project Dashboard", "Project Dashboard - Memory usage - 99.8 MB"));
    // Shorter than 8 chars or non-boundary does not match.
    assert!(!prefix_name_matches("Settings page", "Setting"));
    assert!(!prefix_name_matches("Dashboarding", "Dashboard"));
    assert!(!prefix_name_matches("Short", "Short - extra"));

    // Unique match succeeds; ambiguous prefix returns empty.
    let unique = vec![make(1, "tab", "Project Dashboard - Memory usage - 99.8 MB"), make(2, "tab", "Other Page")];
    assert_eq!(tolerant_prefix_match_indices(&unique, "Project Dashboard", Some("tab")), vec![0]);

    let ambiguous = vec![
        make(1, "tab", "Project Dashboard - One"),
        make(2, "tab", "Project Dashboard - Two"),
    ];
    assert!(tolerant_prefix_match_indices(&ambiguous, "Project Dashboard", Some("tab")).is_empty());

    // rematch_element re-acquires a tab whose label grew a suffix at the same rect.
    let stale = make(1, "tab", "Project Dashboard");
    assert_eq!(rematch_element(&stale, &unique).map(|e| e.name), Some("Project Dashboard - Memory usage - 99.8 MB".into()));
}

#[test]
fn pointer_crop_and_skip_rules_work_purely() {
    // Skip empty, document, and repeated batches.
    assert!(!should_refine_plain_click("", false));
    assert!(!should_refine_plain_click("document", false));
    assert!(!should_refine_plain_click("document \"Some Page\"", false));
    assert!(!should_refine_plain_click("button \"Save\"", true));
    assert!(should_refine_plain_click("button \"Save\"", false));

    // Crop clamps cleanly inside frame bounds.
    assert_eq!(pointer_crop_bounds(500, 400, 1920, 1080, 600), Some((200, 100, 800, 700)));
    assert_eq!(pointer_crop_bounds(50, 50, 1920, 1080, 600), Some((0, 0, 600, 600)));
    assert_eq!(pointer_crop_bounds(1900, 1060, 1920, 1080, 600), Some((1320, 480, 1920, 1080)));
    assert_eq!(pointer_crop_bounds(10, 10, 0, 1080, 600), None);

    // 0..=1000 crop coord maps back to physical desktop pixels inside the crop.
    let crop = (200, 100, 800, 700);
    assert_eq!(map_pointer_crop_point(crop, 500.0, 500.0, 0, 0), Some((500, 400)));
    assert_eq!(map_pointer_crop_point(crop, 0.0, 0.0, -1920, 0), Some((-1720, 100)));
    assert_eq!(map_pointer_crop_point(crop, 1000.0, 1000.0, 0, 0), Some((800, 700)));
    assert_eq!(map_pointer_crop_point(crop, 1001.0, 500.0, 0, 0), None);
    assert_eq!(map_pointer_crop_point(crop, -1.0, 500.0, 0, 0), None);
    assert_eq!(map_pointer_crop_point(crop, f64::NAN, 500.0, 0, 0), None);
}

#[test]
fn a_described_picture_is_clicked_only_when_both_looks_agree() {
    let frame = GroundFrame { width: 1200, height: 800, bgra: vec![90; 1200 * 800 * 4] };
    let window = (100, 50, 1300, 850);
    let look = |answers: [(f64, f64); 2]| {
        let answers = std::cell::RefCell::new(answers.into_iter());
        ground_by_pointer(&frame, window, &|_| Ok(answers.borrow_mut().next().unwrap()))
    };
    // The whole window puts it at 600,400; the close-up's middle is the same spot.
    assert_eq!(look([(500.0, 500.0), (500.0, 500.0)]), Ok((700, 450)));
    assert!(look([(500.0, 500.0), (600.0, 500.0)]).is_err(), "60 px apart means the model is guessing");
    assert!(ground_by_pointer(&frame, window, &|_| Err("no answer".into())).is_err());
}

#[test]
fn a_described_point_and_an_address_in_the_app_field_are_accepted() {
    let point: Step = serde_json::from_value(serde_json::json!({ "action": "click", "x": 500, "y": 500, "target": "tile grid" })).unwrap();
    assert!(validate(&point).is_ok());
    let open: Step = serde_json::from_value(serde_json::json!({ "action": "open", "app": "https://example.com/a" })).unwrap();
    assert!(validate(&open).is_ok());
    let path: Step = serde_json::from_value(serde_json::json!({ "action": "open", "app": "C:\\tool.exe" })).unwrap();
    assert!(validate(&path).is_err());
}

#[test]
fn move_without_a_place_for_a_window_rests_the_pointer() {
    let step = |value| serde_json::from_value::<Step>(value).unwrap();
    for points in [json!({ "action": "move", "x": 350, "y": 300 }), json!({ "action": "move", "id": 20, "name": "Player" })] {
        let points = step(points);
        assert!(points_only(&points) && validate(&points).is_ok());
        assert!(!action_ignores_geometry(&points), "its x,y must survive");
    }
    for moves_window in [json!({ "action": "move", "to_x": 350, "to_y": 300 }), json!({ "action": "move", "state": "top_left" })] {
        let moves_window = step(moves_window);
        assert!(!points_only(&moves_window) && validate(&moves_window).is_ok());
    }
    assert!(validate(&step(json!({ "action": "move" }))).is_err());
    assert!(validate(&step(json!({ "action": "move", "window": "Notes", "x": 1, "y": 1 }))).is_err());
}

#[test]
fn a_described_click_never_presses_another_control() {
    let refused = check_described_point("the panel icon at the left edge", "tab", "Weekly report").unwrap_err();
    assert!(refused.contains("aim_missed") && refused.contains("Weekly report"), "{refused}");
    assert!(check_described_point("the panel icon", "button", "Show panel").is_ok());
    assert!(check_described_point("the player", "document", "Weekly report").is_ok(), "a page is not a control");
    assert!(check_described_point("the panel icon", "button", "").is_ok(), "nothing to compare with");
    assert!(check_described_point("", "tab", "Weekly report").is_ok());
    assert!(check_described_point("the save button", "button", "सहेजें").is_ok(), "a name in other letters cannot be compared");
}
