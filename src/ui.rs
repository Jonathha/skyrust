//! Interface desenhada em Rust puro: céu noturno com aurora animada, orbe
//! vivo que reage à voz, três abas (Agente, Ações, Ajustes), cartões de
//! vidro e confirmação. O mesmo desenho roda no celular (NativeActivity)
//! e na prévia PNG do host.

use crate::state::{
    ActionKind, ActionResult, AppState, Hit, Rect, ShizukuState, Status, Tab, UiAction,
};
use fontdue::{Font, FontSettings};
use std::collections::HashMap;

pub struct Frame<'a> {
    pub buf: &'a mut [u32],
    pub w: usize,
    pub h: usize,
    pub stride: usize,
    clip: Option<Rect>,
    offset_x: f32,
    ox: i32,
    oy: i32,
}

impl<'a> Frame<'a> {
    pub fn set_offset_x(&mut self, value: f32) {
        self.offset_x = value;
        self.ox = value.round() as i32;
    }

    pub fn new(buf: &'a mut [u32], w: usize, h: usize, stride: usize) -> Self {
        Frame { buf, w, h, stride, clip: None, offset_x: 0.0, ox: 0, oy: 0 }
    }
}

#[derive(Clone, Copy)]
struct Color {
    r: f32,
    g: f32,
    b: f32,
    a: f32,
}

const fn rgb(r: u8, g: u8, b: u8) -> Color {
    Color { r: r as f32, g: g as f32, b: b as f32, a: 255.0 }
}
const fn rgba(r: u8, g: u8, b: u8, a: u8) -> Color {
    Color { r: r as f32, g: g as f32, b: b as f32, a: a as f32 }
}

const BG_TOP: Color = rgb(4, 7, 22);
const BG_BOTTOM: Color = rgb(18, 8, 38);
const CYAN: Color = rgb(34, 211, 238);
const VIOLET: Color = rgb(139, 92, 246);
const MAGENTA: Color = rgb(232, 121, 249);
const TEXT: Color = rgb(244, 247, 255);
const MUTED: Color = rgb(154, 167, 199);
const FAINT: Color = rgb(110, 122, 158);
const GREEN: Color = rgb(52, 211, 153);
const RED: Color = rgb(248, 113, 113);
const AMBER: Color = rgb(251, 191, 36);

fn lerp(a: Color, b: Color, t: f32) -> Color {
    let t = t.clamp(0.0, 1.0);
    Color {
        r: a.r + (b.r - a.r) * t,
        g: a.g + (b.g - a.g) * t,
        b: a.b + (b.b - a.b) * t,
        a: a.a + (b.a - a.a) * t,
    }
}

/// Gradiente da marca: ciano → violeta → magenta.
fn brand(t: f32) -> Color {
    if t < 0.5 {
        lerp(CYAN, VIOLET, t * 2.0)
    } else {
        lerp(VIOLET, MAGENTA, (t - 0.5) * 2.0)
    }
}

fn pack(c: Color) -> u32 {
    // Memória RGBA8888 em little-endian.
    ((c.a as u32) << 24) | ((c.b as u32) << 16) | ((c.g as u32) << 8) | (c.r as u32)
}

/// Mistura inteira de uma cor sobre um pixel RGBA8888 (little-endian).
/// O caminho antigo fazia isso em float, pixel a pixel, em toda primitiva.
#[inline]
fn blend_pixel(dst: u32, c: Color) -> u32 {
    let a = c.a.clamp(0.0, 255.0) as u32;
    if a == 0 {
        return dst;
    }
    if a >= 255 {
        return pack(c);
    }
    let inv = 255 - a;
    let r = (c.r.clamp(0.0, 255.0) as u32 * a + (dst & 0xff) * inv) / 255;
    let g = (c.g.clamp(0.0, 255.0) as u32 * a + ((dst >> 8) & 0xff) * inv) / 255;
    let b = (c.b.clamp(0.0, 255.0) as u32 * a + ((dst >> 16) & 0xff) * inv) / 255;
    0xff00_0000 | (b << 16) | (g << 8) | r
}

impl Frame<'_> {
    #[inline]
    fn blend(&mut self, x: i32, y: i32, c: Color) {
        if c.a <= 0.5 {
            return;
        }
        if let Some(clip) = self.clip {
            let (px, py) = (x as f32, y as f32);
            if px < clip.x || px > clip.x + clip.w || py < clip.y || py > clip.y + clip.h {
                return;
            }
        }
        let sx = x + self.ox;
        let sy = y + self.oy;
        if sx < 0 || sy < 0 || sx as usize >= self.w || sy as usize >= self.h {
            return;
        }
        let idx = sy as usize * self.stride + sx as usize;
        if idx < self.buf.len() {
            self.buf[idx] = blend_pixel(self.buf[idx], c);
        }
    }

    /// Preenche um trecho horizontal [x0, x1) na linha y, já respeitando
    /// recorte, deslocamento e limites. É a base das primitivas rápidas:
    /// o interior das formas vira escrita direta em fatia, sem blend
    /// pixel a pixel com checagens repetidas.
    fn span(&mut self, x0: i32, x1: i32, y: i32, c: Color) {
        if c.a <= 0.5 || x1 <= x0 {
            return;
        }
        let (mut x0, mut x1) = (x0, x1);
        if let Some(clip) = self.clip {
            if (y as f32) < clip.y || (y as f32) > clip.y + clip.h {
                return;
            }
            x0 = x0.max(clip.x.ceil() as i32);
            x1 = x1.min((clip.x + clip.w).floor() as i32 + 1);
        }
        let ox = self.ox;
        let sy = y + self.oy;
        if sy < 0 || sy as usize >= self.h {
            return;
        }
        let sx0 = (x0 + ox).max(0);
        let sx1 = (x1 + ox).min(self.w as i32);
        if sx1 <= sx0 {
            return;
        }
        let row = sy as usize * self.stride;
        let start = row + sx0 as usize;
        let end = (row + sx1 as usize).min(self.buf.len());
        if start >= end {
            return;
        }
        if c.a >= 254.5 {
            self.buf[start..end].fill(pack(c));
        } else {
            // Mistura inteira por canal, com a parte da origem já
            // multiplicada fora do laço.
            let a = c.a.clamp(0.0, 255.0) as u32;
            let inv = 255 - a;
            let src_r = c.r.clamp(0.0, 255.0) as u32 * a;
            let src_g = c.g.clamp(0.0, 255.0) as u32 * a;
            let src_b = c.b.clamp(0.0, 255.0) as u32 * a;
            for px in &mut self.buf[start..end] {
                let dst = *px;
                let r = (src_r + (dst & 0xff) * inv) / 255;
                let g = (src_g + ((dst >> 8) & 0xff) * inv) / 255;
                let b = (src_b + ((dst >> 16) & 0xff) * inv) / 255;
                *px = 0xff00_0000 | (b << 16) | (g << 8) | r;
            }
        }
    }

    fn fill_rounded(&mut self, rect: Rect, radius: f32, color: Color) {
        self.rounded(rect, radius, color, None);
    }

    fn stroke_rounded(&mut self, rect: Rect, radius: f32, width: f32, color: Color) {
        self.rounded(rect, radius, color, Some(width));
    }

    /// Meia-largura da forma arredondada na linha py (centro do pixel).
    fn rounded_half_width(rect: Rect, radius: f32, py: f32) -> Option<f32> {
        let cy = rect.y + rect.h / 2.0;
        let (hw, hh) = (rect.w / 2.0, rect.h / 2.0);
        let qy = (py - cy).abs() - (hh - radius);
        if qy <= 0.0 {
            Some(hw)
        } else if qy >= radius {
            None
        } else {
            Some((hw - radius) + (radius * radius - qy * qy).sqrt())
        }
    }

    /// Retângulo arredondado por linha de varredura: interior em span,
    /// antialiasing só nos pixels da borda. O caminho antigo calculava
    /// distância com sqrt para cada pixel da caixa inteira.
    fn rounded(&mut self, rect: Rect, radius: f32, color: Color, stroke: Option<f32>) {
        if rect.w <= 0.0 || rect.h <= 0.0 || color.a <= 0.5 {
            return;
        }
        let radius = radius.min(rect.w / 2.0).min(rect.h / 2.0).max(0.0);
        let cx = rect.x + rect.w / 2.0;
        let y0 = rect.y.floor() as i32;
        let y1 = (rect.y + rect.h).ceil() as i32;
        for y in y0..y1 {
            let py = y as f32 + 0.5;
            let Some(half) = Self::rounded_half_width(rect, radius, py) else {
                continue;
            };
            let (fx0, fx1) = (cx - half, cx + half);
            match stroke {
                None => {
                    let ix0 = fx0.ceil() as i32;
                    let ix1 = fx1.floor() as i32;
                    // Bordas com cobertura parcial.
                    let cov_l = (ix0 as f32 - fx0).clamp(0.0, 1.0);
                    if cov_l > 0.0 {
                        let mut c = color;
                        c.a *= cov_l;
                        self.blend(ix0 - 1, y, c);
                    }
                    let cov_r = (fx1 - ix1 as f32).clamp(0.0, 1.0);
                    if cov_r > 0.0 {
                        let mut c = color;
                        c.a *= cov_r;
                        self.blend(ix1, y, c);
                    }
                    self.span(ix0, ix1, y, color);
                }
                Some(width) => {
                    let inner = Rect {
                        x: rect.x + width,
                        y: rect.y + width,
                        w: rect.w - width * 2.0,
                        h: rect.h - width * 2.0,
                    };
                    let outer = (fx0.ceil() as i32, fx1.floor() as i32);
                    if inner.w <= 0.0 || inner.h <= 0.0 {
                        self.span(outer.0, outer.1, y, color);
                        continue;
                    }
                    let inner_radius = (radius - width).max(0.0);
                    match Self::rounded_half_width(inner, inner_radius, py) {
                        None => self.span(outer.0, outer.1, y, color),
                        Some(ihalf) => {
                            let ix0 = (cx - ihalf).ceil() as i32;
                            let ix1 = (cx + ihalf).floor() as i32;
                            self.span(outer.0, ix0, y, color);
                            self.span(ix1, outer.1, y, color);
                        }
                    }
                }
            }
        }
    }

    /// Retângulo arredondado com gradiente horizontal da marca.
    /// Tabela de cores pré-calculada por linha; sem lerp por pixel.
    fn gradient_rounded(&mut self, rect: Rect, radius: f32, from: f32, to: f32, alpha: f32) {
        if rect.w <= 0.0 || rect.h <= 0.0 || alpha <= 0.0 {
            return;
        }
        let radius = radius.min(rect.w / 2.0).min(rect.h / 2.0).max(0.0);
        let cx = rect.x + rect.w / 2.0;
        let y0 = rect.y.floor() as i32;
        let y1 = (rect.y + rect.h).ceil() as i32;
        // 128 passos de gradiente bastam e evitam conta por pixel.
        let mut lut = [0u32; 128];
        for (i, slot) in lut.iter_mut().enumerate() {
            let t = from + (to - from) * (i as f32 / 127.0);
            *slot = pack(brand(t));
        }
        for y in y0..y1 {
            let py = y as f32 + 0.5;
            let Some(half) = Self::rounded_half_width(rect, radius, py) else {
                continue;
            };
            // Luz suave vindo de cima, igual ao desenho original.
            let light = 1.0 - ((py - rect.y) / rect.h).clamp(0.0, 1.0) * 0.16;
            let ix0 = (cx - half).ceil() as i32;
            let ix1 = (cx + half).floor() as i32;
            // Linha inteira com a luz já aplicada na tabela.
            let mut row_lut = [0u32; 128];
            for (i, slot) in row_lut.iter_mut().enumerate() {
                let packed = lut[i];
                let r = ((packed & 0xff) as f32 * light).min(255.0) as u32;
                let g = (((packed >> 8) & 0xff) as f32 * light).min(255.0) as u32;
                let b = (((packed >> 16) & 0xff) as f32 * light).min(255.0) as u32;
                *slot = 0xff00_0000 | (b << 16) | (g << 8) | r;
            }
            if alpha >= 0.99 {
                // Escrita direta na linha do buffer, respeitando recorte
                // e deslocamento uma vez por linha, não por pixel.
                let (mut sx0, mut sx1) = (ix0, ix1);
                if let Some(clip) = self.clip {
                    if (y as f32) < clip.y || (y as f32) > clip.y + clip.h {
                        continue;
                    }
                    sx0 = sx0.max(clip.x.ceil() as i32);
                    sx1 = sx1.min((clip.x + clip.w).floor() as i32 + 1);
                }
                let ox = self.ox;
                let sy = y + self.oy;
                if sy < 0 || sy as usize >= self.h {
                    continue;
                }
                let start_x = (sx0 + ox).max(0);
                let end_x = (sx1 + ox).min(self.w as i32);
                let row = sy as usize * self.stride;
                for sx in start_x..end_x {
                    let x = sx - ox;
                    let t = ((x as f32 + 0.5 - rect.x) / rect.w).clamp(0.0, 1.0);
                    let idx = row + sx as usize;
                    if idx < self.buf.len() {
                        self.buf[idx] = row_lut[(t * 127.0) as usize];
                    }
                }
            } else {
                for x in ix0..ix1 {
                    let t = ((x as f32 + 0.5 - rect.x) / rect.w).clamp(0.0, 1.0);
                    let packed = row_lut[(t * 127.0) as usize];
                    let c = Color {
                        r: (packed & 0xff) as f32,
                        g: ((packed >> 8) & 0xff) as f32,
                        b: ((packed >> 16) & 0xff) as f32,
                        a: 255.0 * alpha,
                    };
                    self.blend(x, y, c);
                }
            }
        }
    }

    fn circle(&mut self, cx: f32, cy: f32, r: f32, color: Color) {
        if r <= 0.0 || color.a <= 0.5 {
            return;
        }
        let y0 = (cy - r - 1.0).floor() as i32;
        let y1 = (cy + r + 1.0).ceil() as i32;
        for y in y0..y1 {
            let dy = y as f32 + 0.5 - cy;
            if dy.abs() >= r + 0.5 {
                continue;
            }
            let half = (r * r - dy * dy).max(0.0).sqrt();
            let ix0 = (cx - half).ceil() as i32;
            let ix1 = (cx + half).floor() as i32;
            self.span(ix0, ix1, y, color);
            // Borda suave de 1px.
            let mut edge = color;
            edge.a *= 0.45;
            self.blend(ix0 - 1, y, edge);
            self.blend(ix1, y, edge);
        }
    }

    /// Brilho radial suave em blocos. Cada bloco é preenchido por span;
    /// o caminho antigo chamava blend em cada pixel do bloco, sem ganho.
    fn glow(&mut self, cx: f32, cy: f32, r: f32, color: Color) {
        if r <= 0.0 || color.a <= 0.5 {
            return;
        }
        let step: i32 = if r > 180.0 { 5 } else if r > 90.0 { 4 } else { 3 };
        let y0 = (cy - r).floor() as i32;
        let y1 = (cy + r).ceil() as i32;
        let mut y = y0;
        while y < y1 {
            let dy = (y + step / 2) as f32 - cy;
            let mut x = (cx - r).floor() as i32;
            let x1 = (cx + r).ceil() as i32;
            while x < x1 {
                let dx = (x + step / 2) as f32 - cx;
                let d2 = (dx * dx + dy * dy) / (r * r);
                if d2 < 1.0 {
                    let fall = (1.0 - d2) * (1.0 - d2);
                    let mut c = color;
                    c.a *= fall;
                    if c.a > 0.5 {
                        for row in y..y + step {
                            self.span(x, x + step, row, c);
                        }
                    }
                }
                x += step;
            }
            y += step;
        }
    }

    /// Arco desenhado por passos ao longo do ângulo, com círculos pequenos.
    /// O caminho antigo varria a caixa inteira com sqrt + atan2 por pixel.
    fn arc(&mut self, cx: f32, cy: f32, r: f32, width: f32, start: f32, sweep: f32, color: Color) {
        if r <= 0.0 || width <= 0.0 || color.a <= 0.5 || sweep <= 0.0 {
            return;
        }
        let step = (width * 1.0 / r).max(0.004);
        let steps = ((sweep / step).ceil() as i32).clamp(1, 720);
        for i in 0..=steps {
            let ang = start + sweep * (i as f32 / steps as f32);
            let fade = ((ang - start) / 0.35)
                .min((start + sweep - ang) / 0.35)
                .clamp(0.0, 1.0);
            if fade <= 0.0 && sweep < std::f32::consts::TAU - 0.05 {
                continue;
            }
            let mut c = color;
            if sweep < std::f32::consts::TAU - 0.05 {
                c.a *= fade.max(0.12);
            }
            // Passos se sobrepõem: compensa o alfa para não escurecer a junta.
            if c.a < 254.5 {
                c.a = 255.0 * (1.0 - (1.0 - c.a / 255.0).powf(0.62));
            }
            self.circle(cx + ang.cos() * r, cy + ang.sin() * r, width / 2.0, c);
        }
    }

    /// Linha por passos com círculos pequenos, sem varrer a caixa.
    fn line(&mut self, x0: f32, y0: f32, x1: f32, y1: f32, width: f32, color: Color) {
        if width <= 0.0 || color.a <= 0.5 {
            return;
        }
        let (dx, dy) = (x1 - x0, y1 - y0);
        let len = (dx * dx + dy * dy).sqrt();
        let steps = ((len / (width * 1.0).max(0.6)).ceil() as i32).clamp(1, 4096);
        let mut c = color;
        if c.a < 254.5 {
            c.a = 255.0 * (1.0 - (1.0 - c.a / 255.0).powf(0.62));
        }
        for i in 0..=steps {
            let t = i as f32 / steps as f32;
            self.circle(x0 + dx * t, y0 + dy * t, width / 2.0, c);
        }
    }

    /// Triângulo preenchido (play, enviar, setas).
    fn triangle(&mut self, a: (f32, f32), b: (f32, f32), c: (f32, f32), color: Color) {
        let minx = a.0.min(b.0).min(c.0).floor() as i32;
        let maxx = a.0.max(b.0).max(c.0).ceil() as i32;
        let miny = a.1.min(b.1).min(c.1).floor() as i32;
        let maxy = a.1.max(b.1).max(c.1).ceil() as i32;
        let area = (b.0 - a.0) * (c.1 - a.1) - (b.1 - a.1) * (c.0 - a.0);
        if area.abs() < 0.001 {
            return;
        }
        for y in miny..maxy {
            for x in minx..maxx {
                let (px, py) = (x as f32 + 0.5, y as f32 + 0.5);
                let w0 = ((b.0 - px) * (c.1 - py) - (b.1 - py) * (c.0 - px)) / area;
                let w1 = ((c.0 - px) * (a.1 - py) - (c.1 - py) * (a.0 - px)) / area;
                let w2 = 1.0 - w0 - w1;
                if w0 >= 0.0 && w1 >= 0.0 && w2 >= 0.0 {
                    self.blend(x, y, color);
                }
            }
        }
    }
}

pub struct Renderer {
    regular: Font,
    semibold: Font,
    cache: HashMap<(bool, char, u32), (fontdue::Metrics, Vec<u8>)>,
    advance_cache: HashMap<(bool, char, u32), f32>,
    background_cache: Option<(usize, usize, usize, Vec<u32>)>,
    tab_visual: f32,
    tab_seen: Option<usize>,
    content_slide: f32,
    conversa_cache: Option<(u64, Vec<(bool, Vec<String>, f32)>, f32)>,
}

impl Renderer {
    pub fn new() -> Self {
        let settings = FontSettings { scale: 64.0, ..Default::default() };
        let regular = Font::from_bytes(
            include_bytes!("../assets/fonts/NotoSans-Regular.ttf") as &[u8],
            settings,
        )
        .expect("fonte regular");
        let semibold = Font::from_bytes(
            include_bytes!("../assets/fonts/NotoSans-SemiBold.ttf") as &[u8],
            settings,
        )
        .expect("fonte semibold");
        Renderer {
            regular,
            semibold,
            cache: HashMap::new(),
            advance_cache: HashMap::new(),
            background_cache: None,
            tab_visual: 0.0,
            tab_seen: None,
            content_slide: 0.0,
            conversa_cache: None,
        }
    }

    fn ensure_glyph(&mut self, bold: bool, ch: char, px: f32) {
        let key = (bold, ch, px.round() as u32);
        if !self.cache.contains_key(&key) {
            let font = if bold { &self.semibold } else { &self.regular };
            let rendered = font.rasterize(ch, px);
            // Teto do cache: texto longo da IA não pode crescer sem fim.
            if self.cache.len() > 4096 {
                self.cache.clear();
            }
            self.cache.insert(key, rendered);
        }
    }

    pub fn measure(&mut self, text: &str, px: f32, bold: bool) -> f32 {
        let mut total = 0.0;
        for c in text.chars() {
            let key = (bold, c, px.round() as u32);
            if let Some(w) = self.advance_cache.get(&key) {
                total += *w;
            } else {
                let font = if bold { &self.semibold } else { &self.regular };
                let w = font.metrics(c, px).advance_width;
                if self.advance_cache.len() > 8192 {
                    self.advance_cache.clear();
                }
                self.advance_cache.insert(key, w);
                total += w;
            }
        }
        total
    }

    fn text(
        &mut self,
        f: &mut Frame,
        text: &str,
        x: f32,
        baseline: f32,
        px: f32,
        bold: bool,
        color: Color,
    ) -> f32 {
        let mut cx = x;
        for ch in text.chars() {
            self.ensure_glyph(bold, ch, px);
            let key = (bold, ch, px.round() as u32);
            let Some((metrics, bitmap)) = self.cache.get(&key) else {
                continue;
            };
            let (advance, xmin, ymin, gw, gh) = (
                metrics.advance_width,
                metrics.xmin,
                metrics.ymin,
                metrics.width,
                metrics.height,
            );
            let gx = (cx + xmin as f32).round() as i32;
            let gy = (baseline - gh as f32 - ymin as f32).round() as i32;
            for row in 0..gh {
                for col in 0..gw {
                    let cov = bitmap.get(row * gw + col).copied().unwrap_or(0);
                    if cov > 0 {
                        let mut c = color;
                        c.a = color.a * cov as f32 / 255.0;
                        f.blend(gx + col as i32, gy + row as i32, c);
                    }
                }
            }
            cx += advance;
        }
        cx - x
    }

    fn text_centered(
        &mut self,
        f: &mut Frame,
        text: &str,
        cx: f32,
        baseline: f32,
        px: f32,
        bold: bool,
        color: Color,
    ) {
        let w = self.measure(text, px, bold);
        self.text(f, text, cx - w / 2.0, baseline, px, bold, color);
    }

    /// Texto cortado com reticências para caber na largura.
    fn ellipsize(&mut self, text: &str, px: f32, bold: bool, max_w: f32) -> String {
        if self.measure(text, px, bold) <= max_w {
            return text.to_string();
        }
        let ellipsis_w = self.measure("…", px, bold);
        let mut out = String::new();
        let mut width = 0.0;
        for ch in text.chars() {
            let cw = self.measure(&ch.to_string(), px, bold);
            if width + cw + ellipsis_w > max_w {
                break;
            }
            width += cw;
            out.push(ch);
        }
        format!("{out}…")
    }

    pub fn wrap(&mut self, text: &str, px: f32, bold: bool, max_w: f32) -> Vec<String> {
        let mut lines = Vec::new();
        let mut current = String::new();
        for word in text.split_whitespace() {
            let candidate = if current.is_empty() {
                word.to_string()
            } else {
                format!("{current} {word}")
            };
            if self.measure(&candidate, px, bold) <= max_w || current.is_empty() {
                current = candidate;
            } else {
                lines.push(current);
                current = word.to_string();
            }
        }
        if !current.is_empty() {
            lines.push(current);
        }
        lines
    }
}

fn status_color(status: Status) -> Color {
    match status {
        Status::Pronto => MUTED,
        Status::Conectando => AMBER,
        Status::Ouvindo => CYAN,
        Status::Agindo => VIOLET,
        Status::Falando => MAGENTA,
        Status::Erro => RED,
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Icon {
    Orb,
    List,
    Sliders,
    Open,
    Tap,
    Swipe,
    Write,
    Send,
    Back,
    Eye,
    Camera,
    Clock,
    Check,
    Alert,
    Key,
    Shield,
    Mic,
    Spark,
    Play,
}

impl Renderer {
    /// Fundo completo pré-renderizado uma vez por tamanho: gradiente,
    /// aurora e estrelas. O caminho antigo desenhava 4 brilhos de tela
    /// cheia e 90 estrelas a cada quadro — era o maior custo da tela.
    /// A aurora fica parada na posição de repouso; quem se move é o orbe.
    fn background(&mut self, f: &mut Frame, _time: f32) {
        let cached = matches!(
            &self.background_cache,
            Some((cw, ch, cs, _)) if *cw == f.w && *ch == f.h && *cs == f.stride
        );
        if cached {
            let (_, _, _, pixels) = self.background_cache.as_ref().unwrap();
            let n = pixels.len().min(f.buf.len());
            f.buf[..n].copy_from_slice(&pixels[..n]);
            return;
        }
        let (w, h) = (f.w as f32, f.h as f32);
        for y in 0..f.h {
            let t = y as f32 / h.max(1.0);
            let p = pack(lerp(BG_TOP, BG_BOTTOM, t));
            let row = y * f.stride;
            let end = (row + f.w).min(f.buf.len());
            if row < end {
                f.buf[row..end].fill(p);
            }
        }
        // Aurora em camadas, nas mesmas posições e cores do desenho vivo.
        f.glow(w * 0.10, h * 0.08, w * 0.95, rgba(34, 211, 238, 52));
        f.glow(w * 0.95, h * 0.30, w * 0.90, rgba(139, 92, 246, 58));
        f.glow(w * 0.25, h * 0.98, w * 1.0, rgba(232, 121, 249, 40));
        f.glow(w * 0.72, h * 0.62, w * 0.62, rgba(56, 120, 246, 30));
        // Estrelas do céu do mergulho.
        for i in 0..90 {
            let seed = (i as f32 * 137.5) % 1.0;
            let seed2 = (i as f32 * 89.3 + 0.37) % 1.0;
            let r = if i % 9 == 0 { 2.1 } else { 1.3 };
            f.circle(seed * w, seed2 * h * 0.82, r, rgba(205, 225, 255, 56));
        }
        let len = (f.stride * f.h).min(f.buf.len());
        self.background_cache = Some((f.w, f.h, f.stride, f.buf[..len].to_vec()));
    }

    fn orb(&mut self, f: &mut Frame, state: &AppState, cx: f32, cy: f32, r: f32, time: f32) {
        let color = status_color(state.status);
        let level = match state.status {
            Status::Ouvindo => state.mic_level,
            Status::Falando => state.out_level,
            Status::Agindo | Status::Conectando => 0.35 + 0.2 * (time * 3.0).sin(),
            _ => 0.06,
        }
        .clamp(0.0, 1.0);
        let pulse = 1.0 + level * 0.05 + (time * 1.6).sin() * 0.008;
        let r = r * pulse;

        // Halo por estado.
        let mut halo = color;
        halo.a = 62.0 + level * 95.0;
        f.glow(cx, cy, r * 1.85, halo);

        // Equalizador circular: a voz desenhada em volta do orbe.
        let bars = 64;
        for i in 0..bars {
            let t = i as f32 / bars as f32;
            let ang = t * std::f32::consts::TAU + time * 0.12;
            let wave = ((i as f32 * 2.7 + time * 9.0).sin() * 0.5 + 0.5)
                * ((i as f32 * 0.9 - time * 5.0).sin() * 0.5 + 0.5);
            let len = r * (0.05 + level * (0.10 + 0.32 * wave));
            let inner = r * 1.17;
            let (x0, y0) = (cx + ang.cos() * inner, cy + ang.sin() * inner);
            let (x1, y1) = (cx + ang.cos() * (inner + len), cy + ang.sin() * (inner + len));
            let mut c = brand(t);
            c.a = if state.session_active { 215.0 } else { 76.0 };
            f.line(x0, y0, x1, y1, r * 0.027, c);
        }

        // Núcleo com gradiente e luz de cima-esquerda. Tabela de 256
        // cores do gradiente; interior escrito direto, sem blend.
        let dim = !state.session_active && state.status == Status::Pronto;
        let mut lut = [0u32; 256];
        for (i, slot) in lut.iter_mut().enumerate() {
            let t = i as f32 / 255.0;
            let mut c = lerp(brand(0.05), brand(0.95), t);
            if dim {
                c = lerp(c, rgb(40, 48, 84), 0.5);
            }
            *slot = pack(c);
        }
        let y0 = (cy - r).floor() as i32;
        let y1 = (cy + r).ceil() as i32;
        for y in y0..y1 {
            let dy = (y as f32 + 0.5 - cy) / r;
            if dy.abs() > 1.0 {
                continue;
            }
            let half = (1.0 - dy * dy).max(0.0).sqrt() * r;
            let ix0 = (cx - half).ceil() as i32;
            let ix1 = (cx + half).floor() as i32;
            for x in ix0..ix1 {
                let dx = (x as f32 + 0.5 - cx) / r;
                let t = (dx * 0.5 + dy * 0.5 + 0.5).clamp(0.0, 1.0);
                let packed = lut[(t * 255.0) as usize];
                let light = ((-(dx + dy)) * 0.5 + 0.5).clamp(0.0, 1.0);
                let shade = 0.45 + 0.75 * light * light;
                let d2 = dx * dx + dy * dy;
                let mut rr = (packed & 0xff) as f32 * shade;
                let mut gg = ((packed >> 8) & 0xff) as f32 * shade;
                let mut bb = ((packed >> 16) & 0xff) as f32 * shade;
                if d2 > 0.865 {
                    // Borda clara do orbe.
                    let d = d2.sqrt();
                    let k = ((d - 0.93) / 0.07 * 0.35).clamp(0.0, 0.35);
                    rr += (255.0 - rr) * k;
                    gg += (255.0 - gg) * k;
                    bb += (255.0 - bb) * k;
                }
                let c = Color {
                    r: rr.min(255.0),
                    g: gg.min(255.0),
                    b: bb.min(255.0),
                    a: 255.0,
                };
                // Interior opaco: escrita direta quando não há recorte.
                if f.clip.is_none() {
                    let sx = x + f.ox;
                    let sy = y + f.oy;
                    if sx >= 0 && sy >= 0 && (sx as usize) < f.w && (sy as usize) < f.h {
                        let idx = sy as usize * f.stride + sx as usize;
                        if idx < f.buf.len() {
                            f.buf[idx] = pack(c);
                        }
                    }
                } else {
                    f.blend(x, y, c);
                }
            }
            // Borda suave.
            let mut edge = brand(0.5);
            edge.a = 110.0;
            f.blend(ix0 - 1, y, edge);
            f.blend(ix1, y, edge);
        }

        // Anéis orbitais em velocidades e sentidos diferentes.
        let speed = if state.status == Status::Agindo { 1.5 } else { 0.35 };
        f.arc(cx, cy, r * 1.07, r * 0.022, time * speed, 2.1, rgba(255, 255, 255, 150));
        f.arc(cx, cy, r * 1.07, r * 0.022, time * speed + 3.4, 1.2, {
            let mut c = color;
            c.a = 195.0;
            c
        });
        f.arc(cx, cy, r * 0.78, r * 0.016, -time * speed * 0.7, 1.6, rgba(255, 255, 255, 92));
        // Satélite no anel externo.
        let sat_ang = time * speed * 0.9 + 1.2;
        f.circle(
            cx + sat_ang.cos() * r * 1.07,
            cy + sat_ang.sin() * r * 1.07,
            r * 0.035,
            rgba(255, 255, 255, 220),
        );
        // Reflexo.
        f.glow(cx - r * 0.38, cy - r * 0.42, r * 0.55, rgba(255, 255, 255, 66));
    }

    fn icon(&mut self, f: &mut Frame, icon: Icon, cx: f32, cy: f32, size: f32, color: Color) {
        let u = size / 24.0;
        let wdt = 2.6 * u;
        match icon {
            Icon::Orb => {
                f.circle(cx, cy, 7.0 * u, color);
                f.arc(cx, cy, 10.5 * u, wdt, -0.7, 4.5, color);
                f.circle(cx - 2.5 * u, cy - 2.5 * u, 2.0 * u, rgba(255, 255, 255, 210));
            }
            Icon::List => {
                for (i, len) in [13.0, 9.0, 11.0].iter().enumerate() {
                    let y = cy + (i as f32 - 1.0) * 7.0 * u;
                    f.circle(cx - 8.0 * u, y, 1.9 * u, color);
                    f.line(cx - 3.0 * u, y, cx + (len - 6.0) * u, y, wdt, color);
                }
            }
            Icon::Sliders => {
                for (i, knob) in [-3.0, 4.0, -1.0].iter().enumerate() {
                    let y = cy + (i as f32 - 1.0) * 7.0 * u;
                    f.line(cx - 9.0 * u, y, cx + 9.0 * u, y, wdt, color);
                    f.circle(cx + knob * u, y, 3.4 * u, color);
                    f.circle(cx + knob * u, y, 1.5 * u, rgb(16, 18, 42));
                }
            }
            Icon::Open => {
                f.stroke_rounded(
                    Rect { x: cx - 8.0 * u, y: cy - 5.0 * u, w: 14.0 * u, h: 13.0 * u },
                    3.5 * u,
                    wdt,
                    color,
                );
                f.line(cx + 1.0 * u, cy - 9.0 * u, cx + 9.0 * u, cy - 9.0 * u, wdt, color);
                f.line(cx + 9.0 * u, cy - 9.0 * u, cx + 9.0 * u, cy - 1.0 * u, wdt, color);
                f.line(cx + 9.0 * u, cy - 9.0 * u, cx - 1.0 * u, cy + 1.0 * u, wdt, color);
            }
            Icon::Tap => {
                f.circle(cx, cy, 3.2 * u, color);
                f.arc(cx, cy, 7.5 * u, wdt, 0.0, std::f32::consts::TAU - 0.01, color);
                f.arc(cx, cy, 11.0 * u, wdt * 0.8, -2.4, 1.5, color);
                f.arc(cx, cy, 11.0 * u, wdt * 0.8, 0.7, 1.5, color);
            }
            Icon::Swipe => {
                f.line(cx, cy - 9.0 * u, cx, cy + 9.0 * u, wdt, color);
                f.line(cx - 5.0 * u, cy - 4.0 * u, cx, cy - 9.0 * u, wdt, color);
                f.line(cx + 5.0 * u, cy - 4.0 * u, cx, cy - 9.0 * u, wdt, color);
                f.line(cx - 5.0 * u, cy + 4.0 * u, cx, cy + 9.0 * u, wdt, color);
                f.line(cx + 5.0 * u, cy + 4.0 * u, cx, cy + 9.0 * u, wdt, color);
            }
            Icon::Write => {
                f.line(cx - 7.0 * u, cy + 7.0 * u, cx + 5.0 * u, cy - 5.0 * u, wdt + u, color);
                f.triangle(
                    (cx + 5.0 * u, cy - 5.0 * u),
                    (cx + 9.0 * u, cy - 9.0 * u),
                    (cx + 9.0 * u, cy - 1.0 * u),
                    color,
                );
                f.line(cx - 9.0 * u, cy + 10.0 * u, cx + 9.0 * u, cy + 10.0 * u, wdt, color);
            }
            Icon::Send => {
                f.triangle(
                    (cx - 9.0 * u, cy + 8.0 * u),
                    (cx + 10.0 * u, cy - 8.0 * u),
                    (cx + 2.0 * u, cy + 9.0 * u),
                    color,
                );
                f.line(cx - 9.0 * u, cy + 8.0 * u, cx + 2.0 * u, cy + 9.0 * u, wdt, color);
            }
            Icon::Back => {
                f.line(cx + 6.0 * u, cy - 8.0 * u, cx - 5.0 * u, cy, wdt + 0.4 * u, color);
                f.line(cx - 5.0 * u, cy, cx + 6.0 * u, cy + 8.0 * u, wdt + 0.4 * u, color);
            }
            Icon::Eye => {
                f.arc(cx, cy, 9.0 * u, wdt, 0.35, std::f32::consts::PI - 0.7, color);
                f.arc(cx, cy, 9.0 * u, wdt, std::f32::consts::PI + 0.35, std::f32::consts::PI - 0.7, color);
                f.circle(cx, cy, 3.4 * u, color);
            }
            Icon::Camera => {
                f.stroke_rounded(
                    Rect { x: cx - 10.0 * u, y: cy - 7.0 * u, w: 20.0 * u, h: 15.0 * u },
                    4.0 * u,
                    wdt,
                    color,
                );
                f.circle(cx, cy + 0.5 * u, 4.2 * u, color);
                f.line(cx - 4.0 * u, cy - 7.0 * u, cx - 2.0 * u, cy - 10.0 * u, wdt, color);
                f.line(cx - 2.0 * u, cy - 10.0 * u, cx + 3.0 * u, cy - 10.0 * u, wdt, color);
            }
            Icon::Clock => {
                f.arc(cx, cy, 9.5 * u, wdt, 0.0, std::f32::consts::TAU - 0.01, color);
                f.line(cx, cy, cx, cy - 5.5 * u, wdt, color);
                f.line(cx, cy, cx + 4.0 * u, cy + 2.0 * u, wdt, color);
            }
            Icon::Check => {
                f.line(cx - 7.0 * u, cy + 0.5 * u, cx - 2.0 * u, cy + 5.5 * u, wdt + 0.6 * u, color);
                f.line(cx - 2.0 * u, cy + 5.5 * u, cx + 8.0 * u, cy - 6.0 * u, wdt + 0.6 * u, color);
            }
            Icon::Alert => {
                f.line(cx, cy - 8.0 * u, cx, cy + 2.0 * u, wdt + 0.6 * u, color);
                f.circle(cx, cy + 7.0 * u, 2.0 * u, color);
            }
            Icon::Key => {
                f.arc(cx - 4.0 * u, cy - 2.0 * u, 6.0 * u, wdt, 0.0, std::f32::consts::TAU - 0.01, color);
                f.line(cx + 0.5 * u, cy + 2.5 * u, cx + 9.0 * u, cy + 9.0 * u, wdt, color);
                f.line(cx + 5.0 * u, cy + 6.0 * u, cx + 8.5 * u, cy + 3.0 * u, wdt, color);
            }
            Icon::Shield => {
                f.line(cx - 8.0 * u, cy - 7.0 * u, cx, cy - 10.0 * u, wdt, color);
                f.line(cx, cy - 10.0 * u, cx + 8.0 * u, cy - 7.0 * u, wdt, color);
                f.line(cx + 8.0 * u, cy - 7.0 * u, cx + 8.0 * u, cy + 1.0 * u, wdt, color);
                f.line(cx + 8.0 * u, cy + 1.0 * u, cx, cy + 10.0 * u, wdt, color);
                f.line(cx, cy + 10.0 * u, cx - 8.0 * u, cy + 1.0 * u, wdt, color);
                f.line(cx - 8.0 * u, cy + 1.0 * u, cx - 8.0 * u, cy - 7.0 * u, wdt, color);
                f.line(cx - 3.5 * u, cy, cx - 0.5 * u, cy + 3.5 * u, wdt, color);
                f.line(cx - 0.5 * u, cy + 3.5 * u, cx + 4.5 * u, cy - 3.5 * u, wdt, color);
            }
            Icon::Mic => {
                f.fill_rounded(
                    Rect { x: cx - 4.0 * u, y: cy - 10.0 * u, w: 8.0 * u, h: 14.0 * u },
                    4.0 * u,
                    color,
                );
                f.arc(cx, cy - 1.0 * u, 7.5 * u, wdt, 0.15, std::f32::consts::PI - 0.3, color);
                f.line(cx, cy + 6.5 * u, cx, cy + 10.0 * u, wdt, color);
                f.line(cx - 5.0 * u, cy + 10.0 * u, cx + 5.0 * u, cy + 10.0 * u, wdt, color);
            }
            Icon::Spark => {
                f.triangle(
                    (cx, cy - 10.0 * u),
                    (cx + 2.6 * u, cy - 2.6 * u),
                    (cx - 2.6 * u, cy - 2.6 * u),
                    color,
                );
                f.triangle(
                    (cx, cy + 10.0 * u),
                    (cx + 2.6 * u, cy + 2.6 * u),
                    (cx - 2.6 * u, cy + 2.6 * u),
                    color,
                );
                f.triangle(
                    (cx - 10.0 * u, cy),
                    (cx - 2.6 * u, cy + 2.6 * u),
                    (cx - 2.6 * u, cy - 2.6 * u),
                    color,
                );
                f.triangle(
                    (cx + 10.0 * u, cy),
                    (cx + 2.6 * u, cy + 2.6 * u),
                    (cx + 2.6 * u, cy - 2.6 * u),
                    color,
                );
            }
            Icon::Play => {
                f.triangle(
                    (cx - 5.0 * u, cy - 8.0 * u),
                    (cx - 5.0 * u, cy + 8.0 * u),
                    (cx + 8.0 * u, cy),
                    color,
                );
            }
        }
    }

    fn check_badge(&mut self, f: &mut Frame, cx: f32, cy: f32, r: f32, done: bool, s: f32) {
        if done {
            f.circle(cx, cy, r, rgba(52, 211, 153, 38));
            f.arc(cx, cy, r, 2.0 * s, 0.0, std::f32::consts::TAU - 0.01, rgba(52, 211, 153, 170));
            self.icon(f, Icon::Check, cx, cy, r * 1.25, GREEN);
        } else {
            f.circle(cx, cy, r, rgba(251, 191, 36, 32));
            f.arc(cx, cy, r, 2.0 * s, 0.0, std::f32::consts::TAU - 0.01, rgba(251, 191, 36, 180));
            self.icon(f, Icon::Alert, cx, cy, r * 1.15, AMBER);
        }
    }

    /// Cartão de vidro: sombra, fundo translúcido, borda luminosa e brilho no topo.
    fn glass_card(&mut self, f: &mut Frame, rect: Rect, radius: f32, s: f32) {
        // Sombra só na faixa de baixo e um preenchimento só: o desenho
        // antigo empilhava 3 camadas translúcidas do cartão inteiro.
        let shadow = Rect { y: rect.y + 10.0 * s, ..rect };
        f.stroke_rounded(shadow, radius, 16.0 * s, rgba(0, 0, 0, 52));
        f.fill_rounded(rect, radius, rgba(196, 188, 255, 22));
        f.stroke_rounded(rect, radius, 1.4 * s, rgba(255, 255, 255, 40));
        f.line(
            rect.x + radius,
            rect.y + 1.2 * s,
            rect.x + rect.w - radius,
            rect.y + 1.2 * s,
            1.6 * s,
            rgba(255, 255, 255, 56),
        );
    }

    fn pressed_rect(&self, rect: Rect, action: UiAction, state: &AppState) -> Rect {
        if state.pressed == Some(action) {
            let shrink_x = rect.w * 0.015;
            let shrink_y = rect.h * 0.04;
            Rect {
                x: rect.x + shrink_x,
                y: rect.y + shrink_y,
                w: rect.w - shrink_x * 2.0,
                h: rect.h - shrink_y * 2.0,
            }
        } else {
            rect
        }
    }

    /// Botão em pílula. Devolve nada; quem chama registra o toque.
    #[allow(clippy::too_many_arguments)]
    fn pill_button(
        &mut self,
        f: &mut Frame,
        rect: Rect,
        label: &str,
        icon: Option<Icon>,
        primary: bool,
        enabled: bool,
        action: UiAction,
        state: &AppState,
        s: f32,
    ) {
        let rect = self.pressed_rect(rect, action, state);
        let radius = rect.h / 2.0;
        if primary && enabled {
            f.gradient_rounded(rect, radius, 0.08, 0.92, 1.0);
        } else {
            f.fill_rounded(
                rect,
                radius,
                if enabled { rgba(255, 255, 255, 20) } else { rgba(255, 255, 255, 8) },
            );
            f.stroke_rounded(
                rect,
                radius,
                1.4 * s,
                if enabled { rgba(255, 255, 255, 52) } else { rgba(255, 255, 255, 22) },
            );
        }
        let color = if !enabled {
            FAINT
        } else if primary {
            rgb(255, 255, 255)
        } else {
            TEXT
        };
        let px = 21.0 * s;
        let label_w = self.measure(label, px, true);
        let icon_w = if icon.is_some() { 34.0 * s } else { 0.0 };
        let start_x = rect.x + (rect.w - label_w - icon_w) / 2.0;
        if let Some(icon) = icon {
            self.icon(f, icon, start_x + 12.0 * s, rect.y + rect.h / 2.0, 24.0 * s, color);
        }
        self.text(
            f,
            label,
            start_x + icon_w,
            rect.y + rect.h / 2.0 + px * 0.36,
            px,
            true,
            color,
        );
    }

    fn toggle(
        &mut self,
        f: &mut Frame,
        x: f32,
        cy: f32,
        on: bool,
        action: UiAction,
        state: &AppState,
        s: f32,
        hits: &mut Vec<Hit>,
    ) {
        let track = Rect { x, y: cy - 19.0 * s, w: 76.0 * s, h: 38.0 * s };
        let drawn = self.pressed_rect(track, action, state);
        if on {
            f.gradient_rounded(drawn, 19.0 * s, 0.05, 0.75, 1.0);
        } else {
            f.fill_rounded(drawn, 19.0 * s, rgba(255, 255, 255, 26));
            f.stroke_rounded(drawn, 19.0 * s, 1.4 * s, rgba(255, 255, 255, 44));
        }
        let knob_x = if on { drawn.x + drawn.w - 20.0 * s } else { drawn.x + 20.0 * s };
        f.circle(knob_x, cy + 2.0 * s, 14.5 * s, rgba(0, 0, 0, 70));
        f.circle(knob_x, cy, 14.5 * s, rgb(255, 255, 255));
        hits.push(Hit {
            rect: Rect { x: x - 14.0 * s, y: cy - 30.0 * s, w: 104.0 * s, h: 60.0 * s },
            action,
        });
    }
}

impl Renderer {
    /// Há animação viva que justifique redesenhar sem mudança de estado?
    pub fn animating(&self, state: &AppState) -> bool {
        state.session_active
            || state.confirmation.is_some()
            || (self.tab_visual - state.tab.index() as f32).abs() > 0.002
            || self.content_slide.abs() > 0.01
            || state.pressed.is_some()
    }

    /// Desenha a tela inteira e devolve as áreas tocáveis.
    pub fn draw(&mut self, f: &mut Frame, state: &AppState, time: f32) -> Vec<Hit> {
        let (w, h) = (f.w as f32, f.h as f32);
        // Escala pela menor dimensão: em tela baixa o desenho inteiro
        // cabe, em vez de o botão e a conversa se sobreporem.
        let s = (w / 720.0).min(h / 1600.0).max(0.35);
        self.background(f, time);

        // Animação de troca de aba: indicador desliza, conteúdo entra de lado.
        let target = state.tab.index() as f32;
        match self.tab_seen {
            None => {
                self.tab_visual = target;
                self.tab_seen = Some(state.tab.index());
            }
            Some(prev) if prev != state.tab.index() => {
                self.content_slide = if target > prev as f32 { 1.0 } else { -1.0 };
                self.tab_seen = Some(state.tab.index());
            }
            _ => {}
        }
        self.tab_visual += (target - self.tab_visual) * 0.22;
        if (target - self.tab_visual).abs() < 0.002 {
            self.tab_visual = target;
        }
        self.content_slide *= 0.84;

        let nav_h = 118.0 * s;
        let content_bottom = h - nav_h;
        let mut hits = Vec::new();

        f.set_offset_x(self.content_slide * 42.0 * s);
        match state.tab {
            Tab::Agente => self.tab_agente(f, state, time, s, content_bottom, &mut hits),
            Tab::Acoes => self.tab_acoes(f, state, s, content_bottom, &mut hits),
            Tab::Ajustes => self.tab_ajustes(f, state, s, content_bottom, &mut hits),
        }
        f.set_offset_x(0.0);
        f.clip = None;

        self.bottom_nav(f, state, s, nav_h, &mut hits);

        if let Some(conf) = &state.confirmation {
            let mut sheet_hits = Vec::new();
            self.confirmation_sheet(f, conf.title.clone(), conf.detail.clone(), s, &mut sheet_hits);
            return sheet_hits;
        }
        hits
    }

    fn header(&mut self, f: &mut Frame, state: &AppState, s: f32, pad: f32) {
        let top = 56.0 * s;
        self.icon(f, Icon::Orb, pad + 20.0 * s, top + 22.0 * s, 44.0 * s, VIOLET);
        self.text(f, "SkyRust", pad + 54.0 * s, top + 30.0 * s, 36.0 * s, true, TEXT);
        self.text(
            f,
            "seu celular, por voz",
            pad + 55.0 * s,
            top + 58.0 * s,
            20.0 * s,
            false,
            MUTED,
        );
        // Pílula de status.
        let label = state.status.label();
        let pill_w = self.measure(label, 20.0 * s, true) + 58.0 * s;
        let pill = Rect { x: f.w as f32 - pad - pill_w, y: top + 2.0 * s, w: pill_w, h: 42.0 * s };
        f.fill_rounded(pill, 21.0 * s, rgba(255, 255, 255, 18));
        f.stroke_rounded(pill, 21.0 * s, 1.4 * s, rgba(255, 255, 255, 38));
        f.circle(pill.x + 24.0 * s, pill.y + pill.h / 2.0, 6.0 * s, status_color(state.status));
        self.text(f, label, pill.x + 40.0 * s, pill.y + 29.0 * s, 20.0 * s, true, TEXT);
    }

    fn page_title(
        &mut self,
        f: &mut Frame,
        title: &str,
        subtitle: &str,
        s: f32,
        pad: f32,
    ) -> f32 {
        let top = 62.0 * s;
        self.text(f, title, pad, top + 42.0 * s, 44.0 * s, true, TEXT);
        let sub = self.ellipsize(subtitle, 22.0 * s, false, f.w as f32 - pad * 2.0);
        self.text(f, &sub, pad + 2.0 * s, top + 80.0 * s, 22.0 * s, false, MUTED);
        // Linha da marca sob o título.
        let line = Rect { x: pad + 2.0 * s, y: top + 98.0 * s, w: 72.0 * s, h: 5.0 * s };
        f.gradient_rounded(line, 2.5 * s, 0.0, 1.0, 1.0);
        top + 128.0 * s
    }

    fn bottom_nav(
        &mut self,
        f: &mut Frame,
        state: &AppState,
        s: f32,
        nav_h: f32,
        hits: &mut Vec<Hit>,
    ) {
        let (w, h) = (f.w as f32, f.h as f32);
        let bar = Rect { x: 0.0, y: h - nav_h, w, h: nav_h };
        f.fill_rounded(
            Rect { x: -20.0 * s, y: bar.y, w: w + 40.0 * s, h: nav_h + 30.0 * s },
            34.0 * s,
            rgba(10, 12, 32, 232),
        );
        f.line(0.0, bar.y + 1.0 * s, w, bar.y + 1.0 * s, 1.6 * s, rgba(255, 255, 255, 34));
        // Brilho da marca no topo da barra, seguindo a aba ativa.
        let item_w = w / 3.0;
        let glow_cx = item_w * (self.tab_visual + 0.5);
        f.glow(glow_cx, bar.y + 6.0 * s, item_w * 0.55, rgba(139, 92, 246, 66));

        let tabs = [
            (Icon::Orb, "Agente"),
            (Icon::List, "Ações"),
            (Icon::Sliders, "Ajustes"),
        ];
        // Indicador deslizante atrás do item ativo.
        let indicator = Rect {
            x: item_w * self.tab_visual + 26.0 * s,
            y: bar.y + 10.0 * s,
            w: item_w - 52.0 * s,
            h: 86.0 * s,
        };
        f.fill_rounded(indicator, 43.0 * s, rgba(139, 92, 246, 40));
        f.stroke_rounded(indicator, 43.0 * s, 1.4 * s, rgba(167, 139, 250, 90));

        for (i, (icon, label)) in tabs.iter().enumerate() {
            let cx = item_w * (i as f32 + 0.5);
            let active = state.tab.index() == i;
            let color = if active { brand(0.18 + i as f32 * 0.32) } else { MUTED };
            let lift = if active { -3.0 * s } else { 0.0 };
            self.icon(f, *icon, cx, bar.y + 40.0 * s + lift, 34.0 * s, color);
            self.text_centered(
                f,
                label,
                cx,
                bar.y + 80.0 * s + lift,
                20.0 * s,
                active,
                if active { TEXT } else { MUTED },
            );
            // Ponto de atenção: confirmação esperando na aba Ações.
            if i == 1 && state.confirmation.is_some() {
                f.circle(cx + 24.0 * s, bar.y + 26.0 * s, 7.0 * s, AMBER);
            }
            hits.push(Hit {
                rect: Rect { x: item_w * i as f32, y: bar.y, w: item_w, h: nav_h },
                action: UiAction::Aba(i as u8),
            });
        }
    }

    fn tab_agente(
        &mut self,
        f: &mut Frame,
        state: &AppState,
        time: f32,
        s: f32,
        content_bottom: f32,
        hits: &mut Vec<Hit>,
    ) {
        let w = f.w as f32;
        let pad = 36.0 * s;
        self.header(f, state, s, pad);

        // Orbe + status.
        let orb_cy = 316.0 * s;
        self.orb(f, state, w / 2.0, orb_cy, 116.0 * s, time);
        let status_y = orb_cy + 196.0 * s;
        let big = if state.session_active || state.status != Status::Pronto {
            state.status.label()
        } else if state.setup_complete() {
            "Pronto para mergulhar"
        } else {
            "Falta pouco"
        };
        self.text_centered(f, big, w / 2.0, status_y, 42.0 * s, true, TEXT);
        let detail = if !state.status_detail.is_empty() {
            state.status_detail.clone()
        } else if state.session_active {
            "Fale o que você quer fazer no celular".to_string()
        } else if state.setup_complete() {
            "Toque em Falar e peça qualquer coisa".to_string()
        } else {
            "Complete a preparação para começar".to_string()
        };
        let detail_lines = self.wrap(&detail, 22.0 * s, false, w - pad * 3.0);
        let mut dy = status_y + 38.0 * s;
        for line in detail_lines.iter().take(2) {
            self.text_centered(f, line, w / 2.0, dy, 22.0 * s, false, MUTED);
            dy += 30.0 * s;
        }

        // Botão principal fixo acima da navegação.
        let btn_h = 96.0 * s;
        let btn = Rect {
            x: pad,
            y: content_bottom - 22.0 * s - btn_h,
            w: w - pad * 2.0,
            h: btn_h,
        };

        let mut cursor = dy + 14.0 * s;
        if !state.setup_complete() && !state.session_active {
            cursor = self.prep_card(f, state, pad, cursor, s, hits);
        } else {
            cursor = self.quick_chips(f, state, pad, cursor, s, hits);
        }

        // Cartão de erro com tentar de novo, acima do botão.
        let mut conversa_bottom = btn.y - 18.0 * s;
        if state.status == Status::Erro && !state.session_active {
            let err_h = 118.0 * s;
            let err = Rect {
                x: pad,
                y: conversa_bottom - err_h,
                w: w - pad * 2.0,
                h: err_h,
            };
            f.fill_rounded(err, 28.0 * s, rgba(248, 113, 113, 26));
            f.stroke_rounded(err, 28.0 * s, 1.4 * s, rgba(248, 113, 113, 110));
            self.icon(f, Icon::Alert, err.x + 44.0 * s, err.y + err.h / 2.0, 36.0 * s, RED);
            let lines = self.wrap(&detail, 22.0 * s, false, err.w - 300.0 * s);
            let mut ly = err.y + 44.0 * s;
            for line in lines.iter().take(3) {
                self.text(f, line, err.x + 84.0 * s, ly, 22.0 * s, false, TEXT);
                ly += 30.0 * s;
            }
            let retry = Rect {
                x: err.x + err.w - 196.0 * s,
                y: err.y + err.h / 2.0 - 32.0 * s,
                w: 168.0 * s,
                h: 64.0 * s,
            };
            self.pill_button(
                f,
                retry,
                "Tentar de novo",
                None,
                true,
                true,
                UiAction::TentarDeNovo,
                state,
                s,
            );
            hits.push(Hit { rect: retry, action: UiAction::TentarDeNovo });
            conversa_bottom = err.y - 16.0 * s;
        }

        // Conversa em balões, com rolagem.
        let card = Rect {
            x: pad,
            y: cursor + 18.0 * s,
            w: w - pad * 2.0,
            h: (conversa_bottom - cursor - 18.0 * s).max(120.0 * s),
        };
        self.conversation_card(f, state, card, s);

        let enabled = state.setup_complete() || state.session_active;
        self.main_button(f, btn, state, enabled, s, time);
        if enabled {
            hits.push(Hit { rect: btn, action: UiAction::FalarParar });
        }
    }

    fn quick_chips(
        &mut self,
        f: &mut Frame,
        state: &AppState,
        pad: f32,
        y: f32,
        s: f32,
        hits: &mut Vec<Hit>,
    ) -> f32 {
        let w = f.w as f32;
        let chips = [
            (Icon::Open, "Abrir WhatsApp"),
            (Icon::Eye, "Resumir esta tela"),
            (Icon::Write, "Escrever mensagem"),
            (Icon::Play, "Abrir YouTube"),
        ];
        let gap = 14.0 * s;
        let chip_w = (w - pad * 2.0 - gap) / 2.0;
        let chip_h = 60.0 * s;
        for (i, (icon, label)) in chips.iter().enumerate() {
            let col = (i % 2) as f32;
            let row = (i / 2) as f32;
            let rect = Rect {
                x: pad + col * (chip_w + gap),
                y: y + row * (chip_h + gap),
                w: chip_w,
                h: chip_h,
            };
            let action = UiAction::ComandoRapido(i as u8);
            let drawn = self.pressed_rect(rect, action, state);
            f.fill_rounded(drawn, 30.0 * s, rgba(255, 255, 255, 16));
            f.stroke_rounded(drawn, 30.0 * s, 1.4 * s, rgba(255, 255, 255, 42));
            let color = brand(0.12 + i as f32 * 0.25);
            self.icon(f, *icon, drawn.x + 34.0 * s, drawn.y + chip_h / 2.0, 27.0 * s, color);
            self.text(
                f,
                label,
                drawn.x + 60.0 * s,
                drawn.y + chip_h / 2.0 + 8.0 * s,
                22.0 * s,
                true,
                TEXT,
            );
            hits.push(Hit { rect, action });
        }
        y + chip_h * 2.0 + gap
    }

    fn prep_card(
        &mut self,
        f: &mut Frame,
        state: &AppState,
        pad: f32,
        y: f32,
        s: f32,
        hits: &mut Vec<Hit>,
    ) -> f32 {
        let w = f.w as f32;
        let rows = [
            (
                Icon::Key,
                "Chave da Gemini",
                if state.has_key { "Salva neste celular" } else { "Cole sua chave grátis" },
                state.has_key,
            ),
            (
                Icon::Shield,
                "Shizuku",
                state.shizuku.detail(),
                state.shizuku == ShizukuState::Pronto,
            ),
            (
                Icon::Mic,
                "Microfone",
                if state.mic_on { "Permitido" } else { "Para ouvir você falando" },
                state.mic_on,
            ),
        ];
        let row_h = 82.0 * s;
        let card = Rect {
            x: pad,
            y,
            w: w - pad * 2.0,
            h: row_h * 3.0 + 92.0 * s,
        };
        self.glass_card(f, card, 32.0 * s, s);
        let mut ry = card.y + 14.0 * s;
        for (icon, title, sub, done) in rows {
            f.circle(card.x + 50.0 * s, ry + row_h / 2.0, 30.0 * s, rgba(255, 255, 255, 16));
            self.icon(
                f,
                icon,
                card.x + 50.0 * s,
                ry + row_h / 2.0,
                34.0 * s,
                if done { GREEN } else { AMBER },
            );
            self.text(f, title, card.x + 98.0 * s, ry + 38.0 * s, 26.0 * s, true, TEXT);
            let sub = self.ellipsize(sub, 21.0 * s, false, card.w - 210.0 * s);
            self.text(f, &sub, card.x + 98.0 * s, ry + 68.0 * s, 21.0 * s, false, MUTED);
            self.check_badge(f, card.x + card.w - 48.0 * s, ry + row_h / 2.0, 21.0 * s, done, s);
            ry += row_h;
        }
        let btn = Rect {
            x: card.x + 24.0 * s,
            y: ry + 2.0 * s,
            w: card.w - 48.0 * s,
            h: 64.0 * s,
        };
        self.pill_button(
            f,
            btn,
            "Completar preparação",
            Some(Icon::Spark),
            true,
            true,
            UiAction::IrAjustes,
            state,
            s,
        );
        hits.push(Hit { rect: btn, action: UiAction::IrAjustes });
        card.y + card.h
    }

    fn conversation_card(&mut self, f: &mut Frame, state: &AppState, card: Rect, s: f32) {
        self.glass_card(f, card, 32.0 * s, s);
        self.text(f, "C O N V E R S A", card.x + 28.0 * s, card.y + 42.0 * s, 18.0 * s, true, FAINT);
        if !state.current_app.is_empty() {
            let label = self.ellipsize(&state.current_app, 19.0 * s, true, 240.0 * s);
            let pill_w = self.measure(&label, 19.0 * s, true) + 36.0 * s;
            let pill = Rect {
                x: card.x + card.w - 24.0 * s - pill_w,
                y: card.y + 16.0 * s,
                w: pill_w,
                h: 36.0 * s,
            };
            f.fill_rounded(pill, 18.0 * s, rgba(34, 211, 238, 26));
            f.stroke_rounded(pill, 18.0 * s, 1.2 * s, rgba(34, 211, 238, 90));
            self.text_centered(f, &label, pill.x + pill_w / 2.0, pill.y + 25.0 * s, 19.0 * s, true, CYAN);
        }

        let inner = Rect {
            x: card.x + 20.0 * s,
            y: card.y + 60.0 * s,
            w: card.w - 40.0 * s,
            h: card.h - 82.0 * s,
        };
        if !state.mostrar_transcricao {
            self.icon(f, Icon::Eye, card.x + card.w / 2.0, inner.y + 64.0 * s, 44.0 * s, FAINT);
            self.text_centered(
                f,
                "Transcrição desligada nos Ajustes",
                card.x + card.w / 2.0,
                inner.y + 118.0 * s,
                22.0 * s,
                false,
                MUTED,
            );
            return;
        }
        if state.transcript.is_empty() {
            self.icon(f, Icon::Spark, card.x + card.w / 2.0, inner.y + 58.0 * s, 42.0 * s, VIOLET);
            self.text_centered(
                f,
                "Peça por voz ou toque num comando rápido",
                card.x + card.w / 2.0,
                inner.y + 112.0 * s,
                22.0 * s,
                false,
                MUTED,
            );
            self.text_centered(
                f,
                "“abre o WhatsApp e escreve pro João: chego às sete”",
                card.x + card.w / 2.0,
                inner.y + 146.0 * s,
                21.0 * s,
                false,
                FAINT,
            );
            return;
        }

        // Mede os balões para rolar até o fim por padrão. O layout fica
        // em cache: quebrar o texto de novo a cada quadro era desperdício.
        let bubble_max_w = inner.w * 0.82;
        let mut key: u64 = 0xcbf2_9ce4_8422_2325;
        let mut mix = |bytes: &[u8]| {
            for b in bytes {
                key ^= *b as u64;
                key = key.wrapping_mul(0x0000_0100_0000_01b3);
            }
        };
        mix(&(bubble_max_w as i32).to_le_bytes());
        for (is_user, text) in &state.transcript {
            mix(&[*is_user as u8]);
            mix(text.as_bytes());
        }
        let (blocks, total_h) = match &self.conversa_cache {
            Some((cached_key, blocks, total_h)) if *cached_key == key => {
                (blocks.clone(), *total_h)
            }
            _ => {
                let mut blocks: Vec<(bool, Vec<String>, f32)> = Vec::new();
                let mut total_h = 0.0;
                for (is_user, text) in &state.transcript {
                    let lines = self.wrap(text, 24.0 * s, false, bubble_max_w - 40.0 * s);
                    let h = 34.0 * s + lines.len() as f32 * 32.0 * s + 16.0 * s;
                    total_h += h + 14.0 * s;
                    blocks.push((*is_user, lines, h));
                }
                self.conversa_cache = Some((key, blocks.clone(), total_h));
                (blocks, total_h)
            }
        };
        let max_scroll = (total_h - inner.h).max(0.0);
        let scroll = max_scroll - state.scroll_conversa.clamp(0.0, max_scroll);

        f.clip = Some(inner);
        let mut y = inner.y - scroll;
        for (is_user, lines, h) in &blocks {
            let text_w = lines
                .iter()
                .map(|l| self.measure(l, 24.0 * s, false))
                .fold(0.0f32, f32::max);
            let bubble_w = (text_w + 44.0 * s).min(bubble_max_w);
            let bubble = if *is_user {
                Rect { x: inner.x + inner.w - bubble_w, y, w: bubble_w, h: *h }
            } else {
                Rect { x: inner.x, y, w: bubble_w, h: *h }
            };
            if *is_user {
                f.fill_rounded(bubble, 24.0 * s, rgba(34, 211, 238, 34));
                f.stroke_rounded(bubble, 24.0 * s, 1.3 * s, rgba(34, 211, 238, 90));
            } else {
                f.fill_rounded(bubble, 24.0 * s, rgba(232, 121, 249, 26));
                f.stroke_rounded(bubble, 24.0 * s, 1.3 * s, rgba(232, 121, 249, 80));
            }
            let (who, color) = if *is_user { ("Você", CYAN) } else { ("SkyRust", MAGENTA) };
            self.text(f, who, bubble.x + 22.0 * s, bubble.y + 30.0 * s, 19.0 * s, true, color);
            let mut ly = bubble.y + 62.0 * s;
            for line in lines {
                self.text(f, line, bubble.x + 22.0 * s, ly, 24.0 * s, false, TEXT);
                ly += 32.0 * s;
            }
            y += h + 14.0 * s;
        }
        f.clip = None;
        // Rodapé com a última ação, para o cartão não ficar vazio.
        if let Some(last) = state.actions.last() {
            let footer_y = card.y + card.h - 66.0 * s;
            f.line(
                card.x + 28.0 * s,
                footer_y,
                card.x + card.w - 28.0 * s,
                footer_y,
                1.3 * s,
                rgba(255, 255, 255, 30),
            );
            let color = match last.result {
                ActionResult::Ok => GREEN,
                ActionResult::Aguardando => AMBER,
                ActionResult::Erro => RED,
            };
            self.icon(f, action_icon(last.kind), card.x + 48.0 * s, footer_y + 34.0 * s, 28.0 * s, color);
            let title = self.ellipsize(&last.title, 21.0 * s, true, card.w - 220.0 * s);
            self.text(f, &title, card.x + 76.0 * s, footer_y + 42.0 * s, 21.0 * s, true, TEXT);
            if !last.time_label.is_empty() {
                let tw = self.measure(&last.time_label, 19.0 * s, true);
                self.text(
                    f,
                    &last.time_label,
                    card.x + card.w - 28.0 * s - tw,
                    footer_y + 42.0 * s,
                    19.0 * s,
                    true,
                    FAINT,
                );
            }
        }
    }

    fn main_button(
        &mut self,
        f: &mut Frame,
        btn: Rect,
        state: &AppState,
        enabled: bool,
        s: f32,
        time: f32,
    ) {
        let drawn = self.pressed_rect(btn, UiAction::FalarParar, state);
        if enabled {
            f.glow(
                drawn.x + drawn.w / 2.0,
                drawn.y + drawn.h + 4.0 * s,
                drawn.w * 0.32,
                if state.session_active {
                    rgba(232, 121, 249, 76)
                } else {
                    rgba(99, 102, 241, 86)
                },
            );
            if state.session_active {
                // Gradiente quente para parar.
                let radius = drawn.h / 2.0;
                f.gradient_rounded(drawn, radius, 0.55, 1.0, 1.0);
            } else {
                f.gradient_rounded(drawn, drawn.h / 2.0, 0.0, 1.0, 1.0);
                // Brilho atravessando o botão.
                let shine_x = drawn.x + ((time * 0.16) % 1.5 - 0.25) * drawn.w;
                f.glow(shine_x, drawn.y + drawn.h / 2.0, 64.0 * s, rgba(255, 255, 255, 36));
            }
        } else {
            f.fill_rounded(drawn, drawn.h / 2.0, rgb(36, 42, 72));
            f.stroke_rounded(drawn, drawn.h / 2.0, 1.4 * s, rgba(255, 255, 255, 30));
        }
        let label = if state.session_active { "Parar" } else { "Falar" };
        let label_w = self.measure(label, 34.0 * s, true);
        let cx = drawn.x + drawn.w / 2.0;
        let cy = drawn.y + drawn.h / 2.0;
        let icon_x = cx - label_w / 2.0 - 30.0 * s;
        let color = if enabled { rgb(255, 255, 255) } else { MUTED };
        if state.session_active {
            f.fill_rounded(
                Rect { x: icon_x - 13.0 * s, y: cy - 13.0 * s, w: 26.0 * s, h: 26.0 * s },
                7.0 * s,
                color,
            );
        } else {
            self.icon(f, Icon::Mic, icon_x, cy, 40.0 * s, color);
        }
        self.text(f, label, cx - label_w / 2.0 + 16.0 * s, cy + 12.0 * s, 34.0 * s, true, color);
    }
}

fn action_icon(kind: ActionKind) -> Icon {
    match kind {
        ActionKind::Abrir => Icon::Open,
        ActionKind::Tocar => Icon::Tap,
        ActionKind::Deslizar => Icon::Swipe,
        ActionKind::Escrever => Icon::Write,
        ActionKind::Enviar => Icon::Send,
        ActionKind::Voltar => Icon::Back,
        ActionKind::Olhar => Icon::Eye,
        ActionKind::Print => Icon::Camera,
        ActionKind::Esperar => Icon::Clock,
        ActionKind::Sistema => Icon::Spark,
    }
}

impl Renderer {
    fn tab_acoes(
        &mut self,
        f: &mut Frame,
        state: &AppState,
        s: f32,
        content_bottom: f32,
        _hits: &mut Vec<Hit>,
    ) {
        let w = f.w as f32;
        let pad = 36.0 * s;
        let mut y = self.page_title(
            f,
            "Ações",
            "Tudo que o SkyRust fez neste celular",
            s,
            pad,
        );

        // Resumo real da sessão de uso.
        let total = state.actions.len();
        let ok_count = state
            .actions
            .iter()
            .filter(|a| a.result == ActionResult::Ok)
            .count();
        let waiting = state
            .actions
            .iter()
            .filter(|a| a.result == ActionResult::Aguardando)
            .count();
        let summary = Rect { x: pad, y, w: w - pad * 2.0, h: 92.0 * s };
        self.glass_card(f, summary, 28.0 * s, s);
        let stats = [
            (format!("{total}"), "ações"),
            (format!("{ok_count}"), "concluídas"),
            (format!("{waiting}"), "aguardando você"),
        ];
        for (i, (num, label)) in stats.iter().enumerate() {
            let cx = summary.x + summary.w * (i as f32 + 0.5) / 3.0;
            if i > 0 {
                f.line(
                    summary.x + summary.w * i as f32 / 3.0,
                    summary.y + 20.0 * s,
                    summary.x + summary.w * i as f32 / 3.0,
                    summary.y + summary.h - 20.0 * s,
                    1.4 * s,
                    rgba(255, 255, 255, 30),
                );
            }
            self.text_centered(f, num, cx, summary.y + 46.0 * s, 34.0 * s, true, brand(0.15 + i as f32 * 0.35));
            self.text_centered(f, label, cx, summary.y + 76.0 * s, 19.0 * s, false, MUTED);
        }
        y += summary.h + 24.0 * s;

        let viewport = Rect {
            x: pad,
            y,
            w: w - pad * 2.0,
            h: content_bottom - y - 18.0 * s,
        };
        if state.actions.is_empty() {
            let cx = w / 2.0;
            let cy = viewport.y + 210.0 * s;
            f.glow(cx, cy, 190.0 * s, rgba(139, 92, 246, 44));
            f.arc(cx, cy, 92.0 * s, 2.4 * s, -0.6, 4.6, rgba(167, 139, 250, 150));
            self.icon(f, Icon::List, cx, cy, 74.0 * s, VIOLET);
            self.text_centered(f, "Nenhuma ação ainda", cx, cy + 158.0 * s, 32.0 * s, true, TEXT);
            let lines = self.wrap(
                "Quando você pedir algo por voz, cada passo aparece aqui com horário, detalhe e resultado.",
                23.0 * s,
                false,
                w - pad * 4.0,
            );
            let mut ly = cy + 202.0 * s;
            for line in lines {
                self.text_centered(f, &line, cx, ly, 23.0 * s, false, MUTED);
                ly += 34.0 * s;
            }
            return;
        }

        // Linha do tempo, mais recente primeiro, com rolagem.
        let row_h = 104.0 * s;
        let gap = 14.0 * s;
        let total_h = state.actions.len() as f32 * (row_h + gap);
        let max_scroll = (total_h - viewport.h).max(0.0);
        let scroll = state.scroll_acoes.clamp(0.0, max_scroll);
        f.clip = Some(viewport);
        let rail_x = viewport.x + 34.0 * s;
        f.line(
            rail_x,
            viewport.y - scroll + 20.0 * s,
            rail_x,
            viewport.y - scroll + total_h - 40.0 * s,
            2.4 * s,
            rgba(139, 92, 246, 70),
        );
        let mut ry = viewport.y - scroll;
        for entry in state.actions.iter().rev() {
            if ry + row_h > viewport.y - 10.0 * s && ry < viewport.y + viewport.h + 10.0 * s {
                let card = Rect {
                    x: viewport.x + 74.0 * s,
                    y: ry,
                    w: viewport.w - 74.0 * s,
                    h: row_h,
                };
                self.glass_card(f, card, 26.0 * s, s);
                let (result_color, result_label) = match entry.result {
                    ActionResult::Ok => (GREEN, "Feito"),
                    ActionResult::Aguardando => (AMBER, "Aguardando você"),
                    ActionResult::Erro => (RED, "Não deu"),
                };
                // Nó da linha do tempo.
                f.circle(rail_x, ry + row_h / 2.0, 30.0 * s, rgba(16, 18, 44, 255));
                let mut ring = result_color;
                ring.a = 190.0;
                f.arc(rail_x, ry + row_h / 2.0, 30.0 * s, 2.2 * s, 0.0, std::f32::consts::TAU - 0.01, ring);
                self.icon(
                    f,
                    action_icon(entry.kind),
                    rail_x,
                    ry + row_h / 2.0,
                    32.0 * s,
                    result_color,
                );
                let title = self.ellipsize(&entry.title, 25.0 * s, true, card.w - 190.0 * s);
                self.text(f, &title, card.x + 26.0 * s, ry + 42.0 * s, 25.0 * s, true, TEXT);
                let detail = self.ellipsize(&entry.detail, 21.0 * s, false, card.w - 52.0 * s);
                self.text(f, &detail, card.x + 26.0 * s, ry + 76.0 * s, 21.0 * s, false, MUTED);
                if !entry.time_label.is_empty() {
                    let tw = self.measure(&entry.time_label, 20.0 * s, true);
                    self.text(
                        f,
                        &entry.time_label,
                        card.x + card.w - 24.0 * s - tw,
                        ry + 42.0 * s,
                        20.0 * s,
                        true,
                        FAINT,
                    );
                }
                // Chip do resultado.
                let chip_w = self.measure(result_label, 18.0 * s, true) + 30.0 * s;
                let chip = Rect {
                    x: card.x + card.w - 24.0 * s - chip_w,
                    y: ry + row_h - 46.0 * s,
                    w: chip_w,
                    h: 32.0 * s,
                };
                let mut chip_bg = result_color;
                chip_bg.a = 34.0;
                f.fill_rounded(chip, 16.0 * s, chip_bg);
                self.text_centered(
                    f,
                    result_label,
                    chip.x + chip_w / 2.0,
                    chip.y + 23.0 * s,
                    18.0 * s,
                    true,
                    result_color,
                );
            }
            ry += row_h + gap;
        }
        f.clip = None;
    }

    fn setting_card_header(
        &mut self,
        f: &mut Frame,
        card: Rect,
        icon: Icon,
        icon_color: Color,
        title: &str,
        sub: &str,
        done: Option<bool>,
        s: f32,
    ) {
        f.circle(card.x + 52.0 * s, card.y + 54.0 * s, 32.0 * s, rgba(255, 255, 255, 16));
        self.icon(f, icon, card.x + 52.0 * s, card.y + 54.0 * s, 36.0 * s, icon_color);
        self.text(f, title, card.x + 102.0 * s, card.y + 48.0 * s, 27.0 * s, true, TEXT);
        let sub = self.ellipsize(sub, 21.0 * s, false, card.w - 220.0 * s);
        self.text(f, &sub, card.x + 102.0 * s, card.y + 80.0 * s, 21.0 * s, false, MUTED);
        if let Some(done) = done {
            self.check_badge(f, card.x + card.w - 50.0 * s, card.y + 54.0 * s, 22.0 * s, done, s);
        }
    }

    fn tab_ajustes(
        &mut self,
        f: &mut Frame,
        state: &AppState,
        s: f32,
        content_bottom: f32,
        hits: &mut Vec<Hit>,
    ) {
        let w = f.w as f32;
        let pad = 36.0 * s;
        let start_y = self.page_title(
            f,
            "Ajustes",
            "Chave, Shizuku, microfone e preferências",
            s,
            pad,
        );
        let viewport = Rect {
            x: 0.0,
            y: start_y,
            w,
            h: content_bottom - start_y - 14.0 * s,
        };

        // Altura total do conteúdo para limitar a rolagem.
        let warn_h = if state.confirmar_antes_enviar { 0.0 } else { 86.0 * s };
        let mic_h = if state.mic_on { 118.0 * s } else { 150.0 * s };
        let content_h = 196.0 * s + 196.0 * s + mic_h + (330.0 * s + warn_h) + 170.0 * s
            + 4.0 * 20.0 * s + 30.0 * s;
        let max_scroll = (content_h - viewport.h).max(0.0);
        let scroll = state.scroll_ajustes.clamp(0.0, max_scroll);

        let mut local_hits: Vec<Hit> = Vec::new();
        f.clip = Some(viewport);
        let mut y = start_y - scroll;
        let card_w = w - pad * 2.0;

        // 1) Chave da Gemini.
        let card = Rect { x: pad, y, w: card_w, h: 196.0 * s };
        self.glass_card(f, card, 32.0 * s, s);
        self.setting_card_header(
            f,
            card,
            Icon::Key,
            CYAN,
            "Chave da Gemini",
            &if state.has_key {
                format!("Salva neste celular {}", state.key_masked)
            } else {
                "Cole sua chave grátis do AI Studio".to_string()
            },
            Some(state.has_key),
            s,
        );
        let btn_y = card.y + 116.0 * s;
        let third = (card.w - 48.0 * s - 24.0 * s) / 3.0;
        let buttons = [
            ("Colar chave", UiAction::ColarChave, true, true),
            ("Pegar grátis", UiAction::PegarChave, false, true),
            ("Apagar", UiAction::ApagarChave, false, state.has_key),
        ];
        for (i, (label, action, primary, enabled)) in buttons.iter().enumerate() {
            let rect = Rect {
                x: card.x + 24.0 * s + i as f32 * (third + 12.0 * s),
                y: btn_y,
                w: third,
                h: 60.0 * s,
            };
            self.pill_button(f, rect, label, None, *primary, *enabled, *action, state, s);
            if *enabled {
                local_hits.push(Hit { rect, action: *action });
            }
        }
        y += card.h + 20.0 * s;

        // 2) Shizuku.
        let card = Rect { x: pad, y, w: card_w, h: 196.0 * s };
        self.glass_card(f, card, 32.0 * s, s);
        self.setting_card_header(
            f,
            card,
            Icon::Shield,
            VIOLET,
            state.shizuku.label(),
            state.shizuku.detail(),
            Some(state.shizuku == ShizukuState::Pronto),
            s,
        );
        let btn_y = card.y + 116.0 * s;
        let half = (card.w - 48.0 * s - 12.0 * s) / 2.0;
        let can_permit = state.shizuku == ShizukuState::SemPermissao;
        let can_open = state.shizuku != ShizukuState::NaoInstalado;
        let permit = Rect { x: card.x + 24.0 * s, y: btn_y, w: half, h: 60.0 * s };
        self.pill_button(
            f,
            permit,
            "Permitir Shizuku",
            Some(Icon::Check),
            true,
            can_permit,
            UiAction::ShizukuPermitir,
            state,
            s,
        );
        if can_permit {
            local_hits.push(Hit { rect: permit, action: UiAction::ShizukuPermitir });
        }
        let open = Rect {
            x: card.x + 24.0 * s + half + 12.0 * s,
            y: btn_y,
            w: half,
            h: 60.0 * s,
        };
        self.pill_button(
            f,
            open,
            "Abrir Shizuku",
            Some(Icon::Open),
            false,
            can_open,
            UiAction::ShizukuAbrir,
            state,
            s,
        );
        if can_open {
            local_hits.push(Hit { rect: open, action: UiAction::ShizukuAbrir });
        }
        y += card.h + 20.0 * s;

        // 3) Microfone.
        let card = Rect { x: pad, y, w: card_w, h: mic_h };
        self.glass_card(f, card, 32.0 * s, s);
        self.setting_card_header(
            f,
            card,
            Icon::Mic,
            MAGENTA,
            "Microfone",
            if state.mic_on { "Permitido" } else { "Para ouvir você falando" },
            Some(state.mic_on),
            s,
        );
        if !state.mic_on {
            let btn = Rect {
                x: card.x + card.w - 216.0 * s,
                y: card.y + 78.0 * s,
                w: 192.0 * s,
                h: 56.0 * s,
            };
            self.pill_button(f, btn, "Permitir", None, true, true, UiAction::Microfone, state, s);
            local_hits.push(Hit { rect: btn, action: UiAction::Microfone });
        }
        y += card.h + 20.0 * s;

        // 4) Preferências.
        let pref_h = 330.0 * s + warn_h;
        let card = Rect { x: pad, y, w: card_w, h: pref_h };
        self.glass_card(f, card, 32.0 * s, s);
        self.text(f, "Preferências", card.x + 28.0 * s, card.y + 48.0 * s, 27.0 * s, true, TEXT);
        let mut ry = card.y + 92.0 * s;
        // Confirmar antes de enviar.
        self.text(
            f,
            "Confirmar antes de enviar",
            card.x + 28.0 * s,
            ry + 8.0 * s,
            24.0 * s,
            true,
            TEXT,
        );
        self.text(
            f,
            "Ela lê a mensagem e espera seu sim",
            card.x + 28.0 * s,
            ry + 40.0 * s,
            20.0 * s,
            false,
            MUTED,
        );
        self.toggle(
            f,
            card.x + card.w - 104.0 * s,
            ry + 14.0 * s,
            state.confirmar_antes_enviar,
            UiAction::ToggleConfirmar,
            state,
            s,
            &mut local_hits,
        );
        ry += 76.0 * s;
        if !state.confirmar_antes_enviar {
            let warn = Rect {
                x: card.x + 24.0 * s,
                y: ry,
                w: card.w - 48.0 * s,
                h: 74.0 * s,
            };
            f.fill_rounded(warn, 22.0 * s, rgba(251, 191, 36, 28));
            f.stroke_rounded(warn, 22.0 * s, 1.3 * s, rgba(251, 191, 36, 110));
            self.icon(f, Icon::Alert, warn.x + 36.0 * s, warn.y + warn.h / 2.0, 30.0 * s, AMBER);
            let lines = self.wrap(
                "Sem confirmação, ela envia direto. Apagar e comprar continuam pedindo seu sim.",
                20.0 * s,
                false,
                warn.w - 96.0 * s,
            );
            let mut ly = warn.y + 32.0 * s;
            for line in lines.iter().take(2) {
                self.text(f, line, warn.x + 66.0 * s, ly, 20.0 * s, false, TEXT);
                ly += 27.0 * s;
            }
            ry += warn_h;
        }
        // Velocidade do deslize.
        self.text(f, "Velocidade do deslize", card.x + 28.0 * s, ry + 8.0 * s, 24.0 * s, true, TEXT);
        ry += 30.0 * s;
        let seg = Rect {
            x: card.x + 24.0 * s,
            y: ry,
            w: card.w - 48.0 * s,
            h: 58.0 * s,
        };
        f.fill_rounded(seg, 29.0 * s, rgba(255, 255, 255, 14));
        f.stroke_rounded(seg, 29.0 * s, 1.3 * s, rgba(255, 255, 255, 36));
        let seg_w = seg.w / 3.0;
        for i in 0..3u8 {
            let item = Rect {
                x: seg.x + seg_w * i as f32 + 5.0 * s,
                y: seg.y + 5.0 * s,
                w: seg_w - 10.0 * s,
                h: seg.h - 10.0 * s,
            };
            let selected = state.velocidade.index() == i;
            if selected {
                f.gradient_rounded(item, item.h / 2.0, 0.1, 0.85, 1.0);
            }
            let label = ["Lenta", "Normal", "Rápida"][i as usize];
            self.text_centered(
                f,
                label,
                item.x + item.w / 2.0,
                item.y + item.h / 2.0 + 8.0 * s,
                22.0 * s,
                true,
                if selected { rgb(255, 255, 255) } else { MUTED },
            );
            local_hits.push(Hit {
                rect: Rect { x: seg.x + seg_w * i as f32, y: seg.y, w: seg_w, h: seg.h },
                action: UiAction::Velocidade(i),
            });
        }
        ry += 88.0 * s;
        // Mostrar transcrição.
        self.text(f, "Mostrar transcrição", card.x + 28.0 * s, ry + 8.0 * s, 24.0 * s, true, TEXT);
        self.text(
            f,
            "Balões da conversa na aba Agente",
            card.x + 28.0 * s,
            ry + 40.0 * s,
            20.0 * s,
            false,
            MUTED,
        );
        self.toggle(
            f,
            card.x + card.w - 104.0 * s,
            ry + 14.0 * s,
            state.mostrar_transcricao,
            UiAction::ToggleTranscricao,
            state,
            s,
            &mut local_hits,
        );
        y += card.h + 20.0 * s;

        // 5) Sobre.
        let card = Rect { x: pad, y, w: card_w, h: 170.0 * s };
        self.glass_card(f, card, 32.0 * s, s);
        self.icon(f, Icon::Orb, card.x + 52.0 * s, card.y + 52.0 * s, 40.0 * s, VIOLET);
        self.text(f, "SkyRust 2.0.2", card.x + 92.0 * s, card.y + 48.0 * s, 26.0 * s, true, TEXT);
        let lines = [
            "Controle pelo Shizuku, sem acessibilidade.",
            "Sua chave fica só neste celular.",
            "O comportamento da IA mora no PROMPT.md embutido.",
        ];
        let mut ly = card.y + 92.0 * s;
        for line in lines {
            self.text(f, line, card.x + 28.0 * s, ly, 21.0 * s, false, MUTED);
            ly += 30.0 * s;
        }

        f.clip = None;
        // Só toques dentro da área visível respondem.
        for hit in local_hits {
            if hit.rect.y + hit.rect.h > viewport.y && hit.rect.y < viewport.y + viewport.h {
                hits.push(hit);
            }
        }
    }

    fn confirmation_sheet(
        &mut self,
        f: &mut Frame,
        title: String,
        detail: String,
        s: f32,
        hits: &mut Vec<Hit>,
    ) {
        let (w, h) = (f.w as f32, f.h as f32);
        for y in 0..f.h {
            f.span(0, f.w as i32, y as i32, rgba(2, 4, 14, 150));
        }
        let sheet_h = 430.0 * s;
        let sheet = Rect { x: 24.0 * s, y: h - sheet_h - 28.0 * s, w: w - 48.0 * s, h: sheet_h };
        f.fill_rounded(sheet, 40.0 * s, rgb(18, 20, 44));
        f.stroke_rounded(sheet, 40.0 * s, 1.6 * s, rgba(232, 121, 249, 100));
        f.fill_rounded(
            Rect { x: w / 2.0 - 34.0 * s, y: sheet.y + 18.0 * s, w: 68.0 * s, h: 7.0 * s },
            3.5 * s,
            rgba(255, 255, 255, 60),
        );
        f.circle(sheet.x + 58.0 * s, sheet.y + 92.0 * s, 30.0 * s, rgba(251, 191, 36, 36));
        self.icon(f, Icon::Alert, sheet.x + 58.0 * s, sheet.y + 92.0 * s, 36.0 * s, AMBER);
        let title = self.ellipsize(&title, 32.0 * s, true, sheet.w - 150.0 * s);
        self.text(f, &title, sheet.x + 104.0 * s, sheet.y + 104.0 * s, 32.0 * s, true, TEXT);
        let lines = self.wrap(&detail, 25.0 * s, false, sheet.w - 72.0 * s);
        let mut y = sheet.y + 150.0 * s;
        for line in lines.iter().take(4) {
            self.text(f, line, sheet.x + 36.0 * s, y + 26.0 * s, 25.0 * s, false, MUTED);
            y += 36.0 * s;
        }
        let btn_y = sheet.y + sheet.h - 128.0 * s;
        let cancel = Rect {
            x: sheet.x + 32.0 * s,
            y: btn_y,
            w: (sheet.w - 84.0 * s) / 2.0,
            h: 88.0 * s,
        };
        let confirm = Rect {
            x: cancel.x + cancel.w + 20.0 * s,
            y: btn_y,
            w: cancel.w,
            h: 88.0 * s,
        };
        f.fill_rounded(cancel, 44.0 * s, rgba(255, 255, 255, 18));
        f.stroke_rounded(cancel, 44.0 * s, 1.4 * s, rgba(255, 255, 255, 48));
        self.text_centered(f, "Cancelar", cancel.x + cancel.w / 2.0, btn_y + 56.0 * s, 28.0 * s, true, TEXT);
        f.gradient_rounded(confirm, 44.0 * s, 0.35, 1.0, 1.0);
        self.text_centered(f, "Confirmar", confirm.x + confirm.w / 2.0, btn_y + 56.0 * s, 28.0 * s, true, rgb(255, 255, 255));
        hits.push(Hit { rect: cancel, action: UiAction::ConfirmarNao });
        hits.push(Hit { rect: confirm, action: UiAction::ConfirmarSim });
    }
}
