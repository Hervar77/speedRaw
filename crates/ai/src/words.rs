//! The keywords the program can suggest, and how certain they are.
//!
//! `keywords.txt` is the list, `keywords.bin` contains its fingerprints, so that suggestions work
//! without the part of the model for texts. After changing the list run
//! `raw-developer-ai --models <folder> --keywords crates/ai/src`.

use crate::{Fingerprint, LENGTH};

const LIST: &str = include_str!("keywords.txt");
const FINGERPRINTS: &[u8] = include_bytes!("keywords.bin");

/// Constants of the model that turn similarity into a probability.
const SCALE: f32 = 112.846;
const BIAS: f32 = -16.772_243;
/// The model is careful, even an obvious airplane may only get a few percent.
const LEAST: f32 = 0.04;
/// Compared to the best keyword. Whatever is much weaker only resembles it.
const SHARE: f32 = 0.25;

/// How certain it is that photo and text belong together, 0 to 1.
pub fn probability(similarity: f32) -> f32 {
    1.0 / (1.0 + (-(similarity * SCALE + BIAS)).exp())
}

struct Word {
    english: &'static str,
    german: &'static str,
    /// Places of the keywords this one implies.
    implies: Vec<usize>,
    /// Only one keyword of a group is suggested.
    group: Option<&'static str>,
    /// In English and German. Rare things are known better in English, some others in German, so
    /// the better one counts.
    fingerprints: [Fingerprint; 2],
}

pub struct Words(Vec<Word>);

/// "keyword = what the model is asked".
fn split(entry: &str) -> (&str, &str) {
    match entry.split_once('=') {
        Some((word, asked)) => (word.trim(), asked.trim()),
        None => (entry.trim(), entry.trim()),
    }
}

fn lines() -> impl Iterator<Item = [&'static str; 3]> {
    LIST.lines().filter(|l| !l.starts_with('#') && !l.trim().is_empty()).map(|line| {
        let mut parts = line.splitn(3, '|');
        std::array::from_fn(|_| parts.next().unwrap_or_default())
    })
}

impl Words {
    /// `None` if the fingerprints do not match the list.
    pub fn load() -> Option<Self> {
        let (mark, data) = FINGERPRINTS.split_at_checked(32)?;
        let names: Vec<&str> = lines().map(|[english, ..]| split(english).0).collect();
        if mark != Self::mark() || data.len() != names.len() * LENGTH * 4 {
            return None;
        }
        let words =
            lines().zip(data.as_chunks::<{ LENGTH * 4 }>().0).map(|([english, german, implies], data)| {
                let place = |name: &str| names.iter().position(|n| *n == name.trim());
                let (english_print, german_print) = data.split_at(LENGTH * 2);
                Some(Word {
                    english: split(english).0,
                    german: split(german).0,
                    implies: implies
                        .split(',')
                        .filter(|n| !n.trim().is_empty() && !n.contains('@'))
                        .map(place)
                        .collect::<Option<_>>()?,
                    group: implies.split(',').find_map(|n| n.trim().strip_prefix('@')),
                    fingerprints: [
                        Fingerprint::from_bytes(english_print)?,
                        Fingerprint::from_bytes(german_print)?,
                    ],
                })
            });
        words.collect::<Option<_>>().map(Self)
    }

    fn mark() -> [u8; 32] {
        *blake3::hash(LIST.as_bytes()).as_bytes()
    }

    /// What the model has to be asked for each keyword, in English and German.
    pub fn questions() -> Vec<[String; 2]> {
        let ask = |[english, german, _]: [&str; 3]| {
            [
                format!("this is a photo of {}.", split(english).1),
                format!("ein foto von {}.", split(german).1),
            ]
        };
        lines().map(ask).collect()
    }

    /// Contents of `keywords.bin` from the answers to [`Self::questions`], one after another.
    pub fn file(answers: &[Fingerprint]) -> Vec<u8> {
        Self::mark().into_iter().chain(answers.iter().flat_map(Fingerprint::bytes)).collect()
    }

    /// Finds a keyword by its English name.
    pub fn place(&self, english: &str) -> Option<usize> {
        self.0.iter().position(|w| w.english == english)
    }

    /// In the language of the program.
    pub fn name(&self, word: usize, language: &str) -> &'static str {
        if language == "de" { self.0[word].german } else { self.0[word].english }
    }

    /// Whether a picture of a face shows a person and not an animal. Measured with 99 faces: people
    /// are ahead by at least 0.013, animals and things that only look like a face by 0.007 to 0.09.
    pub fn is_person(&self, face: &Fingerprint) -> bool {
        let best = |general: &str, others: &[&str]| {
            let fits = |w: &&Word| {
                w.english == general
                    || others.contains(&w.english)
                    || w.implies.iter().any(|i| self.0[*i].english == general)
            };
            let prints = self.0.iter().filter(fits).flat_map(|w| &w.fingerprints);
            prints.map(|p| face.similarity(p)).fold(-1.0, f32::max)
        };
        best("person", &[]) > best("animal", &["horse", "horse head"])
    }

    /// Suitable keywords and how certain they are, the best first.
    pub fn suggest(&self, photo: &Fingerprint) -> Vec<(usize, f32)> {
        let direct = |word: &Word| {
            let similar = word.fingerprints.each_ref().map(|f| photo.similarity(f));
            probability(similar[0].max(similar[1]))
        };
        self.choose(self.0.iter().map(direct).collect())
    }

    /// `direct` is how certain the model is of each keyword.
    fn choose(&self, mut direct: Vec<f32>) -> Vec<(usize, f32)> {
        for i in 0..direct.len() {
            let Some(group) = self.0[i].group else { continue };
            let better = |j: usize| self.0[j].group == Some(group) && direct[j] > direct[i];
            if (0..direct.len()).any(better) {
                direct[i] = 0.0;
            }
        }
        let least = direct.iter().copied().fold(0.0, f32::max) * SHARE;
        let mut certain = vec![0.0f32; self.0.len()];
        for (i, (word, &p)) in self.0.iter().zip(&direct).enumerate() {
            if p >= least.max(LEAST) {
                certain[i] = certain[i].max(p);
                word.implies.iter().for_each(|&j| certain[j] = certain[j].max(p));
            }
        }
        let mut found: Vec<(usize, f32)> =
            certain.into_iter().enumerate().filter(|(_, p)| *p > 0.0).collect();
        found.sort_by(|a, b| b.1.total_cmp(&a.1));
        found
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use super::*;

    #[test]
    fn the_list_is_complete() {
        for place in [0, 1] {
            let names: Vec<&str> = lines().map(|l| split(l[place]).0).collect();
            assert!(names.iter().all(|n| !n.is_empty()));
            let twice: Vec<_> =
                names.iter().filter(|n| names.iter().filter(|m| m == n).count() > 1).collect();
            assert!(twice.is_empty(), "{twice:?}");
        }
        let names: HashSet<&str> = lines().map(|l| split(l[0]).0).collect();
        let unknown: Vec<&str> = lines()
            .flat_map(|l| l[2].split(','))
            .map(str::trim)
            .filter(|n| !n.is_empty() && !n.starts_with('@') && !names.contains(n))
            .collect();
        assert!(unknown.is_empty(), "{unknown:?}");
        assert!(Words::load().is_some(), "keywords.bin does not match the list, see the top of words.rs");
    }

    #[test]
    fn animals_are_not_people() {
        let words = Words::load().unwrap();
        let is_person = |name: &str| words.is_person(&words.0[words.place(name).unwrap()].fingerprints[0]);
        assert!(["person", "man", "child", "portrait"].into_iter().all(is_person));
        assert!(!["lion", "animal", "horse", "monkey"].into_iter().any(is_person));
    }

    #[test]
    fn keywords_bring_their_general_terms() {
        let words = Words::load().unwrap();
        let choose = |certain: &[(&str, f32)]| -> Vec<&str> {
            let mut direct = vec![0.001; words.0.len()];
            certain.iter().for_each(|(name, p)| direct[words.place(name).unwrap()] = *p);
            words.choose(direct).into_iter().map(|(i, _)| words.name(i, "de")).collect()
        };
        let mut owl = choose(&[("owl", 0.5), ("cat", 0.1)]);
        owl.sort_unstable();
        // The cat only looks a bit like it.
        assert_eq!(owl, ["Eule", "Tier", "Vogel"]);
        // Nobody rides dressage and tölt at the same time.
        let riding = choose(&[("tölt", 0.6), ("dressage", 0.5), ("horse show", 0.4)]);
        assert!(
            riding.contains(&"Tölt") && riding.contains(&"Islandpferd") && riding.contains(&"Reitturnier")
        );
        assert!(!riding.contains(&"Dressurreiten"));
        assert!(choose(&[("owl", 0.03)]).is_empty());
    }
}
