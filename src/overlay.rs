use std::ffi::OsStr;
use std::os::windows::ffi::OsStrExt;
use std::ptr::null_mut;

use windows::core::PCWSTR;
use windows::Win32::Foundation::{COLORREF, HWND, POINT, RECT, SIZE};
use windows::Win32::Graphics::Gdi::{
    CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, GetDC, ReleaseDC, SelectObject,
    AC_SRC_ALPHA, AC_SRC_OVER, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, BLENDFUNCTION, DIB_RGB_COLORS,
};
use windows::Win32::Graphics::GdiPlus::{
    FontStyleRegular, GdipCreateFont, GdipCreateFontFamilyFromName, GdipCreateFromHDC,
    GdipCreateSolidFill, GdipCreateStringFormat, GdipDeleteBrush, GdipDeleteFont,
    GdipDeleteFontFamily, GdipDeleteGraphics, GdipDeleteStringFormat, GdipDrawString,
    GdipMeasureString, GdipSetTextRenderingHint, GdiplusShutdown, GdiplusStartup,
    GdiplusStartupInput, RectF, TextRenderingHintAntiAliasGridFit, UnitPixel,
};
use windows::Win32::UI::WindowsAndMessaging::{
    KillTimer, SetTimer, ShowWindow, SystemParametersInfoW, UpdateLayeredWindow, SPI_GETWORKAREA,
    SW_HIDE, SW_SHOWNOACTIVATE, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS, ULW_ALPHA,
};

const HIDE_TIMER_ID: usize = 1001;

fn to_wide(s: &str) -> Vec<u16> {
    OsStr::new(s).encode_wide().chain(Some(0)).collect()
}

pub struct OverlayWindow {
    hwnd: HWND,
    gdip_token: usize,
    visible: bool,
}

impl OverlayWindow {
    pub fn new(hwnd: HWND) -> Self {
        let mut token = 0usize;
        let input = GdiplusStartupInput {
            GdiplusVersion: 1,
            ..Default::default()
        };
        unsafe {
            let _ = GdiplusStartup(&mut token, &input, null_mut());
        }
        Self {
            hwnd,
            gdip_token: token,
            visible: false,
        }
    }

    pub fn hide(&mut self) {
        unsafe {
            let _ = KillTimer(self.hwnd, HIDE_TIMER_ID);
            let _ = ShowWindow(self.hwnd, SW_HIDE);
        }
        self.visible = false;
    }

    pub fn toggle(&mut self, text: &str, opacity: f32, duration_ms: u64, text_color: &str) {
        if self.visible {
            self.hide();
        } else {
            self.show_text(text, opacity, duration_ms, text_color);
        }
    }

    pub fn show_text(&mut self, text: &str, opacity: f32, duration_ms: u64, text_color: &str) {
        if text.is_empty() {
            return;
        }

        unsafe {
            let _ = KillTimer(self.hwnd, HIDE_TIMER_ID);
        }

        let wide_text = to_wide(text);
        let wide_font = to_wide("Segoe UI");
        let argb_color: u32 = if text_color == "white" {
            0xFFFFFFFF
        } else {
            0xFF000000
        };

        unsafe {
            let hdc_screen = GetDC(None);
            let hdc_mem = CreateCompatibleDC(hdc_screen);

            let mut graphics = null_mut();
            let _ = GdipCreateFromHDC(hdc_mem, &mut graphics);
            let _ = GdipSetTextRenderingHint(graphics, TextRenderingHintAntiAliasGridFit);

            let mut family = null_mut();
            let _ = GdipCreateFontFamilyFromName(
                PCWSTR(wide_font.as_ptr()),
                null_mut(),
                &mut family,
            );
            let mut font = null_mut();
            let _ = GdipCreateFont(family, 14.0, FontStyleRegular.0, UnitPixel, &mut font);

            let mut fmt = null_mut();
            let _ = GdipCreateStringFormat(0, 0, &mut fmt);

            let layout_rect = RectF {
                X: 0.0,
                Y: 0.0,
                Width: 300.0,
                Height: 400.0,
            };
            let mut measured = RectF::default();
            let _ = GdipMeasureString(
                graphics,
                PCWSTR(wide_text.as_ptr()),
                -1,
                font,
                &layout_rect,
                fmt,
                &mut measured,
                null_mut(),
                null_mut(),
            );

            let w = (measured.Width.ceil() as i32 + 6).max(16);
            let h = (measured.Height.ceil() as i32 + 4).max(16);

            let _ = GdipDeleteGraphics(graphics);

            let bmi = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: w,
                    biHeight: -h,
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB.0,
                    ..Default::default()
                },
                ..Default::default()
            };

            let mut bits: *mut std::ffi::c_void = null_mut();
            let hbmp = CreateDIBSection(
                hdc_mem,
                &bmi,
                DIB_RGB_COLORS,
                &mut bits,
                None,
                0,
            )
            .unwrap_or_default();

            if !hbmp.is_invalid() && !bits.is_null() {
                let slice = std::slice::from_raw_parts_mut(bits as *mut u8, (w * h * 4) as usize);
                slice.fill(0);

                let old_bmp = SelectObject(hdc_mem, hbmp);

                let mut g_draw = null_mut();
                let _ = GdipCreateFromHDC(hdc_mem, &mut g_draw);
                let _ = GdipSetTextRenderingHint(g_draw, TextRenderingHintAntiAliasGridFit);

                let mut brush = null_mut();
                let _ = GdipCreateSolidFill(argb_color, &mut brush);

                let draw_rect = RectF {
                    X: 2.0,
                    Y: 1.0,
                    Width: (w - 4) as f32,
                    Height: (h - 2) as f32,
                };
                let _ = GdipDrawString(
                    g_draw,
                    PCWSTR(wide_text.as_ptr()),
                    -1,
                    font,
                    &draw_rect,
                    fmt,
                    brush.cast(),
                );

                let _ = GdipDeleteBrush(brush.cast());
                let _ = GdipDeleteGraphics(g_draw);

                let mut work = RECT::default();
                let _ = SystemParametersInfoW(
                    SPI_GETWORKAREA,
                    0,
                    Some((&mut work as *mut RECT).cast()),
                    SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
                );
                let dst_pt = POINT {
                    x: work.left + 14,
                    y: work.bottom - h - 10,
                };
                let src_pt = POINT { x: 0, y: 0 };
                let size = SIZE { cx: w, cy: h };
                let alpha = (opacity.clamp(0.12, 0.95) * 255.0).round() as u8;
                let blend = BLENDFUNCTION {
                    BlendOp: AC_SRC_OVER as u8,
                    BlendFlags: 0,
                    SourceConstantAlpha: alpha,
                    AlphaFormat: AC_SRC_ALPHA as u8,
                };

                let _ = UpdateLayeredWindow(
                    self.hwnd,
                    hdc_screen,
                    Some(&dst_pt),
                    Some(&size),
                    hdc_mem,
                    Some(&src_pt),
                    COLORREF(0),
                    Some(&blend),
                    ULW_ALPHA,
                );

                SelectObject(hdc_mem, old_bmp);
                let _ = DeleteObject(hbmp);
            }

            let _ = GdipDeleteStringFormat(fmt);
            let _ = GdipDeleteFont(font);
            let _ = GdipDeleteFontFamily(family);
            let _ = DeleteDC(hdc_mem);
            ReleaseDC(None, hdc_screen);

            let _ = ShowWindow(self.hwnd, SW_SHOWNOACTIVATE);
            if duration_ms > 0 {
                SetTimer(self.hwnd, HIDE_TIMER_ID, duration_ms as u32, None);
            }
        }

        self.visible = true;
    }
}

impl Drop for OverlayWindow {
    fn drop(&mut self) {
        if self.gdip_token != 0 {
            unsafe {
                GdiplusShutdown(self.gdip_token);
            }
        }
    }
}
