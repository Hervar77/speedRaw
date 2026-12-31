//! Decides which photo each part of the panorama comes from.
//!
//! The border between two photos runs where both look the same. It goes around whatever has moved, so
//! that nothing is cut in half or appears twice.

/// Small version of the panorama as one photo sees it.
pub struct View {
    /// Brightness-corrected color, `None` where the photo shows nothing.
    pub pixels: Vec<Option<[f32; 3]>>,
}

pub const NOBODY: u8 = u8::MAX;
/// Stands for "must not be cut".
const FIRM: i32 = 1 << 28;

/// Flow through a grid, by Dinic. Nodes are the pixels in question, `[right, down]` their edges.
struct Flow {
    /// For each edge its target, what still fits through, and where the edge back is.
    edges: Vec<(u32, i32)>,
    first: Vec<Vec<u32>>,
}

impl Flow {
    fn new(nodes: usize) -> Self {
        Self { edges: Vec::new(), first: vec![Vec::new(); nodes] }
    }

    fn connect(&mut self, a: usize, b: usize, there: i32, back: i32) {
        self.first[a].push(self.edges.len() as u32);
        self.edges.push((b as u32, there));
        self.first[b].push(self.edges.len() as u32);
        self.edges.push((a as u32, back));
    }

    /// Nodes that stay on the side of `source` after the cheapest cut.
    fn cut(&mut self, source: usize, sink: usize) -> Vec<bool> {
        let nodes = self.first.len();
        loop {
            let mut level = vec![u32::MAX; nodes];
            level[source] = 0;
            let mut queue = std::collections::VecDeque::from([source]);
            while let Some(v) = queue.pop_front() {
                for e in &self.first[v] {
                    let (to, room) = self.edges[*e as usize];
                    if room > 0 && level[to as usize] == u32::MAX {
                        level[to as usize] = level[v] + 1;
                        queue.push_back(to as usize);
                    }
                }
            }
            if level[sink] == u32::MAX {
                return level.into_iter().map(|l| l != u32::MAX).collect();
            }
            let mut next = vec![0usize; nodes];
            // One way after another, without recursion because they can be long.
            let mut way: Vec<u32> = Vec::new();
            let mut at = source;
            loop {
                if at == sink {
                    let room = way.iter().map(|e| self.edges[*e as usize].1).min().unwrap_or(0);
                    let mut keep = way.len();
                    for (i, e) in way.iter().enumerate() {
                        self.edges[*e as usize].1 -= room;
                        self.edges[*e as usize ^ 1].1 += room;
                        if self.edges[*e as usize].1 == 0 {
                            keep = keep.min(i);
                        }
                    }
                    // Continue where the first edge is full.
                    at = self.edges[way[keep] as usize ^ 1].0 as usize;
                    way.truncate(keep);
                    continue;
                }
                let step = self.first[at][next[at]..].iter().position(|e| {
                    let (to, room) = self.edges[*e as usize];
                    room > 0 && level[to as usize] == level[at] + 1
                });
                match step {
                    Some(skip) => {
                        next[at] += skip;
                        let e = self.first[at][next[at]];
                        way.push(e);
                        at = self.edges[e as usize].0 as usize;
                    }
                    None => {
                        level[at] = u32::MAX;
                        let Some(e) = way.pop() else { break };
                        at = self.edges[e as usize ^ 1].0 as usize;
                        next[at] += 1;
                    }
                }
            }
        }
    }
}

fn difference(a: &[f32; 3], b: &[f32; 3]) -> f32 {
    // In stops, so that dark and bright areas count the same.
    (0..3).map(|c| ((a[c].max(0.0) + 0.003) / (b[c].max(0.0) + 0.003)).log2().abs()).fold(0.0, f32::max)
}

/// Number of the photo for every pixel. `order` starts with the photo in the middle.
pub fn labels(width: usize, height: usize, views: &[View], order: &[usize]) -> Vec<u8> {
    let count = width * height;
    let mut labels = vec![NOBODY; count];
    let mut shown: Vec<Option<[f32; 3]>> = vec![None; count];
    for &photo in order {
        let new = &views[photo].pixels;
        let mut node = vec![u32::MAX; count];
        let mut nodes = Vec::new();
        for i in 0..count {
            if shown[i].is_some() && new[i].is_some() {
                node[i] = nodes.len() as u32;
                nodes.push(i);
            }
        }
        let neighbors = |i: usize| {
            let (x, y) = (i % width, i / width);
            [
                (x > 0).then(|| i - 1),
                (x + 1 < width).then(|| i + 1),
                (y > 0).then(|| i - width),
                (y + 1 < height).then(|| i + width),
            ]
        };
        let (source, sink) = (nodes.len(), nodes.len() + 1);
        let mut flow = Flow::new(nodes.len() + 2);
        let price: Vec<f32> = nodes
            .iter()
            .map(|i| match (&shown[*i], &new[*i]) {
                (Some(a), Some(b)) => difference(a, b).min(4.0),
                _ => 0.0,
            })
            .collect();
        let (mut old_side, mut new_side) = (false, false);
        for (n, &i) in nodes.iter().enumerate() {
            let (mut keeps, mut takes) = (false, false);
            for j in neighbors(i).into_iter().flatten() {
                match (shown[j].is_some(), new[j].is_some()) {
                    (true, false) => keeps = true,
                    (false, true) => takes = true,
                    (true, true) if j > i => {
                        let m = node[j] as usize;
                        // Squared, so that many small differences are better than a large one.
                        let cost = 8.0 + 600.0 * (price[n] * price[n] + price[m] * price[m]);
                        flow.connect(n, m, cost as i32, cost as i32);
                    }
                    _ => {}
                }
            }
            // Next to both sides it does not matter.
            if keeps && !takes {
                flow.connect(source, n, FIRM, 0);
                old_side = true;
            } else if takes && !keeps {
                flow.connect(n, sink, FIRM, 0);
                new_side = true;
            }
        }
        let keep = match (old_side, new_side) {
            (true, true) => flow.cut(source, sink),
            // Shows nothing new, or everything there was before.
            _ => vec![true; nodes.len() + 2],
        };
        for i in 0..count {
            let take = match node[i] {
                u32::MAX => new[i].is_some(),
                n => !keep[n as usize],
            };
            if take {
                (labels[i], shown[i]) = (photo as u8, new[i]);
            }
        }
    }
    labels
}

/// The largest rectangle without gaps: left, top, width and height.
pub fn largest(width: usize, height: usize, filled: impl Fn(usize) -> bool) -> [usize; 4] {
    let mut heights = vec![0usize; width + 1];
    let (mut best, mut area) = ([0, 0, 0, 0], 0);
    for y in 0..height {
        for (x, h) in heights[..width].iter_mut().enumerate() {
            *h = if filled(y * width + x) { *h + 1 } else { 0 };
        }
        // Columns of rising height that are still open, with where they begin.
        let mut open: Vec<(usize, usize)> = Vec::new();
        for (x, &h) in heights.iter().enumerate() {
            let mut start = x;
            while let Some(&(left, high)) = open.last().filter(|o| o.1 >= h) {
                if high * (x - left) > area {
                    area = high * (x - left);
                    best = [left, y + 1 - high, x - left, high];
                }
                start = left;
                open.pop();
            }
            open.push((start, h));
        }
    }
    best
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_border_goes_around_what_has_moved() {
        // Both photos show a gray wall, the second one also a person in the middle of the overlap.
        let (w, h) = (60, 30);
        let view = |from: usize, to: usize, person: bool| View {
            pixels: (0..w * h)
                .map(|i| {
                    let (x, y) = (i % w, i / w);
                    let hit = person && (24..34).contains(&x) && y > 8;
                    (from..to).contains(&x).then_some(if hit { [0.02; 3] } else { [0.3; 3] })
                })
                .collect(),
        };
        let labels = labels(w, h, &[view(0, 40, false), view(20, 60, true)], &[0, 1]);
        for y in 0..h {
            let row = &labels[y * w..][..w];
            assert!(row[..20].iter().all(|l| *l == 0) && row[40..].iter().all(|l| *l == 1));
        }
        // The person is there completely or not at all.
        let person: Vec<u8> = (9..h).flat_map(|y| labels[y * w + 25..y * w + 33].to_vec()).collect();
        assert!(person.iter().all(|l| *l == person[0]), "{person:?}");
    }

    #[test]
    fn the_largest_rectangle_is_found() {
        let picture = ["..####..", ".######.", "########", ".######.", "..###..."].concat();
        let picture = picture.as_bytes();
        assert_eq!(largest(8, 5, |i| picture[i] == b'#'), [1, 1, 6, 3]);
        assert_eq!(largest(8, 5, |_| false)[2], 0);
        assert_eq!(largest(8, 5, |_| true), [0, 0, 8, 5]);
    }
}
