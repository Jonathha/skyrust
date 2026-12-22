// Lista síncrona de primitivas consumida pelo Canvas acelerado do Android.
// Cada comando leva cor ARGB, translação, recorte local e os parâmetros da forma.
use super::*;

pub struct Frame {
    pub w: usize,
    pub h: usize,
    pub(super) clip: Option<Rect>,
    offset: f32,
    pub(crate) commands: Vec<u8>,
}

fn argb(c: Color) -> u32 {
    u32::from_be_bytes([c.a as u8, c.r as u8, c.g as u8, c.b as u8])
}

impl Frame {
    pub fn new(w: usize, h: usize) -> Self {
        Self {
            w,
            h,
            clip: None,
            offset: 0.0,
            commands: Vec::with_capacity(16384),
        }
    }

    pub fn set_offset_x(&mut self, value: f32) {
        self.offset = value;
    }

    fn command(&mut self, kind: u8, color: Color, args: &[f32]) {
        self.commands.push(kind);
        self.commands.extend(argb(color).to_le_bytes());
        self.commands.extend(self.offset.to_le_bytes());
        self.commands.push(self.clip.is_some() as u8);
        if let Some(r) = self.clip {
            for v in [r.x, r.y, r.x + r.w, r.y + r.h] {
                self.commands.extend(v.to_le_bytes());
            }
        }
        for v in args {
            self.commands.extend(v.to_le_bytes());
        }
    }

    pub(super) fn fill_rounded(&mut self, r: Rect, radius: f32, color: Color) {
        self.stroke_rounded(r, radius, 0.0, color);
    }

    pub(super) fn stroke_rounded(&mut self, r: Rect, radius: f32, width: f32, color: Color) {
        self.command(1, color, &[r.x, r.y, r.x + r.w, r.y + r.h, radius, width]);
    }

    pub(super) fn gradient_rounded(
        &mut self,
        r: Rect,
        radius: f32,
        from: f32,
        to: f32,
        alpha: f32,
    ) {
        self.command(
            2,
            rgba(255, 255, 255, (alpha * 255.0) as u8),
            &[r.x, r.y, r.x + r.w, r.y + r.h, radius],
        );
        for t in [from, (from + to) * 0.5, to] {
            self.commands.extend(argb(brand(t)).to_le_bytes());
        }
    }

    pub(super) fn circle(&mut self, x: f32, y: f32, r: f32, color: Color) {
        self.command(3, color, &[x, y, r]);
    }
    pub(super) fn glow(&mut self, x: f32, y: f32, r: f32, color: Color) {
        if r > 0.0 {
            self.command(4, color, &[x, y, r]);
        }
    }
    pub(super) fn arc(
        &mut self,
        x: f32,
        y: f32,
        r: f32,
        width: f32,
        start: f32,
        sweep: f32,
        color: Color,
    ) {
        self.command(
            5,
            color,
            &[
                x - r,
                y - r,
                x + r,
                y + r,
                width,
                start.to_degrees(),
                sweep.to_degrees(),
            ],
        );
    }
    pub(super) fn line(&mut self, x: f32, y: f32, u: f32, v: f32, width: f32, color: Color) {
        self.command(6, color, &[x, y, u, v, width]);
    }
    pub(super) fn triangle(
        &mut self,
        a: (f32, f32),
        b: (f32, f32),
        c: (f32, f32),
        color: Color,
    ) {
        self.command(7, color, &[a.0, a.1, b.0, b.1, c.0, c.1]);
    }
    pub(super) fn text(
        &mut self,
        text: &str,
        x: f32,
        y: f32,
        px: f32,
        bold: bool,
        color: Color,
    ) {
        self.command(8, color, &[x, y, px]);
        self.commands.push(bold as u8);
        self.commands.extend((text.len() as u32).to_le_bytes());
        self.commands.extend(text.as_bytes());
    }
    pub(super) fn background(&mut self) {
        self.command(9, BG_TOP, &[self.w as f32, self.h as f32]);
        self.commands.extend(argb(BG_BOTTOM).to_le_bytes());
    }
    pub(super) fn core(&mut self, x: f32, y: f32, r: f32, dim: bool) {
        let shade = |c| {
            if dim {
                lerp(c, rgb(40, 48, 84), 0.5)
            } else {
                c
            }
        };
        self.command(10, shade(brand(0.05)), &[x, y, r]);
        self.commands.extend(argb(shade(brand(0.95))).to_le_bytes());
    }
}
