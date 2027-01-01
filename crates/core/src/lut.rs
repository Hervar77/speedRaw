/// Converts colors through a table with even steps per axis, for the profile of the monitor or a print.
#[derive(Debug, Clone, PartialEq)]
pub struct Lut {
    size: usize,
    /// Red runs fastest, then green, then blue. The fourth value is free for something else about the
    /// color, the layout is that of the GPU.
    values: Vec<[f32; 4]>,
}

impl Lut {
    /// `None` if the number of values does not match.
    pub fn new(size: usize, values: Vec<[f32; 3]>) -> Option<Self> {
        Self::with_fourth(size, values.into_iter().map(|[r, g, b]| [r, g, b, 0.0]).collect())
    }

    pub fn with_fourth(size: usize, values: Vec<[f32; 4]>) -> Option<Self> {
        let valid = size >= 2 && values.len() == size * size * size;
        valid.then_some(Self { size, values })
    }

    pub fn size(&self) -> usize {
        self.size
    }

    pub fn values(&self) -> &[[f32; 4]] {
        &self.values
    }

    pub fn apply(&self, color: [f32; 3]) -> [f32; 3] {
        let [r, g, b, _] = self.look_up(color);
        [r, g, b]
    }

    /// All four values.
    pub fn look_up(&self, color: [f32; 3]) -> [f32; 4] {
        let last = self.size - 1;
        let at = color.map(|v| v.clamp(0.0, 1.0) * last as f32);
        let low = at.map(|v| v as usize);
        let high = low.map(|v| (v + 1).min(last));
        let t: [f32; 3] = std::array::from_fn(|i| at[i] - low[i] as f32);
        let value = |r: usize, g: usize, b: usize| self.values[(b * self.size + g) * self.size + r];
        std::array::from_fn(|c| {
            let mix = |a: f32, b: f32, t: f32| a + (b - a) * t;
            let row = |g: usize, b: usize| mix(value(low[0], g, b)[c], value(high[0], g, b)[c], t[0]);
            let plane = |b: usize| mix(row(low[1], b), row(high[1], b), t[1]);
            mix(plane(low[2]), plane(high[2]), t[2])
        })
    }

    /// Converts 8-bit RGBA in place.
    pub fn apply_rgba8(&self, data: &mut [u8]) {
        for p in data.as_chunks_mut::<4>().0 {
            let color = self.apply([p[0], p[1], p[2]].map(|v| f32::from(v) / 255.0));
            (0..3).for_each(|c| p[c] = (color[c].clamp(0.0, 1.0) * 255.0 + 0.5) as u8);
        }
    }
}
