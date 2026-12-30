//! People the user has named, and which face belongs to whom.

use std::collections::BTreeMap;
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::{FacePrint, from_text, to_text};

/// Faces of the same person reach about this similarity, others rarely more than 0.3.
const SAME: f32 = 0.4;
/// More examples would not make it better, only slower.
const MAX_EXAMPLES: usize = 40;
/// Practically the same picture.
const IDENTICAL: f32 = 0.98;
/// Name of [`People::nobody`] in the file. People always have a longer one.
const NOBODY: &str = "";
/// The oldest ones are forgotten first.
const MAX_NOBODY: usize = 500;

#[derive(Default, Clone)]
struct Person {
    examples: Vec<FacePrint>,
    /// Faces the user has said are somebody else.
    others: Vec<FacePrint>,
}

/// In the file.
#[derive(Serialize, Deserialize)]
struct Stored {
    examples: Vec<String>,
    #[serde(default)]
    others: Vec<String>,
}

#[derive(Default)]
pub struct People {
    path: Option<PathBuf>,
    all: BTreeMap<String, Person>,
    /// Faces the user has removed, for example those of animals.
    nobody: Vec<FacePrint>,
}

/// Average of the best few, one good example is not enough.
fn likeness(face: &FacePrint, examples: &[FacePrint]) -> f32 {
    let mut all: Vec<f32> = examples.iter().map(|e| face.similarity(e)).collect();
    all.sort_by(|a, b| b.total_cmp(a));
    all.truncate(3);
    all.iter().sum::<f32>() / all.len().max(1) as f32
}

impl People {
    /// `None`: nothing is stored. A broken file results in an empty list, but is not overwritten
    /// before somebody is named.
    pub fn open(path: Option<PathBuf>) -> Self {
        let read = |path: &Path| -> Option<BTreeMap<String, Stored>> {
            serde_json::from_str(&std::fs::read_to_string(path).ok()?).ok()
        };
        let prints = |texts: Vec<String>| texts.iter().filter_map(|t| from_text(t)).collect();
        let mut all = path.as_deref().and_then(read).unwrap_or_default();
        let nobody = all.remove(NOBODY).map(|s| prints(s.examples)).unwrap_or_default();
        let all = all.into_iter();
        let all =
            all.map(|(name, s)| (name, Person { examples: prints(s.examples), others: prints(s.others) }));
        Self { all: all.collect(), nobody, path }
    }

    fn save(&self) -> io::Result<()> {
        let Some(path) = &self.path else { return Ok(()) };
        let folder = path.parent().unwrap_or(Path::new("."));
        std::fs::create_dir_all(folder)?;
        let texts = |prints: &[FacePrint]| prints.iter().map(to_text).collect();
        let mut stored: BTreeMap<&str, Stored> = self
            .all
            .iter()
            .map(|(name, p)| {
                (name.as_str(), Stored { examples: texts(&p.examples), others: texts(&p.others) })
            })
            .collect();
        if !self.nobody.is_empty() {
            stored.insert(NOBODY, Stored { examples: texts(&self.nobody), others: Vec::new() });
        }
        // Never leave half a file behind.
        let temporary = path.with_extension("new");
        let mut file = std::fs::File::create(&temporary)?;
        file.write_all(&serde_json::to_vec(&stored)?)?;
        file.sync_all()?;
        std::fs::rename(temporary, path)
    }

    pub fn names(&self) -> impl Iterator<Item = &String> {
        self.all.keys()
    }

    /// The faces are examples of this person from now on.
    pub fn name(&mut self, name: &str, faces: &[&FacePrint]) -> io::Result<()> {
        let name = name.trim();
        // The existing spelling stays.
        let known = self.all.keys().find(|k| k.to_lowercase() == name.to_lowercase()).cloned();
        let person = self.all.entry(known.unwrap_or_else(|| name.to_owned())).or_default();
        for face in faces {
            person.others.retain(|o| o.similarity(face) < IDENTICAL);
            if person.examples.iter().all(|e| e.similarity(face) < IDENTICAL) {
                person.examples.push((*face).clone());
            }
        }
        if person.examples.len() > MAX_EXAMPLES {
            // Evenly over all of them, so that different years stay.
            let step = person.examples.len() as f32 / MAX_EXAMPLES as f32;
            person.examples =
                (0..MAX_EXAMPLES).map(|i| person.examples[(i as f32 * step) as usize].clone()).collect();
        }
        self.save()
    }

    /// This face is somebody else.
    pub fn reject(&mut self, name: &str, face: &FacePrint) -> io::Result<()> {
        if let Some(person) = self.all.get_mut(name) {
            person.examples.retain(|e| e.similarity(face) < IDENTICAL);
            person.others.push(face.clone());
            if person.examples.is_empty() {
                self.all.remove(name);
            }
        }
        self.save()
    }

    pub fn forget(&mut self, name: &str) -> io::Result<()> {
        self.all.remove(name);
        self.save()
    }

    /// These faces are not people, or nobody of interest. They and similar ones are left out from now on.
    pub fn dismiss(&mut self, faces: &[&FacePrint]) -> io::Result<()> {
        for face in faces {
            // Otherwise the face would still count as somebody.
            while let Some(name) = self.who(face).map(str::to_owned) {
                self.reject(&name, face)?;
            }
            if self.nobody.iter().all(|n| n.similarity(face) < IDENTICAL) {
                self.nobody.push((*face).clone());
            }
        }
        let extra = self.nobody.len().saturating_sub(MAX_NOBODY);
        self.nobody.drain(..extra);
        self.save()
    }

    /// How many faces have been dismissed.
    pub fn dismissed(&self) -> usize {
        self.nobody.len()
    }

    /// Shows all dismissed faces again.
    pub fn restore(&mut self) -> io::Result<()> {
        self.nobody.clear();
        self.save()
    }

    /// Only of interest if the face is not known, see [`Self::who`].
    pub fn is_nobody(&self, face: &FacePrint) -> bool {
        self.nobody.iter().any(|n| n.similarity(face) > SAME)
    }

    /// Deletes everything about all people.
    pub fn forget_all(&mut self) -> io::Result<()> {
        self.all.clear();
        self.nobody.clear();
        match &self.path {
            Some(path) if path.exists() => std::fs::remove_file(path),
            _ => Ok(()),
        }
    }

    pub fn who(&self, face: &FacePrint) -> Option<&str> {
        self.all
            .iter()
            .filter(|(_, p)| p.others.iter().all(|o| o.similarity(face) < IDENTICAL))
            .map(|(name, p)| (name, likeness(face, &p.examples)))
            .filter(|(_, likeness)| *likeness > SAME)
            .max_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(name, _)| name.as_str())
    }
}

/// Sorts faces of unknown people into groups that probably show the same person, the largest first.
/// The groups contain places in `faces`.
pub fn groups(faces: &[&FacePrint]) -> Vec<Vec<usize>> {
    struct Group {
        members: Vec<usize>,
        sum: Vec<f32>,
        center: FacePrint,
    }
    let mut groups: Vec<Group> = Vec::new();
    for (i, face) in faces.iter().enumerate() {
        let best = groups
            .iter_mut()
            .map(|g| (g.center.similarity(face), g))
            .max_by(|a, b| a.0.total_cmp(&b.0))
            // The center is closer to each member than the members to one another.
            .filter(|(similarity, _)| *similarity > SAME + 0.08);
        match best {
            Some((_, group)) => {
                group.members.push(i);
                group.sum.iter_mut().zip(&face.0).for_each(|(s, v)| *s += v.to_f32());
                if let Some(center) = FacePrint::new(&group.sum) {
                    group.center = center;
                }
            }
            None => groups.push(Group {
                members: vec![i],
                sum: face.0.iter().map(|v| v.to_f32()).collect(),
                center: (*face).clone(),
            }),
        }
    }
    let mut groups: Vec<Vec<usize>> = groups.into_iter().map(|g| g.members).collect();
    groups.sort_by_key(|g| std::cmp::Reverse(g.len()));
    groups
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Similar for the same `person`, `turn` makes small differences.
    fn face(person: usize, turn: usize) -> FacePrint {
        let mut values = [0.0; 128];
        values[person] = 1.0;
        values[60 + (person * 7 + turn) % 60] = 0.6;
        FacePrint::new(&values).unwrap()
    }

    #[test]
    fn people_are_recognized_and_remembered() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("data/people.json");
        let mut people = People::open(Some(path.clone()));
        assert_eq!(people.who(&face(1, 0)), None);
        people.name("Anna", &[&face(1, 0), &face(1, 1)]).unwrap();
        people.name(" anna", &[&face(1, 2)]).unwrap();
        people.name("Ben", &[&face(2, 0)]).unwrap();

        let mut people = People::open(Some(path.clone()));
        assert_eq!(people.names().collect::<Vec<_>>(), ["Anna", "Ben"]);
        assert_eq!((people.who(&face(1, 9)), people.who(&face(2, 9))), (Some("Anna"), Some("Ben")));
        assert_eq!(people.who(&face(3, 0)), None);
        // One wrong face does not change the others.
        people.reject("Anna", &face(1, 9)).unwrap();
        assert_eq!((people.who(&face(1, 9)), people.who(&face(1, 8))), (None, Some("Anna")));
        // An animal that was taken for Ben, and one nobody was thought to be.
        people.dismiss(&[&face(2, 9), &face(5, 0)]).unwrap();
        let mut people = People::open(Some(path.clone()));
        assert_eq!((people.who(&face(2, 9)), people.who(&face(2, 0))), (None, Some("Ben")));
        assert!(people.is_nobody(&face(5, 3)) && !people.is_nobody(&face(1, 0)) && people.dismissed() == 2);
        assert_eq!(people.names().collect::<Vec<_>>(), ["Anna", "Ben"]);
        people.restore().unwrap();
        assert!(!people.is_nobody(&face(5, 0)));
        people.forget("Ben").unwrap();
        assert_eq!(People::open(Some(path.clone())).who(&face(2, 0)), None);
        people.forget_all().unwrap();
        assert!(!path.exists() && people.who(&face(1, 0)).is_none());
    }

    #[test]
    fn unknown_faces_are_grouped() {
        let faces: Vec<FacePrint> = (0..12).map(|i| face(if i < 7 { 4 } else { i }, i)).collect();
        let groups = groups(&faces.iter().collect::<Vec<_>>());
        assert_eq!(groups[0], [0, 1, 2, 3, 4, 5, 6]);
        assert_eq!(groups.len(), 6);
    }
}
