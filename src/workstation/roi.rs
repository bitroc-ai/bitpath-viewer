use super::volume::{Point, Volume};
#[derive(Clone, Copy)]
pub struct Region {
    pub center: Point,
    pub u: Point,
    pub v: Point,
    pub radii: [f32; 2],
}
impl Region {
    pub fn mean(&self, vol: &Volume) -> Option<f64> {
        let [a, b] = self.radii;
        if a <= 0. || b <= 0. {
            return None;
        }
        let nx = ((2. * a / vol.grid.pitch(self.u)).ceil() as usize).clamp(1, 512);
        let ny = ((2. * b / vol.grid.pitch(self.v)).ceil() as usize).clamp(1, 512);
        let mut sum = 0.;
        let mut n = 0;
        for i in 0..nx {
            for j in 0..ny {
                let x = 2. * (i as f32 + 0.5) / nx as f32 - 1.;
                let y = 2. * (j as f32 + 0.5) / ny as f32 - 1.;
                if x * x + y * y <= 1.
                    && let Some(val) = vol.sample(self.center + self.u * (a * x) + self.v * (b * y))
                {
                    sum += f64::from(val);
                    n += 1
                }
            }
        }
        (n > 0).then(|| sum / f64::from(n))
    }
}
