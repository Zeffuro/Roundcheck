use super::*;
use std::cell::RefCell;
use windows_sys::Win32::Graphics::Gdi::*;

#[derive(Default)]
pub(super) struct Background(RefCell<Option<(Key, Surface)>>);

#[derive(PartialEq)]
struct Key {
    area: Box2,
    dpi: i32,
    contrast: bool,
    samples: (usize, usize),
    tension: bool,
    reference: Option<u64>,
}

impl Background {
    pub(super) fn paint(&self, a: &App, c: &mut Canvas, log: &log::Log, axis: &Axis) {
        let key = Key {
            area: axis.area,
            dpi: c.d,
            contrast: CONTRAST.get(),
            samples: (axis.first, axis.last),
            tension: log.tension_chart,
            reference: a.linked_log().map(|_| a.reference.generation),
        };
        let r = c.rect(key.area);
        let (width, height) = (r.right - r.left, r.bottom - r.top);
        let mut cached = self.0.borrow_mut();
        if let Some((old, bitmap)) = cached.as_ref()
            && key == *old
            && unsafe { BitBlt(c.dc, r.left, r.top, width, height, bitmap.dc, 0, 0, SRCCOPY) != 0 }
        {
            return;
        }
        let [x, y, w, h] = key.area;
        axis.bands(c, &a.landmarks);
        let chart_height = h - 106;
        for step in 0..=4 {
            c.fill([x, y + 57 + step * chart_height / 4, w, 1], LINE);
        }
        plot(c, log, [x, y + 57, w, chart_height], axis.first, axis.last);
        rails(a, c, log, axis, y + h - 45);
        *cached = Surface::new(c.dc, width, height)
            .filter(|b| unsafe {
                BitBlt(b.dc, 0, 0, width, height, c.dc, r.left, r.top, SRCCOPY) != 0
            })
            .map(|bitmap| (key, bitmap));
    }
}
