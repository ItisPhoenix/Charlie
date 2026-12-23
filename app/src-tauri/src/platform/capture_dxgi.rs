//! Prewarmed DXGI Desktop Duplication capture with WIC JPEG encoding.
//! Used for foreground windows and active-monitor frames; occluded windows
//! still use the PrintWindow path in `screen_capture`.
//!
//! Rotation contract: duplication frames arrive in the output's native
//! (ModeDesc) orientation. `DXGI_OUTDUPL_DESC::Rotation` states how far
//! that native image must be rotated clockwise to match desktop
//! coordinates, so frames are rotated on the CPU to logical orientation
//! before being returned. Live rotated hardware is not verified here;
//! the pixel mapping is covered by unit tests.

use std::time::Duration;
#[cfg(windows)]
use std::time::Instant;

const IDLE_TEARDOWN: Duration = Duration::from_secs(20);
/// Bounded wait for the very first frame when the cache misses.
const INITIAL_FRAME_TIMEOUT_MS: u32 = 200;
/// Wait for a genuinely new frame when a fresh frame is required (the
/// overlay is being hidden, so a cached frame may still contain it).
pub(crate) const FRESH_FRAME_TIMEOUT_MS: u32 = 250;

/// Set by `screen_capture::with_overlay_protected` while the companion
/// window is hidden for a capture. DXGI captures then wait for a fresh
/// frame instead of returning the cached pre-hide frame.
pub(crate) static OVERLAY_HIDING: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

#[derive(Clone)]
pub(crate) struct CapturedFrame {
    pub bgra: Vec<u8>,
    pub width: u32,
    pub height: u32,
    pub monitor: (i32, i32, u32, u32),
}

/// Clockwise rotation from native duplication orientation to logical
/// desktop orientation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum FrameRotation {
    Identity,
    Rotate90,
    Rotate180,
    Rotate270,
}

impl FrameRotation {
    pub(crate) fn from_dxgi(value: i32) -> Self {
        match value {
            2 => Self::Rotate90,
            3 => Self::Rotate180,
            4 => Self::Rotate270,
            // 1 is Identity; 0 (unspecified) and unknown values are
            // treated as identity rather than guessing a rotation.
            _ => Self::Identity,
        }
    }

    pub(crate) fn rotated_dims(self, width: u32, height: u32) -> (u32, u32) {
        match self {
            Self::Identity | Self::Rotate180 => (width, height),
            Self::Rotate90 | Self::Rotate270 => (height, width),
        }
    }
}

/// Rotate a packed BGRA image clockwise by `rotation`. Returns
/// `(width, height, pixels)`; a short source buffer yields empty pixels.
pub(crate) fn rotate_bgra_pixels(
    src: &[u8],
    width: u32,
    height: u32,
    rotation: FrameRotation,
) -> (u32, u32, Vec<u8>) {
    if width == 0 || height == 0 {
        return (0, 0, Vec::new());
    }
    let expected = (width as usize)
        .checked_mul(height as usize)
        .and_then(|n| n.checked_mul(4));
    if expected.is_none_or(|n| src.len() < n) {
        return (width, height, Vec::new());
    }
    if rotation == FrameRotation::Identity {
        return (
            width,
            height,
            src[..(width as usize) * (height as usize) * 4].to_vec(),
        );
    }
    let (out_width, out_height) = rotation.rotated_dims(width, height);
    let mut out = vec![0u8; (out_width as usize) * (out_height as usize) * 4];
    for y in 0..height {
        for x in 0..width {
            let (dx, dy) = match rotation {
                FrameRotation::Identity => (x, y),
                FrameRotation::Rotate90 => (height - 1 - y, x),
                FrameRotation::Rotate180 => (width - 1 - x, height - 1 - y),
                FrameRotation::Rotate270 => (y, width - 1 - x),
            };
            let src_index = ((y as usize) * (width as usize) + x as usize) * 4;
            let dst_index = ((dy as usize) * (out_width as usize) + dx as usize) * 4;
            out[dst_index..dst_index + 4].copy_from_slice(&src[src_index..src_index + 4]);
        }
    }
    (out_width, out_height, out)
}

/// Area-average downscale preserving BGRA channel order (alpha forced to
/// 255, matching `screen_capture::downscale_bgra_capped`).
pub(crate) fn downscale_bgra_capped_bgra(
    width: u32,
    height: u32,
    bgra: &[u8],
    max_width: u32,
    max_height: u32,
) -> (u32, u32, Vec<u8>) {
    if width == 0 || height == 0 {
        return (0, 0, Vec::new());
    }
    let max_width = max_width.max(1);
    let max_height = max_height.max(1);
    if width <= max_width && height <= max_height {
        let mut out = vec![0u8; (width as usize) * (height as usize) * 4];
        for pixel in 0..(width as usize) * (height as usize) {
            let i = pixel * 4;
            out[i] = bgra.get(i).copied().unwrap_or(0);
            out[i + 1] = bgra.get(i + 1).copied().unwrap_or(0);
            out[i + 2] = bgra.get(i + 2).copied().unwrap_or(0);
            out[i + 3] = 255;
        }
        return (width, height, out);
    }
    let scale = (max_width as f64 / width as f64)
        .min(max_height as f64 / height as f64)
        .min(1.0);
    let out_width = ((width as f64 * scale).floor() as u32).max(1);
    let out_height = ((height as f64 * scale).floor() as u32).max(1);
    let span = |i: u32, limit: u32| {
        let start = ((i as f64 / scale) as u32).min(limit - 1);
        let end = (((i + 1) as f64 / scale) as u32).clamp(start + 1, limit);
        start..end
    };
    let mut out = vec![0u8; (out_width as usize) * (out_height as usize) * 4];
    for y in 0..out_height {
        let rows = span(y, height);
        for x in 0..out_width {
            let (mut sum, mut count) = ([0u32; 3], 0u32);
            for sy in rows.clone() {
                for sx in span(x, width) {
                    let i = ((sy as usize) * (width as usize) + (sx as usize)) * 4;
                    for (c, s) in sum.iter_mut().enumerate() {
                        *s += u32::from(bgra.get(i + c).copied().unwrap_or(0));
                    }
                    count += 1;
                }
            }
            let o = ((y * out_width + x) * 4) as usize;
            out[o] = (sum[0] / count) as u8;
            out[o + 1] = (sum[1] / count) as u8;
            out[o + 2] = (sum[2] / count) as u8;
            out[o + 3] = 255;
        }
    }
    (out_width, out_height, out)
}

#[cfg(windows)]
struct DxgiSession {
    device: windows::Win32::Graphics::Direct3D11::ID3D11Device,
    context: windows::Win32::Graphics::Direct3D11::ID3D11DeviceContext,
    duplication: windows::Win32::Graphics::Dxgi::IDXGIOutputDuplication,
    staging: windows::Win32::Graphics::Direct3D11::ID3D11Texture2D,
    /// Native (unrotated) staging dimensions.
    width: u32,
    height: u32,
    monitor: (i32, i32, u32, u32),
    rotation: FrameRotation,
    last_used: Instant,
}

#[cfg(windows)]
enum AcquireError {
    Timeout,
    Other(String),
}

#[cfg(windows)]
struct ReleaseFrameGuard<'a>(&'a windows::Win32::Graphics::Dxgi::IDXGIOutputDuplication);
#[cfg(windows)]
impl Drop for ReleaseFrameGuard<'_> {
    fn drop(&mut self) {
        let _ = unsafe { self.0.ReleaseFrame() };
    }
}

#[cfg(windows)]
struct MapGuard<'a> {
    context: &'a windows::Win32::Graphics::Direct3D11::ID3D11DeviceContext,
    resource: &'a windows::Win32::Graphics::Direct3D11::ID3D11Resource,
}
#[cfg(windows)]
impl Drop for MapGuard<'_> {
    fn drop(&mut self) {
        unsafe { self.context.Unmap(self.resource, 0) };
    }
}

#[cfg(windows)]
static SESSION: std::sync::Mutex<Option<DxgiSession>> = std::sync::Mutex::new(None);

/// Last successfully captured frame, kept apart from the session so it
/// survives session recreation (and idle teardown) for the same monitor.
#[cfg(windows)]
static LAST_FRAME: std::sync::Mutex<Option<CapturedFrame>> = std::sync::Mutex::new(None);

#[cfg(windows)]
fn cached_frame_for(monitor: (i32, i32, u32, u32)) -> Option<CapturedFrame> {
    let guard = crate::lock_recovering(&LAST_FRAME);
    match guard.as_ref() {
        Some(frame) if frame.monitor == monitor => Some(frame.clone()),
        _ => None,
    }
}

#[cfg(windows)]
fn store_cached_frame(frame: &CapturedFrame) {
    *crate::lock_recovering(&LAST_FRAME) = Some(frame.clone());
}

#[cfg(windows)]
fn output_monitor(desc: &windows::Win32::Graphics::Dxgi::DXGI_OUTPUT_DESC) -> (i32, i32, u32, u32) {
    let r = desc.DesktopCoordinates;
    (
        r.left,
        r.top,
        (r.right - r.left).max(1) as u32,
        (r.bottom - r.top).max(1) as u32,
    )
}

#[cfg(windows)]
unsafe fn create_staging(
    device: &windows::Win32::Graphics::Direct3D11::ID3D11Device,
    width: u32,
    height: u32,
) -> Result<windows::Win32::Graphics::Direct3D11::ID3D11Texture2D, String> {
    use windows::Win32::Graphics::Direct3D11::{
        ID3D11Texture2D, D3D11_CPU_ACCESS_READ, D3D11_TEXTURE2D_DESC, D3D11_USAGE_STAGING,
    };
    use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC};
    let mut desc = D3D11_TEXTURE2D_DESC::default();
    desc.Width = width.max(1);
    desc.Height = height.max(1);
    desc.MipLevels = 1;
    desc.ArraySize = 1;
    desc.Format = DXGI_FORMAT_B8G8R8A8_UNORM;
    desc.SampleDesc = DXGI_SAMPLE_DESC {
        Count: 1,
        Quality: 0,
    };
    desc.Usage = D3D11_USAGE_STAGING;
    desc.CPUAccessFlags = D3D11_CPU_ACCESS_READ.0 as u32;
    let mut staging: Option<ID3D11Texture2D> = None;
    device
        .CreateTexture2D(&desc, None, Some(&mut staging))
        .map_err(|e| format!("staging texture failed: {e}"))?;
    staging.ok_or_else(|| "staging texture missing".into())
}

#[cfg(windows)]
unsafe fn create_session(wanted: Option<(i32, i32, u32, u32)>) -> Result<DxgiSession, String> {
    use windows::core::Interface;
    use windows::Win32::Foundation::HMODULE;
    use windows::Win32::Graphics::Direct3D::{
        D3D_DRIVER_TYPE_UNKNOWN, D3D_FEATURE_LEVEL_11_0, D3D_FEATURE_LEVEL_11_1,
    };
    use windows::Win32::Graphics::Direct3D11::{
        D3D11CreateDevice, ID3D11Device, ID3D11DeviceContext, D3D11_CREATE_DEVICE_BGRA_SUPPORT,
        D3D11_SDK_VERSION,
    };
    use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
    use windows::Win32::Graphics::Dxgi::{
        CreateDXGIFactory1, IDXGIAdapter, IDXGIFactory1, IDXGIOutput1, IDXGIOutput5,
    };

    let factory: IDXGIFactory1 =
        CreateDXGIFactory1().map_err(|e| format!("dxgi factory failed: {e}"))?;
    let mut chosen: Option<(
        windows::Win32::Graphics::Dxgi::IDXGIOutput,
        (i32, i32, u32, u32),
    )> = None;
    let mut fallback: Option<(
        windows::Win32::Graphics::Dxgi::IDXGIOutput,
        (i32, i32, u32, u32),
    )> = None;
    for adapter_index in 0..8 {
        let Ok(adapter) = factory.EnumAdapters1(adapter_index) else {
            break;
        };
        if chosen.is_some() {
            break;
        }
        for output_index in 0..8 {
            let Ok(output) = adapter.EnumOutputs(output_index) else {
                break;
            };
            let Ok(desc) = output.GetDesc() else {
                continue;
            };
            if desc.AttachedToDesktop.as_bool() {
                let monitor = output_monitor(&desc);
                if fallback.is_none() {
                    fallback = Some((output.clone(), monitor));
                }
                if wanted.is_none_or(|target| target == monitor) {
                    chosen = Some((output, monitor));
                    break;
                }
            }
        }
    }
    // A specific monitor was requested but no matching output exists:
    // fail instead of silently capturing a different monitor. `None`
    // may take the first/primary attached output.
    let (output, monitor) = match (chosen, fallback) {
        (Some(found), _) => found,
        (None, Some(found)) => {
            if wanted.is_some() {
                return Err(format!(
                    "no DXGI output matches monitor {wanted:?}; refusing a different monitor"
                ));
            }
            found
        }
        (None, None) => return Err("no DXGI output available".into()),
    };

    let adapter: IDXGIAdapter = output
        .GetParent()
        .map_err(|e| format!("dxgi adapter lookup failed: {e}"))?;

    let mut device: Option<ID3D11Device> = None;
    let mut context: Option<ID3D11DeviceContext> = None;
    D3D11CreateDevice(
        &adapter,
        D3D_DRIVER_TYPE_UNKNOWN,
        HMODULE(std::ptr::null_mut()),
        D3D11_CREATE_DEVICE_BGRA_SUPPORT,
        Some(&[D3D_FEATURE_LEVEL_11_1, D3D_FEATURE_LEVEL_11_0]),
        D3D11_SDK_VERSION,
        Some(&mut device),
        None,
        Some(&mut context),
    )
    .map_err(|e| format!("d3d11 device failed: {e}"))?;
    let device = device.ok_or("d3d11 device missing")?;
    let context = context.ok_or("d3d11 context missing")?;

    let duplication = if let Ok(output5) = Interface::cast::<IDXGIOutput5>(&output) {
        output5
            .DuplicateOutput1(&device, 0, &[DXGI_FORMAT_B8G8R8A8_UNORM])
            .or_else(|_| {
                Interface::cast::<IDXGIOutput1>(&output)
                    .and_then(|output1| output1.DuplicateOutput(&device))
            })
    } else {
        Interface::cast::<IDXGIOutput1>(&output)
            .and_then(|output1| output1.DuplicateOutput(&device))
    }
    .map_err(|e| format!("desktop duplication failed: {e}"))?;

    let dupl_desc = duplication.GetDesc();
    let width = dupl_desc.ModeDesc.Width.max(1);
    let height = dupl_desc.ModeDesc.Height.max(1);
    let rotation = FrameRotation::from_dxgi(dupl_desc.Rotation.0);
    let staging = create_staging(&device, width, height)?;

    Ok(DxgiSession {
        device,
        context,
        duplication,
        staging,
        width,
        height,
        monitor,
        rotation,
        last_used: Instant::now(),
    })
}

#[cfg(windows)]
unsafe fn acquire_frame(
    session: &mut DxgiSession,
    timeout_ms: u32,
) -> Result<CapturedFrame, AcquireError> {
    use windows::core::Interface;
    use windows::Win32::Graphics::Direct3D11::{
        ID3D11Resource, ID3D11Texture2D, D3D11_MAPPED_SUBRESOURCE, D3D11_MAP_READ,
        D3D11_TEXTURE2D_DESC,
    };
    use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
    use windows::Win32::Graphics::Dxgi::{
        IDXGIResource, DXGI_ERROR_WAIT_TIMEOUT, DXGI_OUTDUPL_FRAME_INFO,
    };

    let deadline = Instant::now() + std::time::Duration::from_millis(u64::from(timeout_ms));
    let mut info = DXGI_OUTDUPL_FRAME_INFO::default();
    let mut resource: Option<IDXGIResource> = None;
    loop {
        let left = deadline.saturating_duration_since(Instant::now()).as_millis() as u32;
        if let Err(error) = session.duplication.AcquireNextFrame(left, &mut info, &mut resource) {
            return Err(if error.code() == DXGI_ERROR_WAIT_TIMEOUT {
                AcquireError::Timeout
            } else {
                AcquireError::Other(format!("acquire frame failed: {error}"))
            });
        }
        // A pointer-only update carries no desktop image (on a new session its texture is still black): wait on for one that does.
        if info.LastPresentTime != 0 {
            break;
        }
        resource = None;
        let _ = session.duplication.ReleaseFrame();
        if left == 0 {
            return Err(AcquireError::Timeout);
        }
    }
    let _release = ReleaseFrameGuard(&session.duplication);
    let resource = resource.ok_or_else(|| AcquireError::Other("no desktop frame".into()))?;
    let texture = Interface::cast::<ID3D11Texture2D>(&resource)
        .map_err(|e| AcquireError::Other(format!("frame texture failed: {e}")))?;
    // Allocate staging from the actual frame texture dimensions; the
    // mode desc and the delivered texture can disagree after a mode or
    // rotation change, and CopyResource needs matching dimensions.
    let mut tex_desc = D3D11_TEXTURE2D_DESC::default();
    texture.GetDesc(&mut tex_desc);
    if tex_desc.Width == 0 || tex_desc.Height == 0 {
        return Err(AcquireError::Other("frame texture has no area".into()));
    }
    if tex_desc.Format != DXGI_FORMAT_B8G8R8A8_UNORM {
        return Err(AcquireError::Other(format!(
            "unexpected frame format {:?}",
            tex_desc.Format
        )));
    }
    if tex_desc.Width != session.width || tex_desc.Height != session.height {
        session.staging = create_staging(&session.device, tex_desc.Width, tex_desc.Height)
            .map_err(AcquireError::Other)?;
        session.width = tex_desc.Width;
        session.height = tex_desc.Height;
    }
    let source: &ID3D11Resource = &texture;
    let destination: &ID3D11Resource = &session.staging;
    session.context.CopyResource(destination, source);
    let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
    session
        .context
        .Map(destination, 0, D3D11_MAP_READ, 0, Some(&mut mapped))
        .map_err(|e| AcquireError::Other(format!("staging map failed: {e}")))?;
    let _unmap = MapGuard {
        context: &session.context,
        resource: destination,
    };
    let width = session.width;
    let height = session.height;
    let row_bytes = (width as usize)
        .checked_mul(4)
        .ok_or_else(|| AcquireError::Other("staging row overflow".into()))?;
    let pitch = mapped.RowPitch as usize;
    if mapped.pData.is_null() || pitch < row_bytes {
        return Err(AcquireError::Other("staging stride too small".into()));
    }
    let total = row_bytes
        .checked_mul(height as usize)
        .ok_or_else(|| AcquireError::Other("staging size overflow".into()))?;
    let mut native = vec![0u8; total];
    let source_ptr = mapped.pData as *const u8;
    for row in 0..height as usize {
        let offset = row
            .checked_mul(pitch)
            .ok_or_else(|| AcquireError::Other("staging stride overflow".into()))?;
        let destination_row = row * row_bytes;
        std::ptr::copy_nonoverlapping(
            source_ptr.add(offset),
            native.as_mut_ptr().add(destination_row),
            row_bytes,
        );
    }
    let (logical_width, logical_height, bgra) =
        rotate_bgra_pixels(&native, width, height, session.rotation);
    Ok(CapturedFrame {
        bgra,
        width: logical_width,
        height: logical_height,
        monitor: session.monitor,
    })
}

/// GDI fallback for a known monitor rect. Returns the combined error
/// when GDI cannot capture either.
#[cfg(windows)]
fn gdi_fallback(
    monitor: Option<(i32, i32, u32, u32)>,
    dxgi_error: &str,
) -> Result<CapturedFrame, String> {
    match crate::platform::screen_capture::capture_monitor_bgra_gdi(monitor) {
        Ok(frame) => {
            store_cached_frame(&frame);
            Ok(frame)
        }
        Err(gdi_error) => Err(format!("{dxgi_error}; GDI fallback failed: {gdi_error}")),
    }
}

#[cfg(windows)]
fn capture_inner(
    monitor: Option<(i32, i32, u32, u32)>,
    fresh_timeout: Option<u32>,
) -> Result<CapturedFrame, String> {
    capture_inner_mode(monitor, fresh_timeout, true)?.ok_or_else(|| "DXGI capture failed".to_string())
}

/// Non-blocking acquire for the live screen loop: `Ok(None)` means DXGI had no new desktop frame (cached frame not cloned).
#[cfg(windows)]
fn capture_inner_if_new(monitor: Option<(i32, i32, u32, u32)>) -> Result<Option<CapturedFrame>, String> {
    capture_inner_mode(monitor, None, false)
}

#[cfg(windows)]
fn capture_inner_mode(
    monitor: Option<(i32, i32, u32, u32)>,
    fresh_timeout: Option<u32>,
    allow_cached: bool,
) -> Result<Option<CapturedFrame>, String> {
    crate::platform::com::on_com_thread(move || {
        capture_inner_mode_on_com(monitor, fresh_timeout, allow_cached)
    })
}

#[cfg(windows)]
fn capture_inner_mode_on_com(
    monitor: Option<(i32, i32, u32, u32)>,
    fresh_timeout: Option<u32>,
    allow_cached: bool,
) -> Result<Option<CapturedFrame>, String> {
    let mut guard = crate::lock_recovering(&SESSION);
    // Idle teardown happens here, on the next capture call, so no
    // sleeping thread is needed. The cached frame survives teardown.
    if guard
        .as_ref()
        .is_some_and(|session| session.last_used.elapsed() > IDLE_TEARDOWN)
    {
        *guard = None;
    }
    let mut recreated_this_call = false;
    for attempt in 0..2 {
        let recreate = match guard.as_ref() {
            None => true,
            Some(session) => monitor.is_some_and(|wanted| wanted != session.monitor),
        };
        if recreate {
            recreated_this_call = true;
            *guard = None;
            match unsafe { create_session(monitor) } {
                Ok(session) => *guard = Some(session),
                Err(error) => return gdi_fallback(monitor, &error).map(Some),
            }
        }
        let session = guard.as_mut().ok_or("DXGI session unavailable")?;
        let session_monitor = session.monitor;
        session.last_used = Instant::now();
        // Fast path: non-blocking acquire; a timeout means the desktop
        // is static and the cached frame is still current.
        let first_timeout = fresh_timeout.unwrap_or(0);
        match unsafe { acquire_frame(session, first_timeout) } {
            Ok(frame) => {
                store_cached_frame(&frame);
                return Ok(Some(frame));
            }
            Err(AcquireError::Timeout) => {
                if fresh_timeout.is_some() {
                    // Fresh captures never return the cached frame: it
                    // may predate the overlay hide. GDI reads the live
                    // (overlay-hidden) screen instead.
                    return gdi_fallback(
                        monitor.or(Some(session_monitor)),
                        "no fresh DXGI frame after overlay hide",
                    )
                    .map(Some);
                }
                if !allow_cached {
                    if !recreated_this_call {
                        return Ok(None);
                    }
                    // A freshly created session waits once for its first live frame; a static desktop
                    // still needs that one baseline frame, so GDI reads the live screen.
                    return match unsafe { acquire_frame(session, INITIAL_FRAME_TIMEOUT_MS) } {
                        Ok(frame) => {
                            store_cached_frame(&frame);
                            Ok(Some(frame))
                        }
                        Err(AcquireError::Timeout) => gdi_fallback(
                            monitor.or(Some(session_monitor)),
                            "desktop did not produce a frame before timeout",
                        )
                        .map(Some),
                        Err(AcquireError::Other(error)) => {
                            *guard = None;
                            gdi_fallback(monitor.or(Some(session_monitor)), &error).map(Some)
                        }
                    };
                }
                if !recreated_this_call {
                    if let Some(frame) = cached_frame_for(session_monitor) {
                        return Ok(Some(frame));
                    }
                }
                // A freshly recreated session must not reuse a pre-teardown
                // cache (the desktop may have changed while idle): wait once
                // for the initial live frame, else fall back to live GDI.
                match unsafe { acquire_frame(session, INITIAL_FRAME_TIMEOUT_MS) } {
                    Ok(frame) => {
                        store_cached_frame(&frame);
                        return Ok(Some(frame));
                    }
                    Err(AcquireError::Timeout) => {
                        return gdi_fallback(
                            monitor.or(Some(session_monitor)),
                            "desktop did not produce a frame before timeout",
                        )
                        .map(Some);
                    }
                    Err(AcquireError::Other(error)) => {
                        *guard = None;
                        if attempt == 1 {
                            return gdi_fallback(monitor.or(Some(session_monitor)), &error)
                                .map(Some);
                        }
                    }
                }
            }
            Err(AcquireError::Other(error)) => {
                *guard = None;
                if attempt == 1 {
                    return gdi_fallback(monitor.or(Some(session_monitor)), &error).map(Some);
                }
            }
        }
    }
    Err("DXGI capture failed".into())
}

#[cfg(windows)]
pub(crate) fn windows_capture_monitor_bgra(
    monitor: Option<(i32, i32, u32, u32)>,
) -> Result<CapturedFrame, String> {
    if OVERLAY_HIDING.load(std::sync::atomic::Ordering::Relaxed) {
        return windows_capture_monitor_bgra_fresh(monitor, FRESH_FRAME_TIMEOUT_MS);
    }
    capture_inner(monitor, None).map(without_charlie)
}

#[cfg(windows)]
fn without_charlie(mut frame: CapturedFrame) -> CapturedFrame {
    let origin = (frame.monitor.0, frame.monitor.1);
    crate::platform::screen_capture::paint_out_charlie(&mut frame.bgra, frame.width, frame.height, origin);
    frame
}

/// Returns `Ok(None)` when DXGI delivered no new desktop frame, so static-screen ticks skip capture work.
#[cfg(windows)]
pub(crate) fn windows_capture_monitor_bgra_if_new(
    monitor: Option<(i32, i32, u32, u32)>,
) -> Result<Option<CapturedFrame>, String> {
    if OVERLAY_HIDING.load(std::sync::atomic::Ordering::Relaxed) {
        return windows_capture_monitor_bgra_fresh(monitor, FRESH_FRAME_TIMEOUT_MS).map(Some);
    }
    Ok(capture_inner_if_new(monitor)?.map(without_charlie))
}

/// Capture waiting up to `timeout_ms` for a genuinely new frame. Never
/// returns a frame cached before the call; on timeout it falls back to
/// a live GDI capture of the same monitor.
#[cfg(windows)]
pub(crate) fn windows_capture_monitor_bgra_fresh(
    monitor: Option<(i32, i32, u32, u32)>,
    timeout_ms: u32,
) -> Result<CapturedFrame, String> {
    capture_inner(monitor, Some(timeout_ms)).map(without_charlie)
}

pub(crate) fn capture_monitor_bgra(
    monitor: Option<(i32, i32, u32, u32)>,
) -> Result<CapturedFrame, String> {
    use crate::platform::traits::{backend, Capture};
    Capture::capture_monitor_bgra(backend(), monitor)
}

pub(crate) fn capture_monitor_bgra_fresh(
    monitor: Option<(i32, i32, u32, u32)>,
    timeout_ms: u32,
) -> Result<CapturedFrame, String> {
    use crate::platform::traits::{backend, Capture};
    Capture::capture_monitor_bgra_fresh(backend(), monitor, timeout_ms)
}

/// Warm the session before a turn so the first capture skips device setup.
/// The session then idles until the next capture call tears it down after
/// `IDLE_TEARDOWN`; no thread is spawned.
#[cfg(windows)]
pub(crate) fn windows_prewarm_active_monitor() -> Result<(), String> {
    let monitor = crate::platform::monitors::active_monitor_rect();
    windows_capture_monitor_bgra(monitor).map(|_| ())
}

pub(crate) fn prewarm_active_monitor() -> Result<(), String> {
    use crate::platform::traits::{backend, Capture};
    Capture::prewarm(backend())
}

/// Set WIC JPEG `ImageQuality` to 0.80 (`VT_R4` in `0.0..=1.0`) on the encoder options bag.
/// WIC ignores `VT_I4`, so using `VT_R4` keeps text crisp while cutting frame bloat.
#[cfg(windows)]
unsafe fn set_jpeg_quality(
    options: &windows::Win32::System::Com::StructuredStorage::IPropertyBag2,
) {
    use windows::core::PWSTR;
    use windows::Win32::System::Com::StructuredStorage::PROPBAG2;
    use windows::Win32::System::Variant::VT_R4;
    let mut name: Vec<u16> = "ImageQuality"
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    let bag = PROPBAG2 {
        dwType: 1, // PROPBAG_TYPE_PROPERTY
        vt: VT_R4,
        cfType: 0,
        dwHint: 0,
        pstrName: PWSTR(name.as_mut_ptr()),
        clsid: windows::core::GUID::zeroed(),
    };
    let quality = windows::core::VARIANT::from(0.80f32);
    let _ = options.Write(1, &bag, &quality);
}

/// Shared WIC JPEG encoder. `prepare` maps the pixel format the encoder
/// actually selected to `(pixels, stride)` so no format conversion copy
/// is made when the encoder accepts the caller's layout directly.
#[cfg(windows)]
unsafe fn jpeg_encode_wic<'a, F>(
    width: u32,
    height: u32,
    requested: windows::core::GUID,
    prepare: F,
) -> Result<Vec<u8>, String>
where
    F: FnOnce(&windows::core::GUID) -> Result<(std::borrow::Cow<'a, [u8]>, u32), String> + Send,
{
    crate::platform::com::on_com_thread(move || unsafe {
        jpeg_encode_wic_on_com(width, height, requested, prepare)
    })
}

#[cfg(windows)]
unsafe fn jpeg_encode_wic_on_com<'a, F>(
    width: u32,
    height: u32,
    requested: windows::core::GUID,
    prepare: F,
) -> Result<Vec<u8>, String>
where
    F: FnOnce(&windows::core::GUID) -> Result<(std::borrow::Cow<'a, [u8]>, u32), String>,
{
    use windows::Win32::Graphics::Imaging::{
        CLSID_WICImagingFactory, GUID_ContainerFormatJpeg, IWICBitmapFrameEncode,
        IWICImagingFactory, WICBitmapEncoderNoCache,
    };
    use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_INPROC_SERVER};
    if width == 0 || height == 0 {
        return Err("JPEG source pixels invalid".into());
    }
    let factory: IWICImagingFactory =
        CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)
            .map_err(|e| format!("WIC factory failed: {e}"))?;
    let stream = factory
        .CreateStream()
        .map_err(|e| format!("WIC stream failed: {e}"))?;
    let capacity = (width as usize)
        .checked_mul(height as usize)
        .and_then(|n| n.checked_mul(2))
        .and_then(|n| n.checked_add(65_536))
        .ok_or("JPEG source pixels invalid")?;
    let mut out = vec![0u8; capacity];
    stream
        .InitializeFromMemory(&out)
        .map_err(|e| format!("WIC memory stream failed: {e}"))?;
    let encoder = factory
        .CreateEncoder(&GUID_ContainerFormatJpeg, std::ptr::null())
        .map_err(|e| format!("WIC encoder failed: {e}"))?;
    encoder
        .Initialize(&*stream, WICBitmapEncoderNoCache)
        .map_err(|e| format!("WIC encoder init failed: {e}"))?;
    let mut frame: Option<IWICBitmapFrameEncode> = None;
    let mut options: Option<windows::Win32::System::Com::StructuredStorage::IPropertyBag2> = None;
    encoder
        .CreateNewFrame(&mut frame, &mut options)
        .map_err(|e| format!("WIC frame failed: {e}"))?;
    let frame = frame.ok_or("WIC frame missing")?;
    if let Some(options) = &options {
        unsafe { set_jpeg_quality(options) };
    }
    if let Some(options) = &options {
        frame
            .Initialize(options)
            .map_err(|e| format!("WIC frame init failed: {e}"))?;
    }
    frame
        .SetSize(width, height)
        .map_err(|e| format!("WIC size failed: {e}"))?;
    let mut format = requested;
    frame
        .SetPixelFormat(&mut format)
        .map_err(|e| format!("WIC pixel format failed: {e}"))?;
    let (pixels, stride) = prepare(&format)?;
    frame
        .WritePixels(height, stride, &pixels)
        .map_err(|e| format!("WIC write failed: {e}"))?;
    frame
        .Commit()
        .map_err(|e| format!("WIC frame commit failed: {e}"))?;
    encoder
        .Commit()
        .map_err(|e| format!("WIC commit failed: {e}"))?;
    // The WIC memory stream reports its capacity as its length; trim
    // to the JPEG end-of-image marker instead of carrying zero padding.
    let end = out
        .windows(2)
        .rposition(|pair| pair == [0xFF, 0xD9])
        .ok_or("WIC JPEG end marker missing")?
        + 2;
    out.truncate(end);
    Ok(out)
}

/// Encode packed BGRA pixels as a JPEG using WIC, with no extra
/// 3-byte conversion copy when the encoder accepts 32bppBGR/BGRA.
#[cfg(windows)]
pub(crate) fn jpeg_encode_bgra(bgra: &[u8], width: u32, height: u32) -> Result<Vec<u8>, String> {
    use std::borrow::Cow;
    use windows::Win32::Graphics::Imaging::{
        GUID_WICPixelFormat24bppBGR, GUID_WICPixelFormat32bppBGR, GUID_WICPixelFormat32bppBGRA,
    };
    if width == 0 || height == 0 || bgra.len() < (width as usize) * (height as usize) * 4 {
        return Err("JPEG source pixels invalid".into());
    }
    let pixels = &bgra[..(width as usize) * (height as usize) * 4];
    unsafe {
        jpeg_encode_wic(width, height, GUID_WICPixelFormat32bppBGR, |selected| {
            if *selected == GUID_WICPixelFormat32bppBGR || *selected == GUID_WICPixelFormat32bppBGRA
            {
                Ok((Cow::Borrowed(pixels), width * 4))
            } else if *selected == GUID_WICPixelFormat24bppBGR {
                let mut bgr = vec![0u8; (width as usize) * (height as usize) * 3];
                for (pixel, out) in pixels.chunks_exact(4).zip(bgr.chunks_exact_mut(3)) {
                    out[0] = pixel[0];
                    out[1] = pixel[1];
                    out[2] = pixel[2];
                }
                Ok((Cow::Owned(bgr), width * 3))
            } else {
                Err(format!("WIC JPEG selected unsupported format {selected:?}"))
            }
        })
    }
}

#[cfg(not(windows))]
pub(crate) fn jpeg_encode_bgra(bgra: &[u8], width: u32, height: u32) -> Result<Vec<u8>, String> {
    crate::platform::soft_jpeg::encode_bgra(bgra, width, height)
}

/// Encode RGBA pixels as a JPEG using Windows Imaging Component.
#[cfg(windows)]
pub(crate) fn jpeg_encode_rgba(rgba: &[u8], width: u32, height: u32) -> Result<Vec<u8>, String> {
    use std::borrow::Cow;
    use windows::Win32::Graphics::Imaging::{
        GUID_WICPixelFormat24bppBGR, GUID_WICPixelFormat32bppBGR, GUID_WICPixelFormat32bppBGRA,
        GUID_WICPixelFormat32bppRGBA,
    };
    if width == 0 || height == 0 || rgba.len() < (width as usize) * (height as usize) * 4 {
        return Err("JPEG source pixels invalid".into());
    }
    let pixels = &rgba[..(width as usize) * (height as usize) * 4];
    unsafe {
        jpeg_encode_wic(width, height, GUID_WICPixelFormat24bppBGR, |selected| {
            if *selected == GUID_WICPixelFormat24bppBGR {
                let mut bgr = vec![0u8; (width as usize) * (height as usize) * 3];
                for (pixel, out) in pixels.chunks_exact(4).zip(bgr.chunks_exact_mut(3)) {
                    out[0] = pixel[2];
                    out[1] = pixel[1];
                    out[2] = pixel[0];
                }
                Ok((Cow::Owned(bgr), width * 3))
            } else if *selected == GUID_WICPixelFormat32bppBGRA
                || *selected == GUID_WICPixelFormat32bppBGR
            {
                let mut bgra = pixels.to_vec();
                for pixel in bgra.chunks_exact_mut(4) {
                    pixel.swap(0, 2);
                }
                Ok((Cow::Owned(bgra), width * 4))
            } else if *selected == GUID_WICPixelFormat32bppRGBA {
                Ok((Cow::Borrowed(pixels), width * 4))
            } else {
                Err(format!("WIC JPEG selected unsupported format {selected:?}"))
            }
        })
    }
}

#[cfg(not(windows))]
pub(crate) fn jpeg_encode_rgba(rgba: &[u8], width: u32, height: u32) -> Result<Vec<u8>, String> {
    crate::platform::soft_jpeg::encode_rgba(rgba, width, height)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn jpeg_encoder_produces_soi_and_eoi() {
        let rgba = vec![255u8; 4 * 4 * 4];
        let jpeg = jpeg_encode_rgba(&rgba, 4, 4).expect("WIC jpeg");
        assert!(jpeg.len() > 4);
        assert_eq!(&jpeg[..2], &[0xFF, 0xD8]);
        assert_eq!(&jpeg[jpeg.len() - 2..], &[0xFF, 0xD9]);
        assert!(jpeg_encode_rgba(&rgba, 0, 4).is_err());
    }

    #[test]
    fn jpeg_encode_bgra_produces_soi_and_eoi() {
        let bgra = vec![255u8; 4 * 4 * 4];
        let jpeg = jpeg_encode_bgra(&bgra, 4, 4).expect("WIC jpeg");
        assert!(jpeg.len() > 4);
        assert_eq!(&jpeg[..2], &[0xFF, 0xD8]);
        assert_eq!(&jpeg[jpeg.len() - 2..], &[0xFF, 0xD9]);
        assert!(jpeg_encode_bgra(&bgra, 4, 0).is_err());
        assert!(jpeg_encode_bgra(&[0u8; 4], 2, 2).is_err());
    }

    fn indexed_pixels() -> Vec<u8> {
        // 3x2 pixels whose blue channel is the source index:
        // row 0: 0 1 2 / row 1: 3 4 5
        (0..6u8)
            .flat_map(|i| [i, i.wrapping_mul(10), i.wrapping_mul(20), 255])
            .collect()
    }

    fn pixel_at(buf: &[u8], width: u32, x: u32, y: u32) -> u8 {
        buf[((y * width + x) * 4) as usize]
    }

    #[test]
    fn rotation_maps_dxgi_values() {
        assert_eq!(FrameRotation::from_dxgi(0), FrameRotation::Identity);
        assert_eq!(FrameRotation::from_dxgi(1), FrameRotation::Identity);
        assert_eq!(FrameRotation::from_dxgi(2), FrameRotation::Rotate90);
        assert_eq!(FrameRotation::from_dxgi(3), FrameRotation::Rotate180);
        assert_eq!(FrameRotation::from_dxgi(4), FrameRotation::Rotate270);
        assert_eq!(FrameRotation::from_dxgi(99), FrameRotation::Identity);
        assert_eq!(FrameRotation::Rotate90.rotated_dims(3, 2), (2, 3));
        assert_eq!(FrameRotation::Rotate180.rotated_dims(3, 2), (3, 2));
        assert_eq!(FrameRotation::Rotate270.rotated_dims(3, 2), (2, 3));
    }

    #[test]
    fn rotation_identity_copies_pixels() {
        let src = indexed_pixels();
        let (w, h, out) = rotate_bgra_pixels(&src, 3, 2, FrameRotation::Identity);
        assert_eq!((w, h), (3, 2));
        assert_eq!(out, src);
    }

    #[test]
    fn rotation_90_clockwise_reorders_pixels() {
        let (w, h, out) = rotate_bgra_pixels(&indexed_pixels(), 3, 2, FrameRotation::Rotate90);
        assert_eq!((w, h), (2, 3));
        // Clockwise: row 0 = 3 0 / row 1 = 4 1 / row 2 = 5 2
        let rows: [[u8; 2]; 3] = [[3, 0], [4, 1], [5, 2]];
        let mut want = Vec::new();
        for row in rows {
            for i in row {
                want.extend_from_slice(&[i, i.wrapping_mul(10), i.wrapping_mul(20), 255]);
            }
        }
        assert_eq!(out, want);
        assert_eq!(pixel_at(&out, w, 0, 0), 3);
        assert_eq!(pixel_at(&out, w, 1, 2), 2);
    }

    #[test]
    fn rotation_180_reverses_pixels() {
        let (w, h, out) = rotate_bgra_pixels(&indexed_pixels(), 3, 2, FrameRotation::Rotate180);
        assert_eq!((w, h), (3, 2));
        let rows: [[u8; 3]; 2] = [[5, 4, 3], [2, 1, 0]];
        let mut want = Vec::new();
        for row in rows {
            for i in row {
                want.extend_from_slice(&[i, i.wrapping_mul(10), i.wrapping_mul(20), 255]);
            }
        }
        assert_eq!(out, want);
    }

    #[test]
    fn rotation_270_clockwise_reorders_pixels() {
        let (w, h, out) = rotate_bgra_pixels(&indexed_pixels(), 3, 2, FrameRotation::Rotate270);
        assert_eq!((w, h), (2, 3));
        let rows: [[u8; 2]; 3] = [[2, 5], [1, 4], [0, 3]];
        let mut want = Vec::new();
        for row in rows {
            for i in row {
                want.extend_from_slice(&[i, i.wrapping_mul(10), i.wrapping_mul(20), 255]);
            }
        }
        assert_eq!(out, want);
    }

    #[test]
    fn rotation_rejects_short_and_empty_sources() {
        let (w, h, out) = rotate_bgra_pixels(&[0u8; 4], 3, 2, FrameRotation::Rotate90);
        assert_eq!((w, h), (3, 2));
        assert!(out.is_empty());
        assert_eq!(
            rotate_bgra_pixels(&[], 0, 0, FrameRotation::Identity),
            (0, 0, Vec::new())
        );
    }

    #[test]
    fn downscale_bgra_preserves_channel_order_under_the_cap() {
        let bgra: [u8; 8] = [1, 2, 3, 0, 5, 6, 7, 8];
        let (w, h, out) = downscale_bgra_capped_bgra(2, 1, &bgra, 1280, 720);
        assert_eq!((w, h), (2, 1));
        assert_eq!(out, vec![1, 2, 3, 255, 5, 6, 7, 255]);
    }

    #[test]
    fn downscale_bgra_averages_channels_in_bgra_order() {
        let bgra: [u8; 8] = [0, 100, 200, 255, 100, 100, 200, 255];
        let (w, h, out) = downscale_bgra_capped_bgra(2, 1, &bgra, 1, 1);
        assert_eq!((w, h), (1, 1));
        assert_eq!(out, vec![50, 100, 200, 255]);
    }

    #[test]
    #[ignore = "reads the live desktop through DXGI"]
    fn probe_dxgi_capture() {
        let frame = capture_monitor_bgra(None).expect("DXGI capture");
        assert!(frame.width >= 640 && frame.height >= 360);
        assert_eq!(
            frame.bgra.len(),
            frame.width as usize * frame.height as usize * 4
        );
        let (width, height, bgra) =
            downscale_bgra_capped_bgra(frame.width, frame.height, &frame.bgra, 1280, 720);
        let jpeg = jpeg_encode_bgra(&bgra, width, height).expect("JPEG encode");
        println!(
            "{}x{} -> {}x{} JPEG {} bytes",
            frame.width,
            frame.height,
            width,
            height,
            jpeg.len()
        );
    }
}
