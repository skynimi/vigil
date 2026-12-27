#[derive(Clone, Debug)]
pub struct Detection {
    pub bbox: [f32; 4],
    pub class: usize,
    pub score: f32,
    pub id: u64,
}
pub fn iou(a: [f32; 4], b: [f32; 4]) -> f32 {
    let area = |r: [f32; 4]| (r[2] - r[0]).max(0.) * (r[3] - r[1]).max(0.);
    let inter = area([
        a[0].max(b[0]),
        a[1].max(b[1]),
        a[2].min(b[2]),
        a[3].min(b[3]),
    ]);
    inter / (area(a) + area(b) - inter).max(f32::EPSILON)
}

struct Track {
    last: Detection,
    velocity: [f32; 2],
    missed: u8,
}
#[derive(Default)]
pub struct Tracker {
    next: u64,
    tracks: Vec<Track>,
    pairs: Vec<(f32, usize, usize)>,
}
impl Tracker {
    pub fn update(&mut self, objects: &mut [Detection]) {
        self.pairs.clear();
        for (i, t) in self.tracks.iter_mut().enumerate() {
            t.missed += 1;
            let mut predicted = t.last.bbox;
            for (k, p) in predicted.iter_mut().enumerate() {
                *p += t.velocity[k % 2] * t.missed as f32
            }
            for (j, d) in objects.iter_mut().enumerate() {
                if d.class != t.last.class {
                    continue;
                }
                let affinity = iou(predicted, d.bbox).max(iou(t.last.bbox, d.bbox) * 0.8);
                if affinity > 0.22 {
                    self.pairs.push((affinity, i, j));
                }
            }
        }
        self.pairs.sort_unstable_by(|a, b| b.0.total_cmp(&a.0));
        for &(_, i, j) in &self.pairs {
            let t = &mut self.tracks[i];
            let d = &mut objects[j];
            if t.missed == 0 || d.id != 0 {
                continue;
            }
            for k in 0..2 {
                let delta = (d.bbox[k] + d.bbox[k + 2] - t.last.bbox[k] - t.last.bbox[k + 2]) * 0.5;
                t.velocity[k] = 0.45 * t.velocity[k] + 0.55 * delta / t.missed as f32;
            }
            // Dampen subpixel jitter only. Large jumps retain the measured box.
            for (v, old) in d.bbox.iter_mut().zip(t.last.bbox) {
                if (*v - old).abs() < 3. {
                    *v = 0.8 * *v + 0.2 * old;
                }
            }
            d.id = t.last.id;
            t.last = d.clone();
            t.missed = 0;
        }
        self.tracks.retain(|t| t.missed <= 8);
        for d in objects.iter_mut().filter(|d| d.id == 0) {
            self.next += 1;
            d.id = self.next;
            self.tracks.push(Track {
                last: d.clone(),
                velocity: [0.; 2],
                missed: 0,
            });
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    fn obj(x: f32, class: usize) -> Detection {
        Detection {
            bbox: [x, 0., x + 20., 20.],
            score: 0.9,
            class,
            id: 0,
        }
    }
    #[test]
    fn overlap() {
        let a = obj(0., 0).bbox;
        assert_eq!(iou(a, a), 1.);
        assert_eq!(iou(a, obj(21., 0).bbox), 0.);
        assert!((iou(a, obj(10., 0).bbox) - 1. / 3.).abs() < 1e-5)
    }
    #[test]
    fn assignment_and_expiry() {
        let mut t = Tracker::default();
        let mut a = [obj(0., 0), obj(60., 0)];
        t.update(&mut a);
        t.update(&mut []);
        let mut b = [obj(61., 0), obj(1., 0), obj(1., 1), obj(3., 0)];
        t.update(&mut b);
        assert_eq!(b[0].id, a[1].id);
        assert_eq!(b[1].id, a[0].id);
        assert_ne!(b[2].id, b[1].id);
        assert_ne!(b[3].id, b[1].id);
        for _ in 0..9 {
            t.update(&mut [])
        }
        let mut c = [obj(0., 0)];
        t.update(&mut c);
        assert_ne!(c[0].id, a[0].id);
    }
}
