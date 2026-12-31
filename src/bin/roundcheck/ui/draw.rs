use super::Action;
use windows_sys::{
    Win32::{
        Foundation::*,
        Graphics::Gdi::*,
        UI::{HiDpi::GetDpiForWindow, WindowsAndMessaging::GetClientRect},
    },
    w,
};

pub const BG: u32 = 0x0d1219;
pub const PANEL: u32 = 0x151d27;
pub const LINE: u32 = 0x2a3644;
pub const TEXT: u32 = 0xf1f6fc;
pub const DIM: u32 = 0xa2b4c8;
pub const LIME: u32 = 0xbdfa72;
pub const LILAC: u32 = 0xc3aaff;
pub const ACTIVE: u32 = 0x233632;
pub type Box2 = [i32; 4];
pub fn color(rgb: u32) -> u32 {
    rgb.swap_bytes() >> 8
}
pub fn inside([x, y, w, h]: Box2, (mx, my): (i32, i32)) -> bool {
    mx >= x && mx < x + w && my >= y && my < y + h
}
pub fn dpi(hwnd: HWND) -> i32 {
    unsafe { GetDpiForWindow(hwnd).max(96) as i32 }
}
pub fn px(i: i32, d: i32) -> i32 {
    (i * d + 48) / 96
}

pub struct Canvas {
    pub(super) dc: HDC,
    pub w: i32,
    pub h: i32,
    pub(super) d: i32,
    pub hits: Vec<(Box2, Action)>,
    pub hover: (i32, i32),
    fonts: Vec<(i32, bool, HFONT)>,
}
impl Canvas {
    pub fn paint(hwnd: HWND, hover: (i32, i32), f: impl FnOnce(&mut Self)) -> Vec<(Box2, Action)> {
        unsafe {
            let mut ps = PAINTSTRUCT::default();
            let screen = BeginPaint(hwnd, &mut ps);
            let mut r = RECT::default();
            GetClientRect(hwnd, &mut r);
            let dc = CreateCompatibleDC(screen);
            let bmp = CreateCompatibleBitmap(screen, r.right, r.bottom);
            let orig = SelectObject(dc, bmp);
            SetBkMode(dc, TRANSPARENT as i32);
            let d = dpi(hwnd);
            let mut c = Self {
                dc,
                w: r.right * 96 / d,
                h: r.bottom * 96 / d,
                d,
                hits: vec![],
                hover,
                fonts: vec![],
            };
            c.fill([0, 0, c.w + 2, c.h + 2], BG);
            if c.w >= 500 && c.h >= 300 {
                f(&mut c)
            }
            BitBlt(screen, 0, 0, r.right, r.bottom, dc, 0, 0, SRCCOPY);
            SelectObject(dc, orig);
            DeleteObject(bmp);
            DeleteDC(dc);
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
    fn rect(&self, [x, y, w, h]: Box2) -> RECT {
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
            let radius = px(16, self.d);
            RoundRect(self.dc, r.left, r.top, r.right, r.bottom, radius, radius);
            SelectObject(self.dc, brush);
            SelectObject(self.dc, pen);
        }
    }
    fn text(&mut self, b: Box2, s: &str, size: i32, c: u32, center: bool) {
        if s.is_empty() || b[2] <= 0 || b[3] <= 0 {
            return;
        }
        let bold = size < 0;
        let size = size.abs();
        let data: Vec<_> = s.encode_utf16().chain([0]).collect();
        unsafe {
            let font = if let Some((_, _, font)) =
                self.fonts.iter().find(|(n, b, _)| *n == size && *b == bold)
            {
                *font
            } else {
                let font = CreateFontW(
                    -px(size, self.d),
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
                );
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
            if over { 0x23303f } else { PANEL },
            if over { DIM } else { 0x354659 },
        );
        self.text([x + 9, y, w - 27, h], s, -13, TEXT, false);
        for i in 0..4 {
            self.fill([x + w - 17 + i, y + h / 2 - 2 + i, 8 - 2 * i, 1], DIM);
        }
        self.hits.push((b, a))
    }
    pub fn segment(&mut self, b: Box2, s: &str, a: Action, on: bool) {
        let over = inside(b, self.hover);
        self.panel(
            b,
            if on {
                ACTIVE
            } else if over {
                0x293644
            } else {
                BG
            },
            if on { 0x54775a } else { LINE },
        );
        self.center(
            b,
            s,
            -14,
            if on {
                LIME
            } else if over {
                TEXT
            } else {
                DIM
            },
        );
        self.hits.push((b, a))
    }
    pub fn button(&mut self, b: Box2, s: &str, a: Action, primary: bool) {
        let over = inside(b, self.hover);
        let bg = match (primary, over) {
            (true, true) => 0xdaffab,
            (true, _) => LIME,
            (_, true) => 0x344459,
            _ => 0x23303f,
        };
        self.panel(b, bg, bg);
        self.center(b, s, -14, if primary { BG } else { TEXT });
        self.hits.push((b, a))
    }
}
