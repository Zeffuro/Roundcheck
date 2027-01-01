use super::Action;
use windows_sys::{
    Win32::{
        Foundation::*,
        Graphics::Gdi::*,
        UI::{HiDpi::GetDpiForWindow, WindowsAndMessaging::GetClientRect},
    },
    w,
};

pub use super::tokens::*;
pub type Box2 = [i32; 4];
thread_local! {pub(super) static CONTRAST:std::cell::Cell<bool>=const{std::cell::Cell::new(false)};}
pub fn color(rgb: u32) -> u32 {
    let rgb = if CONTRAST.get() {
        match rgb {
            BG | PANEL | RAISED => 0x000000,
            LINE => 0x9caabb,
            DIM | TEXT => 0xffffff,
            ACTIVE | HOVER => 0x004368,
            _ => rgb,
        }
    } else {
        rgb
    };
    rgb.swap_bytes() >> 8
}
pub fn inside([x, y, w, h]: Box2, (mx, my): (i32, i32)) -> bool {
    mx >= x && mx < x + w && my >= y && my < y + h
}
fn fit_scale(scale: i32, width: i32, height: i32) -> i32 {
    let (w, h) = super::MIN_CLIENT;
    if width <= 0 || height <= 0 {
        return scale;
    }
    scale.min(width * 96 / w).min(height * 96 / h).max(72)
}

pub fn dpi(hwnd: HWND) -> i32 {
    let mut r = RECT::default();
    unsafe {
        GetClientRect(hwnd, &mut r);
        fit_scale(GetDpiForWindow(hwnd).max(96) as i32, r.right, r.bottom)
    }
}

pub(super) fn ui_font(size: i32, scale: i32, bold: bool) -> HFONT {
    unsafe {
        CreateFontW(
            -px(size, scale),
            0,
            0,
            0,
            if bold { 650 } else { 400 },
            0,
            0,
            0,
            1,
            0,
            0,
            5,
            0,
            w!("Segoe UI"),
        )
    }
}

#[test]
fn scaled_layout_fits_short_high_dpi_work_areas() {
    for (width, height, scale) in [
        (1340, 645, 144),
        (1536, 793, 168),
        (1894, 959, 192),
        (916, 557, 120),
        (940, 620, 96),
    ] {
        let d = fit_scale(scale, width, height);
        assert!(
            d <= scale
                && width * 96 / d >= super::MIN_CLIENT.0
                && height * 96 / d >= super::MIN_CLIENT.1
        );
    }
    assert_eq!(fit_scale(144, 1800, 1200), 144);
    assert_eq!(fit_scale(192, 0, 0), 192);
}
pub fn px(i: i32, d: i32) -> i32 {
    (i * d + 48) / 96
}

pub(super) struct Surface {
    pub(super) dc: HDC,
    bitmap: HBITMAP,
    size: (i32, i32),
}

impl Surface {
    pub(super) fn new(source: HDC, width: i32, height: i32) -> Option<Self> {
        if width <= 0 || height <= 0 {
            return None;
        }
        unsafe {
            let buffer = Self {
                dc: CreateCompatibleDC(source),
                bitmap: CreateCompatibleBitmap(source, width, height),
                size: (width, height),
            };
            if buffer.dc.is_null()
                || buffer.bitmap.is_null()
                || SelectObject(buffer.dc, buffer.bitmap).is_null()
            {
                return None;
            }
            Some(buffer)
        }
    }
}

impl Drop for Surface {
    fn drop(&mut self) {
        unsafe {
            DeleteDC(self.dc);
            DeleteObject(self.bitmap);
        }
    }
}

pub struct Canvas {
    pub(super) dc: HDC,
    pub w: i32,
    pub h: i32,
    pub(super) d: i32,
    pub hits: Vec<(Box2, Action)>,
    pub commands: Vec<(String, Action, bool)>,
    pub hover: (i32, i32),
    fonts: Vec<(i32, bool, HFONT)>,
}
impl Canvas {
    pub(super) fn paint(
        hwnd: HWND,
        hover: (i32, i32),
        buffer: &mut Option<Surface>,
        f: impl FnOnce(&mut Self),
    ) -> Vec<(Box2, Action)> {
        unsafe {
            let mut ps = PAINTSTRUCT::default();
            let screen = BeginPaint(hwnd, &mut ps);
            let mut r = RECT::default();
            GetClientRect(hwnd, &mut r);
            if buffer
                .as_ref()
                .is_none_or(|b| b.size != (r.right, r.bottom))
            {
                *buffer = Surface::new(screen, r.right, r.bottom);
            }
            let dc = buffer.as_ref().map_or(screen, |b| b.dc);
            SetBkMode(dc, TRANSPARENT as i32);
            let d = dpi(hwnd);
            let mut c = Self {
                dc,
                w: r.right * 96 / d,
                h: r.bottom * 96 / d,
                d,
                hits: vec![],
                commands: vec![],
                hover,
                fonts: vec![],
            };
            c.fill([0, 0, c.w + 2, c.h + 2], BG);
            if c.w >= 500 && c.h >= 300 {
                f(&mut c)
            }
            if buffer.is_some() {
                BitBlt(screen, 0, 0, r.right, r.bottom, dc, 0, 0, SRCCOPY);
            }
            for (_, _, font) in c.fonts {
                DeleteObject(font);
            }
            EndPaint(hwnd, &ps);
            c.hits
        }
    }

    pub fn icon(&self, image: HBITMAP, x: i32, y: i32, size: i32, source: i32) {
        unsafe {
            let dc = CreateCompatibleDC(self.dc);
            let old = SelectObject(dc, image);
            let blend = BLENDFUNCTION {
                BlendOp: 0,
                BlendFlags: 0,
                SourceConstantAlpha: 255,
                AlphaFormat: 1,
            };
            let side = px(size, self.d);
            GdiAlphaBlend(
                self.dc,
                px(x, self.d),
                px(y, self.d),
                side,
                side,
                dc,
                0,
                0,
                source,
                source,
                blend,
            );
            SelectObject(dc, old);
            DeleteDC(dc);
        }
    }
    pub(super) fn rect(&self, [x, y, w, h]: Box2) -> RECT {
        RECT {
            left: px(x, self.d),
            top: px(y, self.d),
            right: px(x + w, self.d),
            bottom: px(y + h, self.d),
        }
    }
    pub fn fill(&self, b: Box2, c: u32) {
        unsafe {
            SetDCBrushColor(self.dc, color(c));
            FillRect(self.dc, &self.rect(b), GetStockObject(DC_BRUSH));
        }
    }
    pub fn panel(&self, b: Box2, c: u32, edge: u32) {
        let r = self.rect(b);
        unsafe {
            let brush = SelectObject(self.dc, GetStockObject(DC_BRUSH));
            let pen = SelectObject(self.dc, GetStockObject(DC_PEN));
            SetDCBrushColor(self.dc, color(c));
            SetDCPenColor(self.dc, color(edge));
            let radius = px(6, self.d);
            RoundRect(self.dc, r.left, r.top, r.right, r.bottom, radius, radius);
            SelectObject(self.dc, brush);
            SelectObject(self.dc, pen);
        }
    }
    fn text(&mut self, b: Box2, s: &str, size: i32, c: u32, center: bool) {
        if s.is_empty() || b[2] <= 0 || b[3] <= 0 {
            return;
        }
        super::access::labels::push(b, s);
        let bold = size < 0;
        let size = size.abs();
        let data: Vec<_> = s.encode_utf16().chain([0]).collect();
        unsafe {
            let font = if let Some((_, _, font)) =
                self.fonts.iter().find(|(n, b, _)| *n == size && *b == bold)
            {
                *font
            } else {
                let font = ui_font(size, self.d, bold);
                self.fonts.push((size, bold, font));
                font
            };
            let old = SelectObject(self.dc, font);
            SetTextColor(self.dc, color(c));
            let align = if center { DT_CENTER } else { DT_LEFT };
            DrawTextW(
                self.dc,
                data.as_ptr(),
                (data.len() - 1) as i32,
                &mut self.rect(b),
                align | DT_NOPREFIX | DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS,
            );
            SelectObject(self.dc, old);
        }
    }
    pub fn label(&mut self, x: i32, y: i32, w: i32, s: &str, size: i32, c: u32) {
        self.text([x, y, w, size.abs() + 8], s, size, c, false)
    }
    pub fn center(&mut self, b: Box2, s: &str, size: i32, c: u32) {
        self.text(b, s, size, c, true)
    }
    pub fn dropdown(&mut self, b: Box2, s: &str, a: Action) {
        let [x, y, w, h] = b;
        let over = inside(b, self.hover);
        self.panel(
            b,
            if over { HOVER } else { PANEL },
            if over { DIM } else { LINE },
        );
        self.text([x + 9, y, w - 27, h], s, -13, TEXT, false);
        for i in 0..4 {
            self.fill([x + w - 17 + i, y + h / 2 - 2 + i, 8 - 2 * i, 1], DIM);
        }
        self.commands.push((s.to_owned(), a, false));
        self.hits.push((b, a))
    }
    pub fn quiet(&mut self, b: Box2, s: &str, a: Action) {
        let over = inside(b, self.hover);
        if over {
            self.fill(b, HOVER);
        }
        self.center(b, s, -14, if over { TEXT } else { INFO });
        self.commands.push((s.to_owned(), a, false));
        self.hits.push((b, a))
    }
    pub fn field(&mut self, b: Box2, key: &str, value: &str, a: Action) {
        let [x, y, w, h] = b;
        let over = inside(b, self.hover);
        self.fill(b, if over { HOVER } else { PANEL });
        self.fill([x, y + h - 1, w, 1], if over { INFO } else { LINE });
        self.text([x + 10, y, w - 45, h], value, 15, TEXT, false);
        self.center([x + w - 34, y, 34, h], "›", -18, INFO);
        self.commands.push((format!("{key}    {value}"), a, false));
        self.hits.push((b, a));
    }
    pub fn segment(&mut self, b: Box2, s: &str, a: Action, on: bool) {
        let over = inside(b, self.hover);
        let [x, y, w, h] = b;
        if on || over {
            self.fill(b, if on { ACTIVE } else { HOVER });
        }
        self.fill([x, y + h - 1, w, 1], if on { INFO } else { LINE });
        if on {
            self.fill([x, y + h - 2, w, 1], INFO);
        }
        self.center(
            b,
            s,
            if on { -14 } else { 14 },
            if on || over { TEXT } else { DIM },
        );
        self.commands.push((s.to_owned(), a, on));
        self.hits.push((b, a))
    }
    pub fn button(&mut self, b: Box2, s: &str, a: Action, primary: bool) {
        let over = inside(b, self.hover);
        let bg = match (primary, over) {
            (true, true) => 0xdaffab,
            (true, _) => PRIMARY,
            (_, true) => 0x344459,
            _ => 0x23303f,
        };
        self.panel(b, bg, bg);
        self.center(b, s, -14, if primary { BG } else { TEXT });
        self.commands.push((s.to_owned(), a, false));
        self.hits.push((b, a))
    }
}
