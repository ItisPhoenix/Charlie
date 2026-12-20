//! AT-SPI2 accessibility tree reader over D-Bus.

use std::collections::{HashSet, VecDeque};

use atspi::proxy::accessible::ObjectRefExt;
use atspi::proxy::component::ComponentProxy;
use atspi::zbus::names::BusName;
use atspi::zbus::Connection;
use atspi::{AccessibilityConnection, CoordType, ObjectRefOwned, State};

use crate::platform::linux::block_on;
use crate::platform::linux_backend::{map_atspi_element, RawAtspiElement};
use crate::platform::traits::{Snapshot, SnapshotElement, SnapshotRequest, SnapshotTarget};

const MAX_NODES_PER_APP: usize = 600;
const MAX_ELEMENTS: usize = 150;
const MAX_DEPTH: usize = 12;

fn clip(text: &str, max: usize) -> String {
    let flat = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if flat.chars().count() <= max {
        flat
    } else {
        format!("{}…", flat.chars().take(max).collect::<String>())
    }
}

async fn component_rect(
    connection: &Connection,
    obj: &ObjectRefOwned,
) -> Option<(i32, i32, i32, i32)> {
    let name: BusName = obj.name()?.clone().into();
    let path = obj.path().clone();
    let component = ComponentProxy::builder(connection)
        .destination(name)
        .ok()?
        .path(path)
        .ok()?
        .build()
        .await
        .ok()?;
    let (x, y, width, height) = component.get_extents(CoordType::Screen).await.ok()?;
    if width <= 0 || height <= 0 {
        return None;
    }
    Some((x, y, x.saturating_add(width), y.saturating_add(height)))
}

async fn collect_app(
    connection: &Connection,
    app: ObjectRefOwned,
    window: isize,
) -> (String, Vec<SnapshotElement>, Option<String>) {
    let app_name = match app.as_accessible_proxy(connection).await {
        Ok(proxy) => proxy.name().await.unwrap_or_default(),
        Err(_) => String::new(),
    };
    let title = if app_name.trim().is_empty() {
        "Application".to_string()
    } else {
        app_name
    };
    let mut elements = Vec::new();
    let mut focused = None;
    let mut visited = HashSet::new();
    let mut queue = VecDeque::from([(app, 0usize)]);
    let mut visited_nodes = 0usize;
    while let Some((obj, depth)) = queue.pop_front() {
        if obj.is_null() || visited_nodes >= MAX_NODES_PER_APP || elements.len() >= MAX_ELEMENTS {
            continue;
        }
        let key = format!(
            "{}|{}",
            obj.name_as_str().unwrap_or_default(),
            obj.path_as_str()
        );
        if !visited.insert(key.clone()) {
            continue;
        }
        visited_nodes += 1;
        let proxy = match obj.as_accessible_proxy(connection).await {
            Ok(proxy) => proxy,
            Err(_) => continue,
        };
        let role_name = proxy.get_role_name().await.unwrap_or_default();
        let name = proxy.name().await.unwrap_or_default();
        let states = proxy.get_state().await.unwrap_or_default();
        let rect = component_rect(connection, &obj).await.unwrap_or((0, 0, 0, 0));
        let normalized_role = role_name.trim().to_ascii_lowercase().replace(['_', '-'], " ");
        let password = normalized_role == "password text";
        let enabled =
            states.contains(State::Enabled) || states.contains(State::Sensitive);
        let offscreen = !states.contains(State::Showing) || !states.contains(State::Visible);
        let raw = RawAtspiElement {
            role_name,
            name,
            value: String::new(),
            rect,
            window,
            window_title: title.clone(),
            runtime_id: Some(key),
            password,
            enabled,
            offscreen,
        };
        if let Some(element) = map_atspi_element(raw) {
            if focused.is_none()
                && states.contains(State::Focused)
                && (!element.name.trim().is_empty() || element.role == "edit")
            {
                focused = Some(format!("{}:{}", element.role, clip(&element.name, 80)));
            }
            elements.push(element);
        }
        if depth < MAX_DEPTH {
            if let Ok(children) = proxy.get_children().await {
                for child in children.into_iter().rev() {
                    if !child.is_null() {
                        queue.push_back((child, depth + 1));
                    }
                }
            }
        }
    }
    (title, elements, focused)
}

fn window_handle(target: SnapshotTarget) -> isize {
    match target {
        SnapshotTarget::Front => 0,
        SnapshotTarget::Window(window) => window,
    }
}

async fn snapshot_and_focus(
    request: SnapshotRequest,
) -> Result<(Snapshot, Option<String>), String> {
    let connection = AccessibilityConnection::new()
        .await
        .map_err(|error| format!("AT-SPI2 accessibility bus unavailable: {error}"))?;
    let root = connection
        .root_accessible_on_registry()
        .await
        .map_err(|error| format!("AT-SPI2 registry unavailable: {error}"))?;
    let apps = root
        .get_children()
        .await
        .map_err(|error| format!("AT-SPI2 application list failed: {error}"))?;
    let window = window_handle(request.target);
    let connection = connection.connection();
    let mut first: Option<(Snapshot, Option<String>)> = None;
    for app in apps {
        if app.is_null() {
            continue;
        }
        let (title, elements, focused) = collect_app(connection, app, window).await;
        let snapshot = Snapshot {
            window,
            process: title.clone(),
            title,
            elements,
        };
        if focused.is_some() {
            return Ok((snapshot, focused));
        }
        if first.is_none() && !snapshot.elements.is_empty() {
            first = Some((snapshot, None));
        }
    }
    first.ok_or_else(|| "no accessible application is open".to_string())
}

pub(crate) fn snapshot(request: SnapshotRequest) -> Result<Snapshot, String> {
    block_on(async move { snapshot_and_focus(request).await.map(|(snapshot, _)| snapshot) })
}

pub(crate) fn focused_descriptor() -> String {
    block_on(focused_and_snapshot()).unwrap_or_default()
}

async fn focused_and_snapshot() -> Result<String, String> {
    let (_, focused) = snapshot_and_focus(SnapshotRequest::front()).await?;
    Ok(focused.unwrap_or_default())
}
