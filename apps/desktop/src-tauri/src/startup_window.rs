//! Native feedback before WebView2 exists. Never opens or touches an asset.
#[derive(Clone)]
pub struct StartupWindow(std::sync::mpsc::Sender<Option<String>>);

impl StartupWindow {
    pub fn start() -> Self {
        let (send, receive) = std::sync::mpsc::channel();
        #[cfg(windows)]
        let _ = std::thread::Builder::new().name("startup-window".into()).spawn(move || {
            windows_window(receive);
        });
        #[cfg(not(windows))]
        drop(receive);
        Self(send)
    }

    pub fn phase(&self, text: &str) { let _ = self.0.send(Some(text.to_owned())); }
    pub fn finish(&self) { let _ = self.0.send(None); }
}

#[cfg(windows)]
fn windows_window(receive: std::sync::mpsc::Receiver<Option<String>>) { native::run(receive); }

#[cfg(windows)]
mod native {
    use std::{ptr::null_mut, time::{Duration, Instant}};
    use windows_sys::Win32::{
        Foundation::*, Graphics::Gdi::*, System::{LibraryLoader::GetModuleHandleW, Registry::*},
        UI::{HiDpi::GetDpiForSystem, WindowsAndMessaging::*},
    };
    const WIDTH: i32 = 460;
    const HEIGHT: i32 = 238;
    fn wide(text: &str) -> Vec<u16> { text.encode_utf16().chain(Some(0)).collect() }
    const fn rgb(r: u32, g: u32, b: u32) -> u32 { r | (g << 8) | (b << 16) }
    struct Frame { phase: String, started: Instant, dark: bool, animate: bool }
    fn dark_theme() -> bool {
        let mut light = 1u32;
        let mut size = 4u32;
        unsafe { RegGetValueW(HKEY_CURRENT_USER,
            wide(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize").as_ptr(),
            wide("AppsUseLightTheme").as_ptr(), RRF_RT_REG_DWORD, null_mut(),
            (&mut light as *mut u32).cast(), &mut size); }
        light == 0
    }
    unsafe fn rounded(dc: HDC, rect: RECT, radius: i32, fill: u32, edge: u32) {
        unsafe {
            let brush = CreateSolidBrush(fill); let pen = CreatePen(PS_SOLID, 1, edge);
            let old_brush = SelectObject(dc, brush); let old_pen = SelectObject(dc, pen);
            RoundRect(dc, rect.left, rect.top, rect.right, rect.bottom, radius, radius);
            SelectObject(dc, old_pen); SelectObject(dc, old_brush);
            DeleteObject(pen); DeleteObject(brush);
        }
    }
    unsafe fn text(dc: HDC, value: &str, mut rect: RECT, size: i32, weight: u32, color: u32, flags: u32) {
        unsafe {
            let font = CreateFontW(-size, 0, 0, 0, weight as i32, 0, 0, 0,
                DEFAULT_CHARSET as u32, 0, 0, CLEARTYPE_QUALITY as u32, 0, wide("Microsoft YaHei UI").as_ptr());
            let old = SelectObject(dc, font);
            SetTextColor(dc, color); SetBkMode(dc, TRANSPARENT as i32);
            let value = wide(value);
            DrawTextW(dc, value.as_ptr(), (value.len() - 1) as i32, &mut rect, flags);
            SelectObject(dc, old); DeleteObject(font);
        }
    }
    fn rect(left: i32, top: i32, right: i32, bottom: i32) -> RECT { RECT { left, top, right, bottom } }
    unsafe fn paint(dc: HDC, frame: &Frame) {
        unsafe {
            let (bg, ink, muted, line, accent, track) = if frame.dark {
                (rgb(26,31,40), rgb(237,241,248), rgb(153,167,188), rgb(52,62,78), rgb(112,157,244), rgb(44,54,70))
            } else {
                (rgb(246,248,253), rgb(39,49,65), rgb(103,121,147), rgb(216,224,237), rgb(43,91,185), rgb(226,232,243))
            };
            rounded(dc, rect(0,0,WIDTH,HEIGHT), 28, bg, line);
            let icon = LoadImageW(GetModuleHandleW(std::ptr::null()), 32512usize as *const u16,
                IMAGE_ICON, 44, 44, LR_SHARED);
            #[cfg(test)]
            let icon = if icon.is_null() {
                LoadImageW(null_mut(), wide(&std::env::var("MMDBRIDGE_STARTUP_ICON").unwrap()).as_ptr(),
                    IMAGE_ICON, 44, 44, LR_LOADFROMFILE | LR_SHARED)
            } else { icon };
            if !icon.is_null() { DrawIconEx(dc, 28, 28, icon, 44, 44, 0, null_mut(), DI_NORMAL); }
            text(dc, "MMDbridgeLib", rect(86,27,425,55), 21, FW_SEMIBOLD, ink, DT_SINGLELINE);
            text(dc, "资产管理", rect(86,57,425,78), 12, FW_NORMAL, muted, DT_SINGLELINE);
            text(dc, &frame.phase, rect(28,109,432,134), 14, FW_NORMAL, ink, DT_SINGLELINE | DT_END_ELLIPSIS);
            rounded(dc, rect(28,153,432,159), 6, track, track);
            // Indeterminate animation, never a fabricated percentage.
            let position = if frame.animate { ((frame.started.elapsed().as_secs_f64() * 0.55).sin() * 0.5 + 0.5) * 326.0 } else { 0.0 } as i32;
            rounded(dc, rect(29 + position,154,105 + position,158), 4, accent, accent);
            text(dc, "正在启动", rect(28,184,300,207), 12, FW_NORMAL, muted, DT_SINGLELINE);
            text(dc, &format!("已用 {} 秒", frame.started.elapsed().as_secs()), rect(300,184,432,207),
                12, FW_NORMAL, muted, DT_SINGLELINE | DT_RIGHT);
        }
    }
    unsafe extern "system" fn window_proc(window: HWND, message: u32, w: WPARAM, l: LPARAM) -> LRESULT {
        unsafe {
            match message {
                WM_ERASEBKGND => return 1,
                WM_NCHITTEST => return HTCAPTION as isize,
                WM_PAINT => {
                    let frame = GetWindowLongPtrW(window, GWLP_USERDATA) as *const Frame;
                    if frame.is_null() { return DefWindowProcW(window, message, w, l); }
                    let mut ps = std::mem::zeroed(); let dc = BeginPaint(window, &mut ps);
                    let mut bounds = std::mem::zeroed(); GetClientRect(window, &mut bounds);
                    let buffer = CreateCompatibleDC(dc);
                    let bitmap = CreateCompatibleBitmap(dc, bounds.right, bounds.bottom);
                    let old = SelectObject(buffer, bitmap);
                    SetMapMode(buffer, MM_ANISOTROPIC); SetWindowExtEx(buffer, WIDTH, HEIGHT, null_mut());
                    SetViewportExtEx(buffer, bounds.right, bounds.bottom, null_mut());
                    paint(buffer, &*frame); SetMapMode(buffer, MM_TEXT);
                    BitBlt(dc, 0, 0, bounds.right, bounds.bottom, buffer, 0, 0, SRCCOPY);
                    SelectObject(buffer, old); DeleteObject(bitmap); DeleteDC(buffer); EndPaint(window, &ps);
                    return 0;
                }
                _ => {}
            }
            DefWindowProcW(window, message, w, l)
        }
    }
    pub(super) fn run(receive: std::sync::mpsc::Receiver<Option<String>>) {
        unsafe {
            let instance = GetModuleHandleW(std::ptr::null()); let class = wide("MMDbridgeStartupCard");
            let mut wc: WNDCLASSW = std::mem::zeroed(); wc.lpfnWndProc = Some(window_proc);
            wc.hInstance = instance; wc.lpszClassName = class.as_ptr(); wc.style = CS_DROPSHADOW;
            wc.hCursor = LoadCursorW(null_mut(), IDC_ARROW);
            if RegisterClassW(&wc) == 0 { return; }
            let scale = GetDpiForSystem() as f64 / 96.0;
            let width = (WIDTH as f64 * scale).round() as i32; let height = (HEIGHT as f64 * scale).round() as i32;
            let window = CreateWindowExW(WS_EX_APPWINDOW | WS_EX_NOACTIVATE,
                class.as_ptr(), wide("MMDbridgeLib · 正在启动").as_ptr(), WS_POPUP,
                (GetSystemMetrics(SM_CXSCREEN) - width) / 2, (GetSystemMetrics(SM_CYSCREEN) - height) / 2,
                width, height, null_mut(), null_mut(), instance, null_mut());
            if window.is_null() { UnregisterClassW(class.as_ptr(), instance); return; }
            let region = CreateRoundRectRgn(0, 0, width + 1, height + 1, (28.0 * scale) as i32, (28.0 * scale) as i32);
            if SetWindowRgn(window, region, 0) == 0 { DeleteObject(region); }
            let mut animate = 1i32;
            SystemParametersInfoW(SPI_GETCLIENTAREAANIMATION, 0, (&mut animate as *mut i32).cast(), 0);
            let mut frame = Box::new(Frame { phase: "正在加载界面…".into(), started: Instant::now(), dark: dark_theme(), animate: animate != 0 });
            SetWindowLongPtrW(window, GWLP_USERDATA, (&mut *frame as *mut Frame) as isize);
            ShowWindow(window, SW_SHOWNOACTIVATE);
            'running: loop {
                while let Ok(command) = receive.try_recv() { match command { Some(text) => frame.phase = text, None => break 'running } }
                InvalidateRect(window, std::ptr::null(), 0);
                let mut message = std::mem::zeroed();
                while PeekMessageW(&mut message, null_mut(), 0, 0, PM_REMOVE) != 0 {
                    if message.message == WM_QUIT { break 'running; }
                    TranslateMessage(&message); DispatchMessageW(&message);
                }
                match receive.recv_timeout(Duration::from_millis(if frame.animate { 50 } else { 250 })) {
                    Ok(Some(text)) => frame.phase = text,
                    Ok(None) | Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break,
                    Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {},
                }
            }
            SetWindowLongPtrW(window, GWLP_USERDATA, 0); DestroyWindow(window); UnregisterClassW(class.as_ptr(), instance);
        }
    }
    #[cfg(test)]
    #[test]
    #[ignore = "离屏预览：需要 MMDBRIDGE_STARTUP_PREVIEW 和 MMDBRIDGE_STARTUP_ICON"]
    fn render_preview_without_a_window() {
        // Exact painter into DIBs. No HWND is created by this test.
        unsafe {
            let directory = std::path::PathBuf::from(std::env::var("MMDBRIDGE_STARTUP_PREVIEW").unwrap());
            std::fs::create_dir_all(&directory).unwrap();
            for dark in [false, true] {
                let dc = CreateCompatibleDC(null_mut()); let mut info: BITMAPINFO = std::mem::zeroed();
                info.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
                info.bmiHeader.biWidth = WIDTH; info.bmiHeader.biHeight = -HEIGHT;
                info.bmiHeader.biPlanes = 1; info.bmiHeader.biBitCount = 32;
                let mut pixels = null_mut();
                let bitmap = CreateDIBSection(dc, &info, DIB_RGB_COLORS, &mut pixels, null_mut(), 0); assert!(!bitmap.is_null());
                let old = SelectObject(dc, bitmap);
                paint(dc, &Frame { phase: "正在载入界面与资产库…".into(), started: Instant::now(), dark, animate: false });
                GdiFlush(); let length = (WIDTH * HEIGHT * 4) as usize; let mut bmp = Vec::new();
                bmp.extend_from_slice(b"BM"); bmp.extend_from_slice(&((54 + length) as u32).to_le_bytes());
                bmp.extend_from_slice(&[0;4]); bmp.extend_from_slice(&54u32.to_le_bytes()); bmp.extend_from_slice(&40u32.to_le_bytes());
                bmp.extend_from_slice(&WIDTH.to_le_bytes()); bmp.extend_from_slice(&(-HEIGHT).to_le_bytes());
                bmp.extend_from_slice(&1u16.to_le_bytes()); bmp.extend_from_slice(&32u16.to_le_bytes()); bmp.extend_from_slice(&[0;24]);
                bmp.extend_from_slice(std::slice::from_raw_parts(pixels.cast::<u8>(), length));
                std::fs::write(directory.join(if dark { "startup-dark.bmp" } else { "startup-light.bmp" }), bmp).unwrap();
                SelectObject(dc, old); DeleteObject(bitmap); DeleteDC(dc);
            }
        }
    }
}
