//! Our own window frame where the system one is not wanted: the three buttons on
//! the right of the title bar, and beneath them what Windows expects of a frame
//! (edges to resize by, snapping, the shadow and round corners).

use crate::{app::App, theme::*};
use eframe::egui::{self, emath::GuiRounding as _, Color32, Rect, Sense, Shape, Stroke, StrokeKind, Ui, ViewportCommand, pos2, vec2};

/// Whether the app draws the frame itself.
pub const OWN: bool = cfg!(windows);
const CELL: egui::Vec2 = vec2(46.0, 36.0);

/// How much of the title bar the buttons take on the right.
pub const fn reserved() -> f32 {
    if OWN { CELL.x * 3.0 } else { 0.0 }
}

#[derive(Clone, Copy, PartialEq)]
enum Button {
    Minimize,
    Maximize,
    Close,
}

fn paint(ui: &Ui, button: Button, cell: Rect, lit: bool, maximized: bool) {
    let painter = ui.painter();
    // Closing is inverted, as every main action of the player.
    let ink = match (button, lit) {
        (Button::Close, true) => {
            painter.rect_filled(cell, 0.0, fg());
            bg()
        }
        (_, true) => {
            painter.rect_filled(cell, 0.0, s3());
            fg()
        }
        _ => muted(),
    };
    let line = Stroke::new(1.0, ink);
    let c = cell.center().round_to_pixels(ui.pixels_per_point());
    match button {
        Button::Minimize => {
            painter.hline(c.x - 5.0..=c.x + 5.0, c.y, line);
        }
        Button::Maximize if maximized => {
            let front = Rect::from_min_max(pos2(c.x - 5.0, c.y - 3.0), pos2(c.x + 3.0, c.y + 5.0));
            painter.rect_stroke(front, 1.0, line, StrokeKind::Middle);
            painter.add(Shape::line(
                vec![pos2(c.x - 3.0, c.y - 3.0), pos2(c.x - 3.0, c.y - 5.0), pos2(c.x + 5.0, c.y - 5.0), pos2(c.x + 5.0, c.y + 3.0), pos2(c.x + 3.0, c.y + 3.0)],
                line,
            ));
        }
        Button::Maximize => {
            painter.rect_stroke(Rect::from_center_size(c, vec2(10.0, 10.0)), 1.0, line, StrokeKind::Middle);
        }
        Button::Close => {
            painter.line_segment([c - vec2(5.0, 5.0), c + vec2(5.0, 5.0)], line);
            painter.line_segment([c + vec2(-5.0, 5.0), c + vec2(5.0, -5.0)], line);
        }
    }
}

impl App {
    /// The window buttons, above everything else: they work under the settings too.
    /// The setup card and the full-screen view have none.
    pub fn window_controls(&self, ctx: &egui::Context) {
        if !OWN {
            return;
        }
        if self.onboarding.is_some() || self.immersive && !self.mini {
            native::maximize_at(ctx, Rect::NOTHING);
            return;
        }
        let buttons: &[Button] = if self.mini { &[Button::Minimize, Button::Close] } else { &[Button::Minimize, Button::Maximize, Button::Close] };
        let maximized = ctx.input(|i| i.viewport().maximized.unwrap_or(false));
        let right = ctx.content_rect().right_top();
        let size = vec2(CELL.x * buttons.len() as f32, CELL.y);
        let mut maximize = Rect::NOTHING;
        egui::Area::new(egui::Id::unique("window-controls"))
            .order(egui::Order::Tooltip)
            .fixed_pos(right - vec2(size.x, 0.0))
            .fade_in(false)
            .show(ctx, |ui| {
                let (all, _) = ui.allocate_exact_size(size, Sense::hover());
                for (index, &button) in buttons.iter().enumerate() {
                    let cell = Rect::from_min_size(all.min + vec2(CELL.x * index as f32, 0.0), CELL);
                    let res = ui.interact(cell, ui.scope_id().with(index), Sense::click());
                    let native = button == Button::Maximize && native::maximize_hovered();
                    paint(ui, button, cell, res.hovered() || native, maximized);
                    if button == Button::Maximize {
                        maximize = cell;
                    }
                    if res.clicked() {
                        ctx.send_viewport_cmd(match button {
                            Button::Minimize => ViewportCommand::Minimized(true),
                            Button::Maximize => ViewportCommand::Maximized(!maximized),
                            Button::Close => ViewportCommand::Close,
                        });
                    }
                }
            });
        native::maximize_at(ctx, maximize);
    }
}

/// The colour the system may show at the very edge of the window.
#[cfg_attr(not(windows), allow(dead_code))]
const EDGE: Color32 = Color32::from_rgb(0x26, 0x26, 0x26);

#[cfg(not(windows))]
mod native {
    use super::*;

    pub fn maximize_at(_: &egui::Context, _: Rect) {}

    pub fn maximize_hovered() -> bool {
        false
    }
}

#[cfg(windows)]
pub use native::{card, install};

#[cfg(windows)]
mod native {
    use super::*;
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use std::sync::{
        Mutex, OnceLock,
        atomic::{AtomicBool, AtomicIsize, Ordering::Relaxed},
    };
    use windows::Win32::{
        Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM},
        Graphics::{
            Dwm::{
                DWMNCRP_DISABLED, DWMNCRP_ENABLED, DWMWA_BORDER_COLOR, DWMWA_CAPTION_COLOR, DWMWA_NCRENDERING_POLICY,
                DWMWA_USE_IMMERSIVE_DARK_MODE, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_DONOTROUND, DWMWCP_ROUND,
                DWMWINDOWATTRIBUTE, DwmSetWindowAttribute,
            },
            Gdi::ScreenToClient,
        },
        UI::{
            HiDpi::GetDpiForWindow,
            Input::KeyboardAndMouse::{TME_LEAVE, TME_NONCLIENT, TRACKMOUSEEVENT, TrackMouseEvent},
            Shell::{DefSubclassProc, SetWindowSubclass},
            WindowsAndMessaging::*,
        },
    };

    static CONTEXT: OnceLock<egui::Context> = OnceLock::new();
    static WINDOW: AtomicIsize = AtomicIsize::new(0);
    static CARD: AtomicBool = AtomicBool::new(false);
    static HOVERED: AtomicBool = AtomicBool::new(false);
    static PRESSED: AtomicBool = AtomicBool::new(false);
    /// Where the maximize button is, in pixels of the window.
    static MAXIMIZE: Mutex<[i32; 4]> = Mutex::new([0; 4]);

    pub fn maximize_at(ctx: &egui::Context, cell: Rect) {
        let k = ctx.pixels_per_point();
        *MAXIMIZE.lock().unwrap() = if cell.is_positive() {
            [cell.left(), cell.top(), cell.right(), cell.bottom()].map(|v| (v * k).round() as i32)
        } else {
            [0; 4]
        };
    }

    pub fn maximize_hovered() -> bool {
        HOVERED.load(Relaxed)
    }

    fn hover(on: bool) {
        if HOVERED.swap(on, Relaxed) != on {
            if !on {
                PRESSED.store(false, Relaxed);
            }
            if let Some(ctx) = CONTEXT.get() {
                ctx.request_repaint();
            }
        }
    }

    /// Takes over the frame of the main window.
    pub fn install(cc: &eframe::CreationContext<'_>, as_card: bool) {
        let _ = CONTEXT.set(cc.egui_ctx.clone());
        let Ok(handle) = cc.window_handle() else { return };
        let RawWindowHandle::Win32(handle) = handle.as_raw() else { return };
        let window = HWND(handle.hwnd.get() as *mut _);
        WINDOW.store(handle.hwnd.get(), Relaxed);
        // SAFETY: called on the thread that owns the window; the procedure is a
        // plain function and lives as long as the program.
        let _ = unsafe { SetWindowSubclass(window, Some(procedure), 1, 0) };
        card(as_card);
    }

    fn attribute(window: HWND, name: DWMWINDOWATTRIBUTE, value: u32) {
        // Older systems do not know some of these and say so; nothing is lost.
        // SAFETY: every attribute used here takes four bytes.
        let _ = unsafe { DwmSetWindowAttribute(window, name, (&raw const value).cast(), 4) };
    }

    /// A card is only what the app draws: no shadow, edges or corners of the system.
    pub fn card(on: bool) {
        CARD.store(on, Relaxed);
        let window = HWND(WINDOW.load(Relaxed) as *mut _);
        if window.is_invalid() {
            return;
        }
        let edge = u32::from_le_bytes([EDGE.r(), EDGE.g(), EDGE.b(), 0]);
        attribute(window, DWMWA_NCRENDERING_POLICY, if on { DWMNCRP_DISABLED.0 } else { DWMNCRP_ENABLED.0 } as u32);
        attribute(window, DWMWA_WINDOW_CORNER_PREFERENCE, if on { DWMWCP_DONOTROUND.0 } else { DWMWCP_ROUND.0 } as u32);
        attribute(window, DWMWA_USE_IMMERSIVE_DARK_MODE, 1);
        attribute(window, DWMWA_BORDER_COLOR, edge);
        attribute(window, DWMWA_CAPTION_COLOR, edge);
        // SAFETY: only asks the window to measure its frame again.
        let _ = unsafe { SetWindowPos(window, None, 0, 0, 0, 0, SWP_FRAMECHANGED | SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE) };
    }

    /// The edge or corner at a point of the window, if it is on one.
    pub(super) fn edge_at(x: i32, y: i32, width: i32, height: i32, border: i32) -> Option<u32> {
        let corner = border * 2;
        let (left, right, top, bottom) = (x < border, x >= width - border, y < border, y >= height - border);
        if !(left || right || top || bottom) {
            return None;
        }
        let (near_left, near_right, near_top, near_bottom) = (x < corner, x >= width - corner, y < corner, y >= height - corner);
        Some(match () {
            _ if near_top && near_left => HTTOPLEFT,
            _ if near_top && near_right => HTTOPRIGHT,
            _ if near_bottom && near_left => HTBOTTOMLEFT,
            _ if near_bottom && near_right => HTBOTTOMRIGHT,
            _ if left => HTLEFT,
            _ if right => HTRIGHT,
            _ if top => HTTOP,
            _ => HTBOTTOM,
        })
    }

    unsafe extern "system" fn procedure(window: HWND, message: u32, wparam: WPARAM, lparam: LPARAM, _: usize, _: usize) -> LRESULT {
        // SAFETY: the system calls this with a live window and arguments that fit the message.
        unsafe {
            let is_card = CARD.load(Relaxed);
            let resizable = GetWindowLongPtrW(window, GWL_STYLE) as u32 & WS_THICKFRAME.0 != 0;
            let maximized = IsZoomed(window).as_bool();
            let on_maximize = wparam.0 as u32 == HTMAXBUTTON;
            match message {
                // The app fills the whole window: a card, or the full-screen view.
                WM_NCCALCSIZE if wparam.0 != 0 && !maximized && (is_card || !resizable) => return LRESULT(0),
                // Without composition the old frame would be painted over the card.
                WM_NCPAINT if is_card => return LRESULT(0),
                WM_NCACTIVATE if is_card => return DefSubclassProc(window, message, wparam, LPARAM(-1)),
                WM_NCHITTEST if !is_card => {
                    let mut at = POINT { x: lparam.0 as i16 as i32, y: (lparam.0 >> 16) as i16 as i32 };
                    let mut area = RECT::default();
                    if ScreenToClient(window, &mut at).as_bool() && GetClientRect(window, &mut area).is_ok() {
                        if resizable && !maximized {
                            let border = (6 * GetDpiForWindow(window) as i32 / 96).max(4);
                            if let Some(edge) = edge_at(at.x, at.y, area.right, area.bottom, border) {
                                return LRESULT(edge as isize);
                            }
                        }
                        // Named to the system, the button gets the snap menu of Windows 11.
                        let [left, top, right, bottom] = *MAXIMIZE.lock().unwrap();
                        if (left..right).contains(&at.x) && (top..bottom).contains(&at.y) {
                            return LRESULT(HTMAXBUTTON as isize);
                        }
                    }
                }
                WM_NCMOUSEMOVE => {
                    hover(on_maximize);
                    if on_maximize {
                        let mut track = TRACKMOUSEEVENT {
                            cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                            dwFlags: TME_LEAVE | TME_NONCLIENT,
                            hwndTrack: window,
                            dwHoverTime: 0,
                        };
                        let _ = TrackMouseEvent(&mut track);
                    }
                }
                WM_NCMOUSELEAVE | WM_MOUSEMOVE => hover(false),
                // The system would draw its own old button on a press.
                WM_NCLBUTTONDOWN | WM_NCLBUTTONDBLCLK if on_maximize => {
                    PRESSED.store(true, Relaxed);
                    return LRESULT(0);
                }
                WM_NCLBUTTONUP if on_maximize => {
                    if PRESSED.swap(false, Relaxed) {
                        let command = if maximized { SC_RESTORE } else { SC_MAXIMIZE };
                        let _ = PostMessageW(Some(window), WM_SYSCOMMAND, WPARAM(command as usize), LPARAM(0));
                    }
                    return LRESULT(0);
                }
                _ => {}
            }
            DefSubclassProc(window, message, wparam, lparam)
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn edges_are_found_only_at_the_border() {
            assert_eq!(edge_at(500, 300, 1000, 600, 6), None);
            assert_eq!(edge_at(0, 300, 1000, 600, 6), Some(HTLEFT));
            assert_eq!(edge_at(999, 2, 1000, 600, 6), Some(HTTOPRIGHT));
            assert_eq!(edge_at(500, 599, 1000, 600, 6), Some(HTBOTTOM));
        }
    }
}
