use windows::core::PCWSTR;
use windows::Win32::Foundation::{COLORREF, RECT};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::Graphics::GdiPlus::*;

pub struct DrawingRuntime(usize);

impl DrawingRuntime {
    pub unsafe fn start() -> Result<Self, String> {
        let mut token = 0;
        let input = GdiplusStartupInput {
            GdiplusVersion: 1,
            ..Default::default()
        };
        if GdiplusStartup(&mut token, &input, std::ptr::null_mut()) != Ok {
            return Err("Could not initialize native Windows drawing.".into());
        }
        Result::Ok(Self(token))
    }
}

impl Drop for DrawingRuntime {
    fn drop(&mut self) {
        unsafe {
            GdiplusShutdown(self.0);
        }
    }
}

struct Graphics(*mut GpGraphics);

impl Graphics {
    unsafe fn new(dc: HDC) -> Self {
        let mut graphics = std::ptr::null_mut();
        GdipCreateFromHDC(dc, &mut graphics);
        GdipSetSmoothingMode(graphics, SmoothingModeAntiAlias);
        Self(graphics)
    }
}

impl Drop for Graphics {
    fn drop(&mut self) {
        unsafe {
            GdipDeleteGraphics(self.0);
        }
    }
}

pub fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(Some(0)).collect()
}

pub fn color(rgb: u32) -> COLORREF {
    COLORREF(((rgb & 0xff) << 16) | (rgb & 0xff00) | ((rgb >> 16) & 0xff))
}

#[derive(Clone, Copy)]
pub struct Palette {
    pub background: u32,
    pub panel: u32,
    pub card: u32,
    pub border: u32,
    pub text: u32,
    pub muted: u32,
    pub button: u32,
}

impl Palette {
    pub fn new(dark: bool) -> Self {
        if dark {
            Self {
                background: 0x0b0f18,
                panel: 0x101829,
                card: 0x182230,
                border: 0x263246,
                text: 0xf8fafc,
                muted: 0x8094b0,
                button: 0x202c3c,
            }
        } else {
            Self {
                background: 0xf5f6fa,
                panel: 0xffffff,
                card: 0xffffff,
                border: 0xdce1ed,
                text: 0x172033,
                muted: 0x64748b,
                button: 0xeef1f7,
            }
        }
    }
}

pub struct Resources {
    pub normal: HFONT,
    pub small: HFONT,
    pub heading: HFONT,
    pub name: HFONT,
    pub timer: HFONT,
    pub compact: HFONT,
    pub background: HBRUSH,
    pub card: HBRUSH,
    pub input: HBRUSH,
    pub panel: HBRUSH,
    pub palette: Palette,
    pub dpi: i32,
}

impl Resources {
    pub unsafe fn new(dpi: i32, dark: bool) -> Self {
        let palette = Palette::new(dark);
        let font = |size: i32, weight: i32, face: &str| {
            let face = wide(face);
            CreateFontW(
                -size * dpi / 96,
                0,
                0,
                0,
                weight,
                0,
                0,
                0,
                DEFAULT_CHARSET.0 as u32,
                OUT_DEFAULT_PRECIS.0 as u32,
                CLIP_DEFAULT_PRECIS.0 as u32,
                CLEARTYPE_QUALITY.0 as u32,
                DEFAULT_PITCH.0 as u32,
                PCWSTR(face.as_ptr()),
            )
        };
        Self {
            normal: font(14, 600, "Segoe UI"),
            small: font(12, 400, "Segoe UI"),
            heading: font(28, 700, "Segoe UI"),
            name: font(32, 700, "Segoe UI"),
            timer: font(36, 700, "Consolas"),
            compact: font(17, 700, "Segoe UI"),
            background: CreateSolidBrush(color(palette.background)),
            card: CreateSolidBrush(color(palette.card)),
            input: CreateSolidBrush(color(palette.background)),
            panel: CreateSolidBrush(color(palette.panel)),
            palette,
            dpi,
        }
    }

    pub fn px(&self, value: i32) -> i32 {
        value * self.dpi / 96
    }

    pub fn rect(&self, x: i32, y: i32, width: i32, height: i32) -> RECT {
        RECT {
            left: self.px(x),
            top: self.px(y),
            right: self.px(x + width),
            bottom: self.px(y + height),
        }
    }
}

impl Drop for Resources {
    fn drop(&mut self) {
        unsafe {
            for font in [
                self.normal,
                self.small,
                self.heading,
                self.name,
                self.timer,
                self.compact,
            ] {
                let _ = DeleteObject(HGDIOBJ(font.0));
            }
            for brush in [self.background, self.card, self.input, self.panel] {
                let _ = DeleteObject(HGDIOBJ(brush.0));
            }
        }
    }
}

pub unsafe fn text(
    dc: HDC,
    font: HFONT,
    rgb: u32,
    mut rect: RECT,
    value: &str,
    flags: DRAW_TEXT_FORMAT,
) {
    let old = SelectObject(dc, HGDIOBJ(font.0));
    let _ = SetBkMode(dc, TRANSPARENT);
    let _ = SetTextColor(dc, color(rgb));
    let mut value = wide(value);
    value.pop();
    DrawTextW(
        dc,
        &mut value,
        &mut rect,
        flags | DT_SINGLELINE | DT_VCENTER | DT_NOPREFIX,
    );
    SelectObject(dc, old);
}

pub unsafe fn rounded(dc: HDC, rect: RECT, radius: i32, fill: u32, border: u32) {
    rounded_gradient(dc, rect, radius, fill, fill, border);
}

pub unsafe fn rounded_gradient(
    dc: HDC,
    rect: RECT,
    radius: i32,
    left: u32,
    right: u32,
    border: u32,
) {
    if rect.bottom - rect.top <= 1 {
        let brush = CreateSolidBrush(color(left));
        FillRect(dc, &rect, brush);
        let _ = DeleteObject(HGDIOBJ(brush.0));
        return;
    }
    let graphics = Graphics::new(dc);
    let mut path = std::ptr::null_mut();
    let mut brush = std::ptr::null_mut();
    let mut pen = std::ptr::null_mut();
    let x = rect.left as f32 + 0.5;
    let y = rect.top as f32 + 0.5;
    let width = (rect.right - rect.left - 1) as f32;
    let height = (rect.bottom - rect.top - 1) as f32;
    let diameter = (radius as f32).min(height).max(1.0);
    GdipCreatePath(FillModeAlternate, &mut path);
    for (ax, ay, angle) in [
        (x, y, 180.0),
        (x + width - diameter, y, 270.0),
        (x + width - diameter, y + height - diameter, 0.0),
        (x, y + height - diameter, 90.0),
    ] {
        GdipAddPathArc(path, ax, ay, diameter, diameter, angle, 90.0);
    }
    GdipClosePathFigure(path);
    let bounds = RectF {
        X: x,
        Y: y,
        Width: width,
        Height: height,
    };
    GdipCreateLineBrushFromRect(
        &bounds,
        0xff000000 | left,
        0xff000000 | right,
        LinearGradientModeHorizontal,
        WrapModeTile,
        &mut brush,
    );
    GdipCreatePen1(0xff000000 | border, 1.0, UnitPixel, &mut pen);
    GdipFillPath(graphics.0, brush.cast(), path);
    GdipDrawPath(graphics.0, pen, path);
    GdipDeleteBrush(brush.cast());
    GdipDeletePen(pen);
    GdipDeletePath(path);
}

pub unsafe fn dot(dc: HDC, rect: RECT, rgb: u32) {
    let graphics = Graphics::new(dc);
    let mut brush = std::ptr::null_mut();
    GdipCreateSolidFill(0xff000000 | rgb, &mut brush);
    GdipFillEllipse(
        graphics.0,
        brush.cast(),
        rect.left as f32,
        rect.top as f32,
        (rect.right - rect.left) as f32,
        (rect.bottom - rect.top) as f32,
    );
    GdipDeleteBrush(brush.cast());
}

pub unsafe fn icon(dc: HDC, rect: RECT, rgb: u32, kind: &str, large: bool) {
    let graphics = Graphics::new(dc);
    let mut pen = std::ptr::null_mut();
    let mut brush = std::ptr::null_mut();
    let size = (rect.bottom - rect.top) as f32 * if large { 0.68 } else { 0.48 };
    let x = (rect.left + rect.right) as f32 / 2.0 - size / 2.0;
    let y = (rect.top + rect.bottom) as f32 / 2.0 - size / 2.0;
    GdipCreatePen1(
        0xff000000 | rgb,
        (size / 12.0).max(1.5),
        UnitPixel,
        &mut pen,
    );
    GdipSetPenLineCap197819(pen, LineCapRound, LineCapRound, DashCapRound);
    GdipCreateSolidFill(0xff000000 | rgb, &mut brush);
    let line = |a: f32, b: f32, c: f32, d: f32| {
        GdipDrawLine(
            graphics.0,
            pen,
            x + a * size,
            y + b * size,
            x + c * size,
            y + d * size,
        );
    };
    match kind {
        "play" => {
            let points = [
                PointF {
                    X: x + size * 0.28,
                    Y: y + size * 0.15,
                },
                PointF {
                    X: x + size * 0.85,
                    Y: y + size * 0.5,
                },
                PointF {
                    X: x + size * 0.28,
                    Y: y + size * 0.85,
                },
            ];
            GdipFillPolygon(
                graphics.0,
                brush.cast(),
                points.as_ptr(),
                3,
                FillModeAlternate,
            );
        }
        "pause" => {
            line(0.35, 0.2, 0.35, 0.8);
            line(0.65, 0.2, 0.65, 0.8);
        }
        "close" => {
            line(0.3, 0.3, 0.7, 0.7);
            line(0.7, 0.3, 0.3, 0.7);
        }
        "delete" => {
            line(0.22, 0.27, 0.78, 0.27);
            line(0.4, 0.15, 0.6, 0.15);
            line(0.3, 0.3, 0.35, 0.85);
            line(0.35, 0.85, 0.65, 0.85);
            line(0.65, 0.85, 0.7, 0.3);
            line(0.45, 0.4, 0.45, 0.7);
            line(0.55, 0.4, 0.55, 0.7);
        }
        "reset" => {
            GdipDrawArc(
                graphics.0,
                pen,
                x + size * 0.18,
                y + size * 0.18,
                size * 0.64,
                size * 0.64,
                220.0,
                290.0,
            );
            line(0.18, 0.2, 0.18, 0.43);
            line(0.18, 0.43, 0.41, 0.43);
        }
        "clock" | "adjust" => {
            GdipDrawEllipse(
                graphics.0,
                pen,
                x + size * 0.12,
                y + size * 0.12,
                size * 0.76,
                size * 0.76,
            );
            if kind == "clock" {
                line(0.5, 0.28, 0.5, 0.5);
                line(0.5, 0.5, 0.66, 0.6);
            } else {
                line(0.3, 0.5, 0.7, 0.5);
                line(0.5, 0.3, 0.5, 0.7);
            }
        }
        "expand" => {
            line(0.15, 0.4, 0.15, 0.15);
            line(0.15, 0.15, 0.85, 0.15);
            line(0.85, 0.15, 0.85, 0.85);
            line(0.85, 0.85, 0.6, 0.85);
            line(0.15, 0.85, 0.52, 0.48);
            line(0.18, 0.48, 0.52, 0.48);
            line(0.52, 0.48, 0.52, 0.82);
        }
        "down" => {
            line(0.3, 0.4, 0.5, 0.6);
            line(0.5, 0.6, 0.7, 0.4);
        }
        "sun" => {
            GdipDrawEllipse(
                graphics.0,
                pen,
                x + size * 0.32,
                y + size * 0.32,
                size * 0.36,
                size * 0.36,
            );
            for angle in 0..8 {
                let a = angle as f32 * std::f32::consts::PI / 4.0;
                line(
                    0.5 + a.cos() * 0.34,
                    0.5 + a.sin() * 0.34,
                    0.5 + a.cos() * 0.46,
                    0.5 + a.sin() * 0.46,
                );
            }
        }
        _ => {}
    }
    GdipDeleteBrush(brush.cast());
    GdipDeletePen(pen);
}
