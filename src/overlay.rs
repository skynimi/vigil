use crate::{H, W, track::Detection, vision::CLASSES};
use ab_glyph::{Font, FontRef, ScaleFont, point};
pub fn color(class: usize) -> [u8; 3] {
    [
        [72, 237, 191],
        [123, 182, 255],
        [255, 193, 102],
        [210, 158, 255],
        [255, 125, 144],
        [196, 238, 107],
    ][class % 6]
}
fn rect(rgb: &mut [u8], x: usize, y: usize, w: usize, h: usize, c: [u8; 3]) {
    for row in y..(y + h).min(H) {
        for p in rgb[(row * W + x) * 3..(row * W + (x + w).min(W)) * 3]
            .as_chunks_mut::<3>()
            .0
        {
            p.copy_from_slice(&c)
        }
    }
}
pub struct Overlay {
    font: FontRef<'static>,
}
// Prefer the upper edge, shifting along it to avoid covering nearby labels.
fn label_position([x, y, r, b]: [usize; 4], width: usize, taken: &[[usize; 4]]) -> (usize, usize) {
    let left = x.min(W - width);
    let top = y.saturating_sub(26);
    for row in [
        top,
        b.min(H - 26),
        y.min(H - 26),
        b.saturating_sub(26),
        top.saturating_sub(29),
    ] {
        let offsets = [left, r.saturating_sub(width)].into_iter().chain(
            taken
                .iter()
                .flat_map(|t| [t[2] + 3, t[0].saturating_sub(width + 3)]),
        );
        for l in offsets {
            if l + width > W || l >= r || l + width <= x {
                continue;
            }
            if taken.iter().all(|p| {
                p[2] + 2 <= l || l + width + 2 <= p[0] || p[3] + 2 <= row || row + 28 <= p[1]
            }) {
                return (l, row);
            }
        }
    }
    (left, top)
}
impl Overlay {
    pub fn new() -> Self {
        Self {
            font: FontRef::try_from_slice(epaint_default_fonts::HACK_REGULAR).unwrap(),
        }
    }
    pub fn paint(&self, rgb: &mut [u8], objects: &[Detection]) {
        let font = self.font.as_scaled(20.);
        for o in objects.iter().rev() {
            let [x, y, r, b] = o.bbox.map(|v| v as usize);
            let c = color(o.class);
            rect(rgb, x, y, r - x, 3, c);
            rect(rgb, x, b.saturating_sub(3), r - x, 3, c);
            rect(rgb, x, y, 3, b - y, c);
            rect(rgb, r.saturating_sub(3), y, 3, b - y, c);
        }
        let mut taken = Vec::with_capacity(objects.len());
        for o in objects {
            let c = color(o.class);
            let text = format!("{} #{} {:.0}%", CLASSES[o.class], o.id, o.score * 100.);
            let width =
                (font.h_advance(font.glyph_id('0')) * text.len() as f32).ceil() as usize + 14;
            let (left, top) = label_position(o.bbox.map(|v| v as usize), width, &taken);
            taken.push([left, top, left + width, top + 26]);
            rect(rgb, left, top, width, 26, c);
            let mut pen = point((left + 7) as f32, (top + 19) as f32);
            for ch in text.chars() {
                let id = font.glyph_id(ch);
                if let Some(g) = self
                    .font
                    .outline_glyph(id.with_scale_and_position(20., pen))
                {
                    let min = g.px_bounds().min;
                    g.draw(|dx, dy, a| {
                        let (xx, yy) = (min.x as usize + dx as usize, min.y as usize + dy as usize);
                        if xx < W && yy < H {
                            let i = (yy * W + xx) * 3;
                            for p in &mut rgb[i..i + 3] {
                                *p = (*p as f32 * (1. - a) + 12. * a) as u8;
                            }
                        }
                    });
                }
                pen.x += font.h_advance(id);
            }
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn neighbor_labels_stay_separate() {
        let p = label_position([515, 265, 598, 572], 148, &[[402, 238, 550, 264]]);
        assert!(p.0 >= 552 || p.1 >= 266);
        let p = label_position([1270, 0, 1280, 720], 148, &[]);
        assert_eq!(p, (1132, 0));
    }
}
