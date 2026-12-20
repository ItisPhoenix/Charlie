//! Linux screen capture: xdg desktop ScreenCast portal over PipeWire on
//! Wayland, and an X11 GetImage fallback.

use std::os::fd::OwnedFd;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, Once};
use std::time::{Duration, Instant};

use ashpd::desktop::screencast::{
    CursorMode, OpenPipeWireRemoteOptions, Screencast, SelectSourcesOptions, SourceType,
    StartCastOptions,
};
use ashpd::desktop::{PersistMode, Session};
use pipewire as pw;
use pw::spa::param::video::{VideoFormat, VideoInfoRaw};
use x11rb::connection::Connection as _;
use x11rb::protocol::xproto::{ConnectionExt as _, ImageFormat, Window};
use x11rb::rust_connection::RustConnection;

use crate::platform::capture_dxgi::CapturedFrame;
use crate::platform::linux::block_on;
use crate::platform::screen_capture::{
    draw_desktop_grid, downscale_bgra, frame_retry_dims, png_encode, store_recent_frame,
    with_overlay_protected, CapturedPhoto,
};
use crate::platform::traits::MonitorRect;

const MAX_WIDTH: u32 = 8192;
const MAX_HEIGHT: u32 = 8192;
const MAX_PHOTO_PNG_BYTES: usize = 2 * 1024 * 1024;
const FRAME_MAX_WIDTH: u32 = 1280;
const FRAME_MAX_HEIGHT: u32 = 720;
const FRAME_MAX_PNG_BYTES: usize = 384 * 1024;

static PW_INIT: Once = Once::new();

fn init_pipewire() {
    PW_INIT.call_once(pw::init);
}

fn x11_screen() -> Result<(RustConnection, Window, u16, u16, u8), String> {
    let (connection, screen_index) = x11rb::connect(None)
        .map_err(|error| format!("X11 display unavailable: {error}"))?;
    let (root, width, height, depth) = {
        let setup = connection.setup();
        let screen = setup
            .roots
            .get(screen_index)
            .ok_or_else(|| "X11 screen unavailable".to_string())?;
        (
            screen.root,
            screen.width_in_pixels,
            screen.height_in_pixels,
            screen.root_depth,
        )
    };
    Ok((connection, root, width, height, depth))
}

pub(crate) fn virtual_screen_rect() -> (i32, i32, i32, i32) {
    match x11_screen() {
        Ok((_, _, width, height, _)) => (0, 0, i32::from(width), i32::from(height)),
        Err(_) => (0, 0, 0, 0),
    }
}

fn x11_capture_region(region: MonitorRect) -> Result<CapturedFrame, String> {
    let (x, y, width, height) = region;
    if width == 0 || height == 0 || width > MAX_WIDTH || height > MAX_HEIGHT {
        return Err("screen region has no visible area".into());
    }
    let width_u16 = u16::try_from(width).map_err(|_| "screen region is too wide".to_string())?;
    let height_u16 = u16::try_from(height).map_err(|_| "screen region is too tall".to_string())?;
    let x_i16 = i16::try_from(x).map_err(|_| "screen region is outside the display".to_string())?;
    let y_i16 = i16::try_from(y).map_err(|_| "screen region is outside the display".to_string())?;
    let (connection, root, _, _, root_depth) = x11_screen()?;
    let setup = connection.setup();
    let bits_per_pixel = setup
        .pixmap_formats
        .iter()
        .find(|format| format.depth == root_depth)
        .map(|format| format.bits_per_pixel)
        .ok_or_else(|| "X11 screen pixel format is unavailable".to_string())?;
    if bits_per_pixel != 32 {
        return Err(format!(
            "X11 screen pixel format is {bits_per_pixel}-bit; only 32-bit BGRX capture is supported"
        ));
    }
    let reply = connection
        .get_image(
            ImageFormat::Z_PIXMAP,
            root,
            x_i16,
            y_i16,
            width_u16,
            height_u16,
            u32::MAX,
        )
        .map_err(|error| format!("X11 screen capture failed: {error}"))?
        .reply()
        .map_err(|error| format!("X11 screen capture failed: {error}"))?;
    let row_bytes = (width as usize) * 4;
    let expected = row_bytes
        .checked_mul(height as usize)
        .ok_or_else(|| "screen region is too large".to_string())?;
    if reply.data.len() < expected {
        return Err("X11 screen capture returned a short image".into());
    }
    let mut bgra = vec![0u8; expected];
    for row in 0..height as usize {
        let source = row * row_bytes;
        let destination = row * row_bytes;
        bgra[destination..destination + row_bytes]
            .copy_from_slice(&reply.data[source..source + row_bytes]);
        for pixel in bgra[destination..destination + row_bytes].chunks_exact_mut(4) {
            pixel[3] = 255;
        }
    }
    Ok(CapturedFrame {
        bgra,
        width,
        height,
        monitor: region,
    })
}

struct PortalCapture {
    proxy: Screencast,
    session: Session<Screencast>,
    node_id: u32,
    size: (u32, u32),
    position: (i32, i32),
    remote: OwnedFd,
}

async fn open_portal() -> Result<PortalCapture, String> {
    let proxy = Screencast::new()
        .await
        .map_err(|error| format!("ScreenCast portal unavailable: {error}"))?;
    let session = proxy
        .create_session(Default::default())
        .await
        .map_err(|error| format!("ScreenCast session failed: {error}"))?;
    let select = proxy
        .select_sources(
            &session,
            SelectSourcesOptions::default()
                .set_sources(SourceType::MONITOR)
                .set_multiple(false)
                .set_cursor_mode(CursorMode::EMBEDDED)
                .set_persist_mode(PersistMode::DoNot),
        )
        .await
        .map_err(|error| format!("ScreenCast source selection failed: {error}"))?;
    select
        .response()
        .map_err(|error| format!("ScreenCast source selection refused: {error}"))?;
    let request = proxy
        .start(&session, None, StartCastOptions::default())
        .await
        .map_err(|error| format!("ScreenCast start failed: {error}"))?;
    let streams = request
        .response()
        .map_err(|error| format!("ScreenCast start refused: {error}"))?;
    let stream = streams
        .streams()
        .first()
        .ok_or_else(|| "ScreenCast portal returned no stream".to_string())?;
    let (stream_width, stream_height) = stream
        .size()
        .map(|(width, height)| (width.max(1) as u32, height.max(1) as u32))
        .unwrap_or((0, 0));
    let position = stream.position().unwrap_or((0, 0));
    let remote = proxy
        .open_pipe_wire_remote(&session, OpenPipeWireRemoteOptions::default())
        .await
        .map_err(|error| format!("ScreenCast PipeWire remote failed: {error}"))?;
    Ok(PortalCapture {
        proxy,
        session,
        node_id: stream.pipe_wire_node_id(),
        size: (stream_width, stream_height),
        position,
        remote,
    })
}

struct FrameCollector {
    format: VideoInfoRaw,
    shared: Arc<Mutex<Option<CapturedFrame>>>,
    done: Arc<AtomicBool>,
    region: Option<MonitorRect>,
}

fn convert_pipewire_frame(
    format: VideoFormat,
    width: u32,
    height: u32,
    stride: i32,
    bytes: &[u8],
    region: Option<MonitorRect>,
) -> Option<CapturedFrame> {
    if width == 0 || height == 0 || width > MAX_WIDTH || height > MAX_HEIGHT {
        return None;
    }
    let bgrx = format == VideoFormat::BGRx || format == VideoFormat::BGRA;
    let rgbx = format == VideoFormat::RGBx || format == VideoFormat::RGBA;
    if !bgrx && !rgbx {
        return None;
    }
    let row_bytes = (width as usize).checked_mul(4)?;
    let source_stride = if stride <= 0 {
        row_bytes
    } else {
        usize::try_from(stride).ok()?
    };
    if source_stride < row_bytes {
        return None;
    }
    let expected = source_stride.checked_mul(height as usize)?;
    if bytes.len() < expected {
        return None;
    }
    let mut bgra = vec![0u8; row_bytes * height as usize];
    for row in 0..height as usize {
        let source = row * source_stride;
        let destination = row * row_bytes;
        bgra[destination..destination + row_bytes]
            .copy_from_slice(&bytes[source..source + row_bytes]);
        for pixel in bgra[destination..destination + row_bytes].chunks_exact_mut(4) {
            if rgbx {
                pixel.swap(0, 2);
            }
            pixel[3] = 255;
        }
    }
    let monitor = region.unwrap_or((0, 0, width, height));
    Some(CapturedFrame {
        bgra,
        width,
        height,
        monitor,
    })
}

fn read_pipewire_frame(
    portal: PortalCapture,
    region: Option<MonitorRect>,
) -> Result<CapturedFrame, String> {
    init_pipewire();
    let mainloop = pw::main_loop::MainLoopRc::new(None)
        .map_err(|error| format!("PipeWire main loop failed: {error}"))?;
    let context = pw::context::ContextRc::new(&mainloop, None)
        .map_err(|error| format!("PipeWire context failed: {error}"))?;
    let core = context
        .connect_fd_rc(portal.remote, None)
        .map_err(|error| format!("PipeWire remote connection failed: {error}"))?;
    let stream = pw::stream::StreamBox::new(
        &core,
        "charlie-capture",
        pw::properties::properties! {
            *pw::keys::MEDIA_TYPE => "Video",
            *pw::keys::MEDIA_CATEGORY => "Capture",
            *pw::keys::MEDIA_ROLE => "Screen",
        },
    )
    .map_err(|error| format!("PipeWire stream failed: {error}"))?;
    let shared = Arc::new(Mutex::new(None));
    let done = Arc::new(AtomicBool::new(false));
    let listener = stream
        .add_local_listener_with_user_data(FrameCollector {
            format: VideoInfoRaw::default(),
            shared: shared.clone(),
            done: done.clone(),
            region,
        })
        .param_changed(|_, collector, id, param| {
            let Some(param) = param else { return };
            if id != pw::spa::param::ParamType::Format.as_raw() {
                return;
            }
            let (media_type, media_subtype) =
                match pw::spa::param::format_utils::parse_format(param) {
                    Ok(value) => value,
                    Err(_) => return,
                };
            if media_type != pw::spa::param::format::MediaType::Video
                || media_subtype != pw::spa::param::format::MediaSubtype::Raw
            {
                return;
            }
            let _ = collector.format.parse(param);
        })
        .process(|stream, collector| {
            let Some(mut buffer) = stream.dequeue_buffer() else {
                return;
            };
            let datas = buffer.datas_mut();
            let Some(data) = datas.first_mut() else {
                return;
            };
            let (offset, size, stride) = {
                let chunk = data.chunk();
                (chunk.offset() as usize, chunk.size() as usize, chunk.stride())
            };
            let width = collector.format.size().width;
            let height = collector.format.size().height;
            let format = collector.format.format();
            let Some(pixels) = data.data() else {
                return;
            };
            let end = offset.saturating_add(size).min(pixels.len());
            let Some(slice) = pixels.get(offset..end) else {
                return;
            };
            if let Some(frame) = convert_pipewire_frame(
                format,
                width,
                height,
                stride,
                slice,
                collector.region,
            ) {
                if let Ok(mut slot) = collector.shared.lock() {
                    *slot = Some(frame);
                    collector.done.store(true, Ordering::Release);
                }
            }
        })
        .register()
        .map_err(|error| format!("PipeWire listener failed: {error}"))?;
    let format_object = pw::spa::pod::object!(
        pw::spa::utils::SpaTypes::ObjectParamFormat,
        pw::spa::param::ParamType::EnumFormat,
        pw::spa::pod::property!(
            pw::spa::param::format::FormatProperties::MediaType,
            Id,
            pw::spa::param::format::MediaType::Video
        ),
        pw::spa::pod::property!(
            pw::spa::param::format::FormatProperties::MediaSubtype,
            Id,
            pw::spa::param::format::MediaSubtype::Raw
        ),
        pw::spa::pod::property!(
            pw::spa::param::format::FormatProperties::VideoFormat,
            Choice,
            Enum,
            Id,
            pw::spa::param::video::VideoFormat::BGRx,
            pw::spa::param::video::VideoFormat::BGRx,
            pw::spa::param::video::VideoFormat::BGRA,
            pw::spa::param::video::VideoFormat::RGBx,
            pw::spa::param::video::VideoFormat::RGBA,
        ),
    );
    let values = pw::spa::pod::serialize::PodSerializer::serialize(
        std::io::Cursor::new(Vec::new()),
        &pw::spa::pod::Value::Object(format_object),
    )
    .map_err(|error| format!("PipeWire format serialization failed: {error}"))?
    .0
    .into_inner();
    let Some(pod) = pw::spa::pod::Pod::from_bytes(&values) else {
        return Err("PipeWire format parameter is invalid".into());
    };
    let mut params = [pod];
    stream
        .connect(
            pw::spa::utils::Direction::Input,
            Some(portal.node_id),
            pw::stream::StreamFlags::AUTOCONNECT | pw::stream::StreamFlags::MAP_BUFFERS,
            &mut params,
        )
        .map_err(|error| format!("PipeWire stream connection failed: {error}"))?;
    let deadline = Instant::now() + Duration::from_secs(4);
    while !done.load(Ordering::Acquire) && Instant::now() < deadline {
        let remaining = deadline.saturating_duration_since(Instant::now());
        let _ = mainloop
            .loop_()
            .iterate(pw::loop_::Timeout::Finite(remaining.min(Duration::from_millis(50))));
    }
    drop(listener);
    drop(portal.proxy);
    drop(portal.session);
    let frame = shared
        .lock()
        .ok()
        .and_then(|mut slot| slot.take())
        .ok_or_else(|| {
            if portal.size.0 > 0 && portal.size.1 > 0 {
                format!(
                    "PipeWire screen capture produced no frame (stream {}x{} at {}, {})",
                    portal.size.0, portal.size.1, portal.position.0, portal.position.1
                )
            } else {
                "PipeWire screen capture produced no frame".to_string()
            }
        })?;
    if frame.monitor.2 == 0 || frame.monitor.3 == 0 {
        let size = portal.size;
        return Ok(CapturedFrame {
            monitor: (portal.position.0, portal.position.1, size.0, size.1),
            ..frame
        });
    }
    Ok(frame)
}

fn wayland_capture_frame(region: Option<MonitorRect>) -> Result<CapturedFrame, String> {
    let portal = block_on(open_portal())?;
    let fallback_region = region.or_else(|| {
        if portal.size.0 > 0 && portal.size.1 > 0 {
            Some((
                portal.position.0,
                portal.position.1,
                portal.size.0,
                portal.size.1,
            ))
        } else {
            None
        }
    });
    read_pipewire_frame(portal, fallback_region)
}

fn resolve_region(monitor: Option<MonitorRect>) -> Result<MonitorRect, String> {
    if let Some(region) = monitor {
        if region.2 > 0 && region.3 > 0 {
            return Ok(region);
        }
    }
    if let Some(region) = crate::platform::monitors::active_monitor_rect() {
        return Ok(region);
    }
    let (x, y, width, height) = virtual_screen_rect();
    if width > 0 && height > 0 {
        return Ok((x, y, width as u32, height as u32));
    }
    Err("no monitor to capture".into())
}

pub(crate) fn capture_monitor_bgra(monitor: &Option<MonitorRect>) -> Result<CapturedFrame, String> {
    if crate::platform::linux::is_wayland() {
        return wayland_capture_frame(*monitor);
    }
    let region = resolve_region(*monitor)?;
    x11_capture_region(region)
}

fn png_photo(frame: &CapturedFrame) -> Result<(Vec<u8>, u32, u32), String> {
    let (width, height, rgba) = downscale_bgra(frame.width, frame.height, &frame.bgra);
    if width == 0 || height == 0 {
        return Err("screen frame has no pixels".into());
    }
    Ok((png_encode(&rgba, width, height), width, height))
}

pub(crate) fn capture_question(
    monitor: MonitorRect,
) -> Result<(Vec<u8>, &'static str, Option<CapturedFrame>), String> {
    with_overlay_protected(|| {
        let frame = capture_monitor_bgra(&Some(monitor))?;
        let mut dims = (FRAME_MAX_WIDTH, FRAME_MAX_HEIGHT);
        loop {
            let (width, height, small_bgra) =
                crate::platform::capture_dxgi::downscale_bgra_capped_bgra(
                    frame.width, frame.height, &frame.bgra, dims.0, dims.1,
                );
            if width == 0 || height == 0 {
                return Err("screen frame has no pixels".into());
            }
            let jpeg = crate::platform::capture_dxgi::jpeg_encode_bgra(
                &small_bgra,
                width,
                height,
            )?;
            if jpeg.len() <= FRAME_MAX_PNG_BYTES {
                store_recent_frame(
                    frame.monitor,
                    width,
                    height,
                    small_bgra.clone(),
                );
                let ocr_frame = CapturedFrame {
                    bgra: small_bgra,
                    width,
                    height,
                    monitor: frame.monitor,
                };
                return Ok((jpeg, "image/jpeg", Some(ocr_frame)));
            }
            match frame_retry_dims(dims.0, dims.1) {
                Some(next) => dims = next,
                None => return Err("screen frame too large".into()),
            }
        }
    })
}

pub(crate) fn capture_monitor_frame(
    monitor: MonitorRect,
) -> Result<(Vec<u8>, &'static str), String> {
    with_overlay_protected(|| {
        let frame = capture_monitor_bgra(&Some(monitor))?;
        let mut dims = (FRAME_MAX_WIDTH, FRAME_MAX_HEIGHT);
        loop {
            let (width, height, small_bgra) =
                crate::platform::capture_dxgi::downscale_bgra_capped_bgra(
                    frame.width, frame.height, &frame.bgra, dims.0, dims.1,
                );
            if width == 0 || height == 0 {
                return Err("screen frame has no pixels".into());
            }
            let jpeg = crate::platform::capture_dxgi::jpeg_encode_bgra(
                &small_bgra,
                width,
                height,
            )?;
            if jpeg.len() <= FRAME_MAX_PNG_BYTES {
                store_recent_frame(frame.monitor, width, height, small_bgra);
                return Ok((jpeg, "image/jpeg"));
            }
            match frame_retry_dims(dims.0, dims.1) {
                Some(next) => dims = next,
                None => return Err("screen frame too large".into()),
            }
        }
    })
}

pub(crate) fn capture_desktop_png() -> Result<CapturedPhoto, String> {
    with_overlay_protected(|| {
        let (x, y, width, height) = virtual_screen_rect();
        if width <= 0 || height <= 0 {
            return Err("virtual screen metrics unavailable".into());
        }
        let region = (x, y, width as u32, height as u32);
        let frame = capture_monitor_bgra(&Some(region))?;
        let (photo_width, photo_height, mut rgba) =
            downscale_bgra(frame.width, frame.height, &frame.bgra);
        if photo_width == 0 || photo_height == 0 {
            return Err("screen frame has no pixels".into());
        }
        let plain_rgba = rgba.clone();
        draw_desktop_grid(&mut rgba, photo_width, photo_height, None);
        let mut png = png_encode(&rgba, photo_width, photo_height);
        let mut grid_drawn = true;
        if png.len() > MAX_PHOTO_PNG_BYTES {
            png = png_encode(&plain_rgba, photo_width, photo_height);
            grid_drawn = false;
        }
        if png.len() > MAX_PHOTO_PNG_BYTES {
            return Err("captured photo too large to send".into());
        }
        Ok(CapturedPhoto {
            png,
            mime: "image/png",
            width: photo_width,
            height: photo_height,
            region_fallback: true,
            grid_drawn,
        })
    })
}

pub(crate) fn capture_screen_region_png(
    region_x: i32,
    region_y: i32,
    width: i32,
    height: i32,
) -> Result<CapturedPhoto, String> {
    if width <= 0 || height <= 0 {
        return Err("screen region has no visible area".into());
    }
    if crate::platform::linux::is_wayland() {
        return Err("region capture is not available on Wayland; capture the monitor instead".into());
    }
    let frame = x11_capture_region((region_x, region_y, width as u32, height as u32))?;
    let (png, photo_width, photo_height) = png_photo(&frame)?;
    if png.len() > MAX_PHOTO_PNG_BYTES {
        return Err("captured photo too large to send".into());
    }
    Ok(CapturedPhoto {
        png,
        mime: "image/png",
        width: photo_width,
        height: photo_height,
        region_fallback: true,
        grid_drawn: false,
    })
}

pub(crate) fn window_capture_unavailable() -> Result<CapturedPhoto, String> {
    Err("window capture is not available on Linux; capture the screen instead".into())
}
