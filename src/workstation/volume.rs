use crate::{
    dicom::{Decoder, Stack, VoiFunction, Window},
    i18n::Text,
};
use anyhow::{Context, Result, ensure};
use std::{
    ops::{Add, Mul, Sub},
    sync::Arc,
};

#[derive(Clone, Copy, Default, Debug, PartialEq)]
pub struct Point(pub [f32; 3]);
pub const X: Point = Point([1., 0., 0.]);
pub const Y: Point = Point([0., 1., 0.]);
pub const Z: Point = Point([0., 0., 1.]);
impl Add for Point {
    type Output = Self;
    fn add(self, b: Self) -> Self {
        Point(std::array::from_fn(|i| self.0[i] + b.0[i]))
    }
}
impl Sub for Point {
    type Output = Self;
    fn sub(self, b: Self) -> Self {
        self + b * (-1.)
    }
}
impl Mul<f32> for Point {
    type Output = Self;
    fn mul(self, b: f32) -> Self {
        Point(self.0.map(|x| x * b))
    }
}
impl From<[f64; 3]> for Point {
    fn from(a: [f64; 3]) -> Self {
        Self(a.map(|x| x as f32))
    }
}
impl Point {
    pub fn dot(self, b: Self) -> f32 {
        (0..3).map(|i| self.0[i] * b.0[i]).sum()
    }
    pub fn cross(self, b: Self) -> Self {
        let [x, y, z] = self.0;
        let [i, j, k] = b.0;
        Self([y * k - z * j, z * i - x * k, x * j - y * i])
    }
    pub fn norm(self) -> f32 {
        self.dot(self).sqrt()
    }
    pub fn unit(self) -> Self {
        self * (1. / self.norm())
    }
    pub fn rotate(self, axis: Self, angle: f32) -> Self {
        self * angle.cos()
            + axis.cross(self) * angle.sin()
            + axis * (axis.dot(self) * (1. - angle.cos()))
    }
    pub fn uniform(self, w: f32) -> [f32; 4] {
        [self.0[0], self.0[1], self.0[2], w]
    }
}

#[derive(Clone)]
pub struct Grid {
    pub spatial: bool,
    pub calibrated: bool,
    pub origin: Point,
    pub steps: [Point; 3],
    inverse: [Point; 3],
    pub dims: [usize; 3],
    pub reference: Option<Arc<str>>,
}
impl Grid {
    pub fn from_stack(s: &Stack, w: usize, h: usize) -> Result<Self> {
        ensure!(
            !s.is_reference,
            Text::pair(
                "参考图仅供二维浏览",
                "Reference images are available in the original view"
            )
        );
        let missing_geometry = || {
            Text::pair(
                "缺少切层的患者位置或方向",
                "Missing slice position or orientation",
            )
        };
        ensure!(
            s.frames.len() >= 2,
            Text::pair("重建至少需要两层影像", "At least two slices are required")
        );
        let first = &s.frames[0];
        let g = first.geometry.context(missing_geometry())?;
        let spacing = first.patient_spacing.context(Text::pair(
            "缺少患者像素间距",
            "Missing patient pixel spacing",
        ))?;
        let origin = Point::from(g.position);
        let n = s.frames.len();
        let step = (Point::from(
            s.frames[n - 1]
                .geometry
                .context(missing_geometry())?
                .position,
        ) - origin)
            * (1. / (n - 1) as f32);
        let u = Point::from(g.row) * spacing[1] as f32;
        let v = Point::from(g.col) * spacing[0] as f32;
        let det = u.cross(v).dot(step);
        ensure!(
            det > 0.000001,
            Text::pair(
                "切层位置重叠或排列方向异常",
                "Overlapping slice positions or invalid slice order"
            )
        );
        // Reject duplicate positions, gaps and irregular steps. A regular gantry tilt is affine.
        let tolerance = (step.norm() * 0.02).clamp(0.001, 0.1);
        for (i, f) in s.frames.iter().enumerate() {
            let geo = f.geometry.context(missing_geometry())?;
            ensure!(
                f.reference == first.reference
                    && f.patient_spacing.is_some_and(|p| p
                        .iter()
                        .zip(spacing)
                        .all(|(a, b)| (a - b).abs() < 0.0001))
                    && (Point::from(geo.row) - Point::from(g.row)).norm() < 0.0002
                    && (Point::from(geo.col) - Point::from(g.col)).norm() < 0.0002
                    && (Point::from(geo.position) - (origin + step * i as f32)).norm() <= tolerance,
                Text::pair(
                    "切层的参考坐标系、方向或间距不一致",
                    "Inconsistent slice reference frame, orientation or spacing"
                )
            );
        }
        Ok(Self {
            spatial: true,
            calibrated: true,
            origin,
            steps: [u, v, step],
            inverse: [
                v.cross(step) * (1. / det),
                step.cross(u) * (1. / det),
                u.cross(v) * (1. / det),
            ],
            dims: [w, h, n],
            reference: first.reference.clone(),
        })
    }
    // Native-plane preview and comparison use this index space. It cannot authorize
    // a patient-space link, orientation label, or volumetric reconstruction.
    fn native_stack(s: &Stack, w: usize, h: usize) -> Self {
        let first = &s.frames[0];
        let spacing = first
            .patient_spacing
            .filter(|v| s.frames.iter().all(|f| f.patient_spacing == Some(*v)));
        let [dy, dx] = spacing
            .or(first.spacing)
            .unwrap_or([1., 1.])
            .map(|x| x as f32);
        Self {
            origin: Point::default(),
            steps: [X * dx, Y * dy, Z],
            inverse: [X * (1. / dx), Y * (1. / dy), Z],
            dims: [w, h, s.frames.len()],
            reference: None,
            spatial: false,
            calibrated: spacing.is_some(),
        }
    }
    pub fn vector(&self, d: Point) -> Point {
        Point(self.inverse.map(|r| r.dot(d)))
    }
    pub fn voxel(&self, p: Point) -> Point {
        self.vector(p - self.origin)
    }
    pub fn world(&self, p: Point) -> Point {
        self.origin + self.steps[0] * p.0[0] + self.steps[1] * p.0[1] + self.steps[2] * p.0[2]
    }
    pub fn center(&self) -> Point {
        self.world(Point(self.dims.map(|n| (n - 1) as f32 * 0.5)))
    }
    pub fn contains(&self, p: Point) -> bool {
        self.voxel(p)
            .0
            .iter()
            .zip(self.dims)
            .all(|(&v, n)| v >= -0.001 && v <= (n - 1) as f32 + 0.001)
    }
    pub fn span(&self, axis: Point) -> f32 {
        (0..3)
            .map(|i| self.steps[i].dot(axis).abs() * self.dims[i] as f32)
            .sum()
    }
    pub fn pitch(&self, axis: Point) -> f32 {
        1. / self.vector(axis).norm()
    }
    pub fn shares(&self, b: &Grid) -> bool {
        self.reference.is_some() && self.reference == b.reference
    }
    pub fn snap(&self, p: Point) -> Option<Point> {
        if !self.contains(p) {
            return None;
        }
        let mut q = self.voxel(p);
        q.0[2] = q.0[2].round();
        Some(self.world(q))
    }
}

pub struct Volume {
    pub reconstruction_error: Option<anyhow::Error>,
    pub grid: Grid,
    pub data: Vec<f32>,
    pub window: Window,
    pub invert: bool,
    pub units: Option<String>,
    pub range: [f32; 2],
}
impl Volume {
    pub fn load(s: &Stack, cancel: impl Fn() -> bool) -> Result<Self> {
        let mut dec = Decoder::default();
        let mut frames = s.frames.iter();
        let first = dec.decode(frames.next().context("Empty stack")?)?;
        let (w, h) = (first.width as usize, first.height as usize);
        let (grid, reconstruction_error) = match Grid::from_stack(s, w, h) {
            Ok(grid) => (grid, None),
            Err(e) => (Grid::native_stack(s, w, h), Some(e)),
        };
        let size = grid
            .dims
            .into_iter()
            .try_fold(1usize, usize::checked_mul)
            .context("Volume dimensions overflow")?;
        ensure!(
            size <= 192 * 1024 * 1024,
            Text::pair(
                "体数据超出单卷 768 MiB 预算",
                "Volume exceeds the 768 MiB per-volume limit"
            )
        );
        let mut data = first.pixels;
        data.try_reserve_exact(size - data.len())?;
        let mut range = first.range;
        for f in frames {
            ensure!(!cancel(), "Cancelled");
            let d = dec.decode(f)?;
            ensure!(
                (d.width, d.height, d.invert, &d.units)
                    == (first.width, first.height, first.invert, &first.units),
                Text::pair(
                    "层间尺寸、极性或单位不一致",
                    "Inconsistent dimensions, polarity or units within stack"
                )
            );
            range[0] = range[0].min(d.range[0]);
            range[1] = range[1].max(d.range[1]);
            data.extend_from_slice(&d.pixels);
        }
        let mut window = first.default_window;
        if window.function == VoiFunction::Lookup {
            window.center = (range[0] + range[1]) * 0.5;
            window.width = (range[1] - range[0]).max(1.);
        }
        Ok(Self {
            reconstruction_error,
            grid,
            data,
            window,
            invert: first.invert,
            units: first.units,
            range,
        })
    }
    pub fn surface_level(&self) -> f32 {
        if self.units.as_deref() == Some("HU") {
            return 250.0_f32.clamp(self.range[0], self.range[1]);
        }
        // MR signal has no modality-wide threshold. Use the bright tail of this acquisition.
        let mut values: Vec<_> = self
            .data
            .iter()
            .step_by((self.data.len() / 32000).max(1))
            .copied()
            .filter(|v| v.is_finite())
            .collect();
        let index = values.len().saturating_sub(1) * 985 / 1000;
        if values.is_empty() {
            self.window.center
        } else {
            *values.select_nth_unstable_by(index, f32::total_cmp).1
        }
    }
    pub fn sample(&self, p: Point) -> Option<f32> {
        self.sample_voxel(self.grid.voxel(p))
    }
    pub fn sample_voxel(&self, p: Point) -> Option<f32> {
        let d = self.grid.dims;
        let q = p.0;
        if (0..3).any(|i| q[i] < -0.001 || q[i] > (d[i] - 1) as f32 + 0.001) {
            return None;
        }
        let q = std::array::from_fn::<_, 3, _>(|i| q[i].clamp(0., (d[i] - 1) as f32));
        let base = q.map(|v| v.floor() as usize);
        let frac = std::array::from_fn::<_, 3, _>(|i| q[i] - base[i] as f32);
        let mut sum = 0.;
        let mut weight = 0.;
        for mask in 0..8 {
            let mut at = base;
            let mut w = 1.;
            for axis in 0..3 {
                if mask & (1 << axis) != 0 {
                    at[axis] = (at[axis] + 1).min(d[axis] - 1);
                    w *= frac[axis]
                } else {
                    w *= 1. - frac[axis]
                }
            }
            let v = self.data[(at[2] * d[1] + at[1]) * d[0] + at[0]];
            if v.is_finite() {
                sum += v * w;
                weight += w
            }
        }
        (weight > 0.0001).then(|| sum / weight)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn sheared_voxel_coordinates_trilinear_sampling_and_padding() {
        let grid = Grid {
            origin: Point([10., -11., 12.]),
            steps: [X * 2., Y, Z * 3. + X],
            inverse: [X * 0.5 - Z * (1. / 6.), Y, Z * (1. / 3.)],
            dims: [2, 2, 2],
            reference: None,
            calibrated: true,
            spatial: true,
        };
        let center = grid.center();
        assert!((grid.voxel(center) - Point([0.5; 3])).norm() < 1e-5);
        assert!(!grid.shares(&grid));
        let mut vol = Volume {
            reconstruction_error: None,
            grid,
            data: (0..8).map(|v| v as f32).collect(),
            window: Window {
                center: 3.,
                width: 8.,
                function: VoiFunction::Linear,
            },
            invert: false,
            units: None,
            range: [0., 7.],
        };
        assert!((vol.sample(center).unwrap() - 3.5).abs() < 1e-5);
        vol.data[0] = f32::NAN;
        assert!((vol.sample(center).unwrap() - 4.).abs() < 1e-5);
        assert!(vol.sample(vol.grid.origin).is_none());
        assert!(vol.sample_voxel(Point([1.1, 0., 0.])).is_none());
    }
}
