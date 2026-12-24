//! Runtime-derived scope and learned skill matching: validated act steps stored as data, ranked into "Learned in <scope>:" context and saved after verified success.

use serde_json::Value;
use std::time::{SystemTime, UNIX_EPOCH};

use crate::memory::agent::SkillView;

fn now_ms() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |elapsed| elapsed.as_millis() as u64)
}

pub(crate) fn host_from_address(value: &str) -> Option<String> {
    let text = value.trim().trim_end_matches('…');
    if text.is_empty() || text.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return None;
    }
    let candidate = if text.contains("://") { text.to_string() } else { format!("https://{text}") };
    let url = reqwest::Url::parse(&candidate).ok()?;
    if !matches!(url.scheme(), "http" | "https") {
        return None;
    }
    let host = url.host_str()?.trim().trim_start_matches("www.").to_ascii_lowercase();
    if host.is_empty() || host.len() > 253 {
        return None;
    }
    if !host.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '.' | ':' | '[' | ']')) {
        return None;
    }
    if !host.contains('.') && host != "localhost" && !host.contains(':') {
        return None;
    }
    Some(host)
}

fn normalize_scope_token(value: &str, max_chars: usize) -> String {
    value
        .trim()
        .to_ascii_lowercase()
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | ':'))
        .take(max_chars)
        .collect()
}

/// Pure: scope is the runtime site host when the focused window exposes an address URL, otherwise the process name.
pub(crate) fn derive_scope(process: &str, title: &str, address: Option<&str>) -> String {
    if let Some(host) = address.and_then(host_from_address) {
        return host;
    }
    let process = process.trim().to_ascii_lowercase();
    let base = process.rsplit(['\\', '/']).next().unwrap_or(&process);
    let stem = base.strip_suffix(".exe").unwrap_or(base).trim();
    let scope = normalize_scope_token(stem, 64);
    if !scope.is_empty() {
        return scope;
    }
    if let Some(host) = host_from_address(title) {
        return host;
    }
    let slug: String = title
        .trim()
        .to_ascii_lowercase()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect::<String>()
        .split('-')
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join("-")
        .chars()
        .take(48)
        .collect();
    if slug.is_empty() {
        "unknown".into()
    } else {
        slug
    }
}

pub(crate) fn normalize_scope(scope: &str) -> String {
    let cleaned = normalize_scope_token(scope, 80);
    if cleaned.is_empty() {
        "unknown".into()
    } else {
        cleaned
    }
}

pub(crate) fn normalize_goal(goal: &str) -> String {
    let cleaned = goal
        .chars()
        .filter(|c| !c.is_control())
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .trim_matches(|c: char| c.is_ascii_punctuation())
        .to_ascii_lowercase();
    cleaned.chars().take(240).collect()
}

pub(crate) fn current_scope() -> String {
    normalize_scope(&crate::awareness::current_scope())
}

fn tokens(text: &str) -> Vec<String> {
    text.split(|c: char| !c.is_alphanumeric() && c != '_')
        .filter(|token| token.chars().count() >= 4)
        .map(str::to_string)
        .collect()
}

/// Pure: blended keyword and deterministic-embedding similarity between the requested and learned goal.
pub(crate) fn goal_similarity(requested: &str, stored: &str) -> f32 {
    let requested = normalize_goal(requested);
    let stored = normalize_goal(stored);
    if requested.is_empty() || stored.is_empty() {
        return 0.0;
    }
    if requested == stored {
        return 1.0;
    }
    let contained = stored.contains(&requested) || requested.contains(&stored);
    let requested_tokens = tokens(&requested);
    let stored_tokens = tokens(&stored);
    let overlap = if requested_tokens.is_empty() {
        0.0
    } else {
        requested_tokens
            .iter()
            .filter(|token| stored_tokens.iter().any(|other| other == *token))
            .count() as f32
            / requested_tokens.len() as f32
    };
    let semantic = crate::memory::cosine(&crate::memory::embed(&requested), &crate::memory::embed(&stored)).max(0.0);
    let contained_score: f32 = if contained { 0.85 } else { 0.0 };
    contained_score.max(overlap * 0.65 + semantic * 0.15).min(0.99)
}

/// A long task saves its whole verified step list as one skill; each step still passes the act Step validator.
const MAX_SKILL_STEPS: usize = 120;

pub(crate) fn validate_skill_steps(steps: &[Value]) -> Result<Vec<Value>, String> {
    if steps.is_empty() || steps.len() > MAX_SKILL_STEPS {
        return Err(format!("A skill needs 1 to {MAX_SKILL_STEPS} steps."));
    }
    let mut validated = Vec::with_capacity(steps.len());
    for step in steps {
        let one = crate::act::validate_step_values(std::slice::from_ref(step))?;
        validated.extend(one);
    }
    Ok(validated)
}

pub(crate) fn valid_skill_steps(steps: &[Value]) -> Option<Vec<Value>> {
    validate_skill_steps(steps).ok()
}

fn skill_is_sensitive(skill: &SkillView) -> bool {
    if crate::memory::looks_sensitive(&skill.goal) || crate::memory::looks_sensitive(&skill.notes) {
        return true;
    }
    skill.steps.iter().any(|step| serde_json::to_string(step).is_ok_and(|text| crate::memory::looks_sensitive(&text)))
}

pub(crate) fn rank_skills(scope: &str, goal: Option<&str>, skills: Vec<SkillView>, limit: usize) -> Vec<SkillView> {
    let scope = normalize_scope(scope);
    let limit = limit.max(1);
    let query = goal.map(normalize_goal).unwrap_or_default();
    let mut scored: Vec<(f32, SkillView)> = skills
        .into_iter()
        .filter(|skill| normalize_scope(&skill.scope) == scope && !skill.stale && skill.successes > 0 && !skill.steps.is_empty() && skill.steps.iter().all(|step| reusable_step(step).as_ref() == Some(step)) && !skill_is_sensitive(skill))
        .filter_map(|skill| {
            let steps = valid_skill_steps(&skill.steps)?;
            if steps.is_empty() {
                return None;
            }
            Some((skill, steps))
        })
        .map(|(skill, _)| {
            let score = if query.is_empty() { 0.5 } else { goal_similarity(&query, &skill.goal) };
            (score, skill)
        })
        .filter(|(score, _)| query.is_empty() || *score >= 0.25)
        .collect();
    scored.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap_or(std::cmp::Ordering::Equal).then_with(|| b.1.updated_ms.cmp(&a.1.updated_ms)).then_with(|| b.1.id.cmp(&a.1.id)));
    scored.truncate(limit);
    scored.into_iter().map(|(_, skill)| skill).collect()
}

fn compact_lesson(notes: &str) -> String {
    let joined = notes.lines().map(str::trim).filter(|line| !line.is_empty()).collect::<Vec<_>>().join("; ");
    joined.chars().take(160).collect()
}

/// Pure: render top matched skills as validated step JSON in the "Learned in <scope>:" context lines.
pub(crate) fn render_skills(scope: &str, skills: &[SkillView]) -> String {
    skills
        .iter()
        .filter_map(|skill| {
            if skill_is_sensitive(skill) {
                return None;
            }
            let steps = valid_skill_steps(&skill.steps)?;
            if steps.is_empty() {
                return None;
            }
            let json = serde_json::to_string(&steps).ok()?;
            let steps_text = if json.chars().count() <= 1500 {
                json
            } else {
                steps.iter().filter_map(|step| crate::act::describe_step_value(step)).collect::<Vec<_>>().join("; ")
            };
            let lesson = compact_lesson(&skill.notes);
            let suffix = if lesson.is_empty() { String::new() } else { format!(" (lesson: {lesson})") };
            Some(format!("Learned in {}: {} -> {}{}", normalize_scope(scope), normalize_goal(&skill.goal), steps_text, suffix))
        })
        .collect::<Vec<_>>()
        .join("\n")
}

const MAX_FAILED_WAYS: usize = 2;

/// Pure: a stop by the user says nothing about the steps.
fn stopped_by_user(report: &str) -> bool {
    report.contains("you moved the mouse") || report.contains("Not done: stopped") || report.contains(crate::act::NO_YES)
}

/// Pure: tries at the same task that never worked, newest first, so they are not made again.
fn failed_ways(scope: &str, goal: &str, skills: &[SkillView]) -> String {
    let (scope, goal) = (normalize_scope(scope), normalize_goal(goal));
    let mut failed: Vec<&SkillView> = skills
        .iter()
        .filter(|skill| skill.successes == 0 && normalize_scope(&skill.scope) == scope && !stopped_by_user(&skill.notes) && !skill_is_sensitive(skill))
        .filter(|skill| goal_similarity(&goal, &skill.goal) >= 0.5)
        .collect();
    failed.sort_by_key(|skill| std::cmp::Reverse(skill.updated_ms));
    failed
        .iter()
        .take(MAX_FAILED_WAYS)
        .map(|skill| {
            let steps: Vec<String> = skill.steps.iter().filter_map(crate::act::describe_step_value).collect();
            let steps = if steps.is_empty() { String::new() } else { format!(" -> {}", steps.join("; ")) };
            format!("Did not work in {scope}, so take another way: {}{steps} ({})", normalize_goal(&skill.goal), compact_lesson(&skill.notes))
        })
        .collect::<Vec<_>>()
        .join("\n")
}

pub(crate) fn skills_context(scope: &str, goal: Option<&str>) -> String {
    let scope = normalize_scope(scope);
    let Ok(skills) = crate::memory::agent::skills_list(Some(&scope)) else { return String::new() };
    let failed = goal.map(|goal| failed_ways(&scope, goal, &skills)).unwrap_or_default();
    let ranked = rank_skills(&scope, goal, skills, 3);
    [render_skills(&scope, &ranked), failed].into_iter().filter(|part| !part.is_empty()).collect::<Vec<_>>().join("\n")
}

pub(crate) fn skills_for_current(goal: Option<&str>) -> String {
    let scope = current_scope();
    skills_context(&scope, goal)
}

/// Pure: a step as it can be done again another day. List numbers change with every reading of the screen, and a bare point
/// means nothing on another page, so a step needs a name to stay.
fn reusable_step(step: &Value) -> Option<Value> {
    let mut step = step.clone();
    let fields = step.as_object_mut()?;
    let points = ["id", "x", "y", "at"].iter().any(|key| fields.contains_key(*key));
    let named = fields.get("name").and_then(Value::as_str).is_some_and(|text| !text.trim().is_empty());
    if points && !named {
        return None;
    }
    for key in ["id", "x", "y", "at"] {
        fields.remove(key);
    }
    Some(step)
}

fn effective_steps(steps: &[Value]) -> Result<Option<Vec<Value>>, String> {
    let kept: Vec<Value> = steps
        .iter()
        .filter(|step| !matches!(step.get("action").and_then(Value::as_str), Some("look" | "photo" | "learn" | "assist" | "system")))
        .map(reusable_step)
        .collect::<Option<_>>()
        .unwrap_or_default();
    if kept.is_empty() {
        return Ok(None);
    }
    let validated = validate_skill_steps(&kept)?;
    Ok(Some(validated))
}

/// Records success/failure of one act plan for the current scope and goal; only verified Changed plans become skills.
pub(crate) fn record_act_result(scope: &str, goal: &str, steps: &[Value], outcome: Option<crate::act::VerifyOutcome>, failed: bool, report: &str) {
    record_act_result_with(scope, goal, steps, outcome, failed, report, |scope, goal, steps_json| {
        crate::memory::agent::skill_record_success(scope, goal, steps_json, now_ms()).is_ok()
    });
}

/// Same as `record_act_result` with an injectable success save, so tests can verify saving and recall in memory.
pub(crate) fn record_act_result_with(
    scope: &str,
    goal: &str,
    steps: &[Value],
    outcome: Option<crate::act::VerifyOutcome>,
    failed: bool,
    report: &str,
    save: impl FnOnce(&str, &str, &str) -> bool,
) {
    let goal = normalize_goal(goal);
    if goal.is_empty() || crate::memory::looks_sensitive(&goal) {
        return;
    }
    let scope = normalize_scope(scope);
    if !failed && outcome == Some(crate::act::VerifyOutcome::Changed) {
        let Ok(Some(valid)) = effective_steps(steps) else { return };
        let Ok(json) = serde_json::to_string(&valid) else { return };
        if crate::memory::looks_sensitive(&json) {
            return;
        }
        if save(&scope, &goal, &json) {
            if let Some(app) = crate::app_handle() {
                crate::capabilities::changed(app);
            }
        }
        return;
    }
    if failed && !stopped_by_user(report) {
        let lesson = lesson_for(outcome, report);
        if crate::memory::looks_sensitive(&lesson) {
            return;
        }
        let attempted = effective_steps(steps)
            .ok()
            .flatten()
            .and_then(|valid| serde_json::to_string(&valid).ok())
            .filter(|json| !crate::memory::looks_sensitive(json))
            // Steps that cannot be done again, such as clicks on a bare point, still leave why they failed.
            .or_else(|| Some("[]".into()));
        let _ = crate::memory::agent::skill_record_failure(&scope, &goal, attempted.as_deref(), &lesson, now_ms());
    }
}

pub(crate) fn failure_line(report: &str) -> &str {
    report
        .lines()
        .find(|line| line.starts_with("Step ") && line.contains("failed"))
        .or_else(|| report.lines().find(|line| !line.trim().is_empty()))
        .unwrap_or("the step did not verify")
        .trim()
}

fn lesson_for(outcome: Option<crate::act::VerifyOutcome>, report: &str) -> String {
    let undone = report.contains("Pressed Ctrl+Z");
    match outcome {
        Some(crate::act::VerifyOutcome::ChangedElsewhere) => {
            if undone {
                "changed_elsewhere: wrong change verified; pressed Ctrl+Z to undo. Verify the target before retrying.".into()
            } else {
                "changed_elsewhere: wrong thing changed instead of the target; verify before retrying.".into()
            }
        }
        _ => failure_line(report).chars().take(200).collect(),
    }
}

pub(crate) fn assist_skills() -> String {
    let scope = current_scope();
    let Ok(skills) = crate::memory::agent::skills_list(Some(&scope)) else {
        return "Could not read learned skills.".into();
    };
    if skills.is_empty() {
        return format!("No learned skills in {scope} yet.");
    }
    let visible: Vec<&SkillView> = skills.iter().filter(|skill| !skill_is_sensitive(skill)).collect();
    if visible.is_empty() {
        return format!("No learned skills in {scope} yet.");
    }
    visible
        .into_iter()
        .map(|skill| {
            let status = if skill.stale { "stale" } else { "active" };
            let notes = compact_lesson(&skill.notes);
            let suffix = if notes.is_empty() { String::new() } else { format!("; lesson: {notes}") };
            format!(
                "#{} [{}] {} -> {} ok / {} failed, v{}{}",
                skill.id, status, skill.goal, skill.successes, skill.failures, skill.version, suffix
            )
        })
        .collect::<Vec<_>>()
        .join("\n")
}

pub(crate) fn assist_forget_skill(id: &str) -> String {
    let Ok(id) = id.trim().trim_start_matches('#').parse::<i64>() else {
        return "forget_skill needs a numeric skill id.".into();
    };
    match crate::memory::agent::skill_delete(id) {
        Ok(true) => format!("Forgot learned skill #{id}."),
        Ok(false) => format!("No learned skill #{id}."),
        Err(error) => error,
    }
}

#[tauri::command]
pub fn skills_list(scope: Option<String>) -> Result<Vec<SkillView>, String> {
    crate::memory::agent::skills_list(scope.as_deref())
}

#[tauri::command]
pub fn skills_update(id: i64, goal: Option<String>, steps: Option<Value>, notes: Option<String>) -> Result<SkillView, String> {
    if goal.as_deref().is_some_and(crate::memory::looks_sensitive) || notes.as_deref().is_some_and(crate::memory::looks_sensitive) {
        return Err("Skill not stored: it appears to contain sensitive material.".into());
    }
    let normalized_goal = match goal {
        Some(goal) => {
            let normalized = normalize_goal(&goal);
            if normalized.is_empty() {
                return Err("A skill needs a goal of 1 to 240 characters.".into());
            }
            Some(normalized)
        }
        None => None,
    };
    let steps_json = match steps {
        Some(value) => {
            let array = value.as_array().ok_or("Skill steps must be a JSON array of act steps.")?;
            let validated = validate_skill_steps(array)?;
            let json = serde_json::to_string(&validated).map_err(|error| error.to_string())?;
            if crate::memory::looks_sensitive(&json) {
                return Err("Skill not stored: it appears to contain sensitive material.".into());
            }
            Some(json)
        }
        None => None,
    };
    crate::memory::agent::skill_update(id, normalized_goal.as_deref(), steps_json.as_deref(), notes.as_deref(), now_ms())
}

#[tauri::command]
pub fn skills_delete(id: i64) -> Result<Vec<SkillView>, String> {
    crate::memory::agent::skill_delete(id)?;
    crate::memory::agent::skills_list(None)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn skill(id: i64, scope: &str, goal: &str, updated_ms: u64) -> SkillView {
        SkillView {
            id,
            scope: scope.into(),
            goal: goal.into(),
            steps: vec![json!({"action": "click", "name": "Save"})],
            notes: String::new(),
            successes: 1,
            failures: 0,
            updated_ms,
            version: 1,
            stale: false,
        }
    }

    #[test]
    fn scope_comes_from_runtime_process_or_url_host_without_name_lists() {
        assert_eq!(derive_scope("anything-app.exe", "Some Window", None), "anything-app");
        assert_eq!(derive_scope("C:\\Tools\\Odd Name.EXE", "Window", None), "oddname");
        assert_eq!(derive_scope("whatever.exe", "Title", Some("https://www.Example.org/docs?x=1")), "example.org");
        assert_eq!(derive_scope("whatever.exe", "Title", Some("sub.example.net/path")), "sub.example.net");
        assert_eq!(derive_scope("", "https://docs.example.test/guide", None), "docs.example.test");
        assert_eq!(derive_scope("terminal.exe", "Title", Some("two words only")), "terminal");
        assert_eq!(derive_scope("", "", None), "unknown");
        assert_eq!(host_from_address("https://[::1]:8080/"), Some("[::1]".into()));
    }

    #[test]
    fn matching_ranks_scope_exact_goal_best_and_hides_stale_or_other_scope() {
        let skills = vec![
            skill(1, "board.test", "draw a circle", 100),
            skill(2, "board.test", "erase the whole whiteboard", 90),
            SkillView { id: 3, scope: "board.test".into(), goal: "erase stale".into(), stale: true, ..skill(3, "board.test", "erase stale", 80) },
            skill(4, "other.test", "erase the whole whiteboard", 70),
            skill(5, "board.test", "save the file", 60),
        ];
        let ranked = rank_skills("board.test", Some("erase the whiteboard"), skills, 3);
        assert_eq!(ranked.len(), 1, "stale, other scope and unrelated goals filtered: {ranked:?}");
        assert_eq!(ranked[0].id, 2, "goal similarity prefers the closest tokens: {ranked:?}");
        let ranked_empty = rank_skills("board.test", None, vec![skill(1, "board.test", "one", 100), skill(2, "board.test", "two", 200)], 3);
        assert_eq!(ranked_empty[0].id, 2, "recent active skills fill startup context");
        let rendered = render_skills("board.test", &[skill(2, "board.test", "erase the whole whiteboard", 90)]);
        assert!(rendered.starts_with("Learned in board.test: erase the whole whiteboard -> "), "{rendered}");
        assert!(rendered.contains("\"action\":\"click\""), "{rendered}");
    }

    #[test]
    fn a_how_to_keeps_names_and_drops_list_numbers_and_one_made_of_bare_points_is_not_kept() {
        let kept = effective_steps(&[json!({ "action": "click", "id": 19, "name": "Search" }), json!({ "action": "key", "keys": ["enter"] })]).unwrap().unwrap();
        assert_eq!((kept.len(), &kept[0]["name"], kept[0].get("id")), (2, &json!("Search"), None));
        assert_eq!(effective_steps(&[json!({ "action": "key", "keys": ["enter"] }), json!({ "action": "click", "x": 250, "y": 300, "target": "thumbnail" })]).unwrap(), None);
        let mut old = skill(1, "site.test", "click on the live stream", 10);
        old.steps = vec![json!({ "action": "click", "id": 19, "name": "(656) YouTube" })];
        assert!(rank_skills("site.test", Some("click on the live stream"), vec![old], 3).is_empty(), "one saved with a list number is not offered");
    }

    #[test]
    fn invalid_steps_are_never_rendered_as_a_learned_skill() {
        let mut bad = skill(1, "x.test", "do it", 1);
        bad.steps = vec![json!({"action": "click", "x": 10, "y": "not a number"})];
        assert!(render_skills("x.test", &[bad.clone()]).is_empty());
        assert!(rank_skills("x.test", Some("do it"), vec![bad], 3).is_empty());
        assert_eq!(goal_similarity("Open the menu", "open the menu."), 1.0);
        assert!(goal_similarity("erase board", "draw circle") < 0.18);
    }

    #[test]
    fn sensitive_skills_are_never_rendered_into_prompts() {
        let mut secret = skill(1, "x.test", "save it", 1);
        secret.steps = vec![json!({"action": "type", "text": "my password is hunter2"})];
        assert!(render_skills("x.test", std::slice::from_ref(&secret)).is_empty());
        assert!(rank_skills("x.test", Some("save it"), vec![secret], 3).is_empty());
    }

    #[test]
    fn what_did_not_work_is_told_before_the_same_task() {
        let mut failed = skill(1, "board.test", "open the side panel", 100);
        failed.successes = 0;
        failed.failures = 3;
        failed.stale = true;
        failed.notes = "aim_missed: a tab is there".into();
        let told = failed_ways("board.test", "open the side panel again", &[failed.clone()]);
        assert!(told.contains("open the side panel") && told.contains("aim_missed"), "{told}");
        assert!(failed_ways("board.test", "play the next song", &[failed.clone()]).is_empty(), "another task");
        assert!(failed_ways("other.test", "open the side panel", &[failed.clone()]).is_empty(), "another place");
        let mut worked = failed.clone();
        worked.successes = 1;
        assert!(failed_ways("board.test", "open the side panel", &[worked]).is_empty(), "a way that worked is offered as a skill");
        failed.steps = Vec::new();
        assert!(failed_ways("board.test", "JOB\nGoal: open the side panel\n1. open the side panel", &[failed.clone()]).contains("aim_missed"), "a job asks for it in its own form");
        failed.notes = "Not done: you moved the mouse, so Charlie stopped.".into();
        assert!(failed_ways("board.test", "open the side panel", &[failed]).is_empty(), "a stop by the user is no mistake");
    }
}
