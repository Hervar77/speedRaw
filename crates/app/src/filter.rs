//! Search, filter and order. Works on the loaded photos in memory, so that every key press takes
//! effect immediately, even for large catalogs.

use serde::{Deserialize, Serialize};
use std::cmp::Reverse;
use std::collections::{BTreeMap, HashSet};

use rd_catalog::Rule;
use rd_core::EditState;
use rd_sidecar::{Flag, Label, Record};

use crate::folder::Folder;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum Sort {
    #[default]
    Date,
    Name,
    Rating,
}

/// Photos in the order they are shown.
pub type Found = Vec<usize>;

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Filter {
    /// All words must occur: in name, folder, camera, lens, date or keywords.
    pub text: String,
    /// At least this many stars.
    pub stars: u8,
    /// `None`: any.
    pub flag: Option<Flag>,
    /// `None`: any.
    pub label: Option<Label>,
    pub edited: bool,
    pub keyword: Option<String>,
    /// Photos of a person. It also decides the order.
    pub found: Option<Found>,
    /// Photos whose content fits the text, the best first. They follow those that contain its words.
    pub content: Found,
    pub sort: Sort,
    pub descending: bool,
}

/// How many of the open photos each filter would show.
#[derive(Default)]
pub struct Counts {
    pub picked: usize,
    pub rejected: usize,
    pub rated: usize,
    pub edited: usize,
    /// In the order of [`Label::COLORS`].
    pub labels: [usize; 5],
    pub keywords: BTreeMap<String, usize>,
}

impl Counts {
    pub fn new<'a>(records: impl Iterator<Item = &'a Record>) -> Self {
        let mut counts = Self::default();
        for record in records {
            match record.flag {
                Flag::Pick => counts.picked += 1,
                Flag::Reject => counts.rejected += 1,
                Flag::None => {}
            }
            if let Some(count) = counts.labels.get_mut(usize::from(record.label.number()).wrapping_sub(1)) {
                *count += 1;
            }
            counts.rated += usize::from(record.rating > 0);
            counts.edited += usize::from(record.edit != EditState::default());
            for keyword in &record.keywords {
                match counts.keywords.get_mut(keyword) {
                    Some(count) => *count += 1,
                    None => drop(counts.keywords.insert(keyword.clone(), 1)),
                }
            }
        }
        counts
    }
}

impl Filter {
    /// Whether photos are being hidden.
    pub fn is_active(&self) -> bool {
        !self.text.trim().is_empty()
            || self.stars > 0
            || self.flag.is_some()
            || self.label.is_some()
            || self.edited
            || self.keyword.is_some()
            || self.found.is_some()
    }

    /// Conditions an album can keep. People and picture content are not among them.
    pub fn rule(&self, folder: Option<i64>) -> Rule {
        Rule {
            text: self.text.trim().to_owned(),
            stars: self.stars,
            flag: self.flag,
            label: self.label,
            edited: self.edited,
            keyword: self.keyword.clone(),
            folder,
        }
    }

    /// Shows what the conditions of an album say, the order stays.
    pub fn use_rule(&mut self, rule: &Rule) {
        self.clear();
        (self.text, self.stars, self.flag) = (rule.text.clone(), rule.stars, rule.flag);
        (self.edited, self.keyword, self.label) = (rule.edited, rule.keyword.clone(), rule.label);
    }

    /// Removes all conditions, the order stays.
    pub fn clear(&mut self) {
        *self = Self { sort: self.sort, descending: self.descending, ..Self::default() };
    }

    /// Indices of the matching photos in the wanted order.
    pub fn apply<'a>(&self, folder: &Folder, record: impl Fn(usize) -> Option<&'a Record>) -> Vec<usize> {
        let rule = self.rule(None);
        let words = rule.words();
        let all = match &self.found {
            Some(found) => found.clone(),
            None => (0..folder.photos.len()).collect(),
        };
        let mut shown: Vec<usize> = all
            .into_iter()
            .filter(|&i| {
                let record = record(i);
                rule.marks(record)
                    && folder.rule.as_ref().is_none_or(|r| {
                        // Whatever has just stopped fitting leaves the album at once.
                        let keywords = record.map_or(&[][..], |r| &r.keywords);
                        r.marks(record) && Rule::names(&r.words(), &folder.search[i], keywords)
                    })
            })
            .collect();
        let named =
            |i: usize| Rule::names(&words, &folder.search[i], record(i).map_or(&[][..], |r| &r.keywords));
        let mut similar = Vec::new();
        if !words.is_empty() {
            let (fitting, others): (Vec<usize>, Vec<usize>) = shown.into_iter().partition(|i| named(*i));
            if !self.content.is_empty() {
                let others: HashSet<usize> = others.into_iter().collect();
                similar = self.content.iter().copied().filter(|i| others.contains(i)).collect();
            }
            shown = fitting;
        }
        if self.found.is_some() {
            shown.append(&mut similar);
            return shown;
        }
        match self.sort {
            Sort::Date => shown.sort_by_key(|&i| folder.date_rank[i]),
            Sort::Name => shown.sort_by_key(|&i| folder.name_rank[i]),
            Sort::Rating => {
                shown.sort_by_key(|&i| (Reverse(record(i).map_or(0, |r| r.rating)), folder.date_rank[i]))
            }
        }
        if self.descending {
            shown.reverse();
        }
        shown.append(&mut similar);
        shown
    }
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant, UNIX_EPOCH};

    use rd_library::PhotoEntry;

    use super::*;

    fn folder(names: &[(&str, u64)]) -> Folder {
        let photos = names
            .iter()
            .map(|(name, seconds)| PhotoEntry {
                path: format!("/photos/zoo/{name}").into(),
                name: (*name).into(),
                size: 1,
                modified: Some(UNIX_EPOCH + Duration::from_secs(*seconds)),
                has_sidecar: false,
            })
            .collect();
        Folder::new("Zoo".into(), photos)
    }

    #[test]
    fn filters_and_sorts() {
        let folder = folder(&[("IMG_10.CR3", 30), ("IMG_2.CR3", 20), ("DSC1.ARW", 10)]);
        let mut records = vec![Record::default(); 3];
        records[0].rating = 3;
        records[1].rating = 5;
        records[1].flag = Flag::Pick;
        records[2].add_keyword("Big Löwe");
        records[2].edit.exposure = 1.0;
        let apply = |filter: Filter| filter.apply(&folder, |i| Some(&records[i]));

        assert_eq!(apply(Filter::default()), [2, 1, 0]);
        assert_eq!(apply(Filter { sort: Sort::Name, ..Default::default() }), [2, 1, 0]);
        assert_eq!(apply(Filter { sort: Sort::Rating, ..Default::default() }), [1, 0, 2]);
        assert_eq!(apply(Filter { descending: true, ..Default::default() }), [0, 1, 2]);
        assert_eq!(apply(Filter { stars: 3, ..Default::default() }), [1, 0]);
        assert_eq!(apply(Filter { flag: Some(Flag::Pick), ..Default::default() }), [1]);
        assert_eq!(apply(Filter { edited: true, ..Default::default() }), [2]);
        // Photos of a person: their order counts, the other conditions apply as well.
        let found = Some(vec![2, 0, 1]);
        assert_eq!(apply(Filter { found: found.clone(), ..Default::default() }), [2, 0, 1]);
        assert_eq!(apply(Filter { found, stars: 3, ..Default::default() }), [0, 1]);
        let text = |t: &str| apply(Filter { text: t.into(), ..Default::default() });
        assert_eq!(text("löwe ZOO"), [2]);
        assert_eq!(text("img_1"), [0]);
        assert_eq!(text("img löwe"), [] as [usize; 0]);
        // Photos that contain the words come first, then those that only look like it.
        let both = Filter { text: "löwe".into(), content: vec![1, 2, 0], ..Default::default() };
        assert_eq!(apply(both.clone()), [2, 1, 0]);
        assert_eq!(apply(Filter { stars: 5, ..both.clone() }), [1]);
        assert_eq!(apply(Filter { found: Some(vec![0, 2]), ..both.clone() }), [2, 0]);
        assert_eq!(apply(Filter { text: String::new(), stars: 3, ..both }), [1, 0]);
        assert_eq!(apply(Filter { keyword: Some("Big Löwe".into()), ..Default::default() }), [2]);

        let counts = Counts::new(records.iter());
        assert_eq!((counts.picked, counts.rejected, counts.rated, counts.edited), (1, 0, 2, 1));
        assert_eq!(counts.keywords, [("Big Löwe".to_owned(), 1)].into());
    }

    /// Filtering 50,000 photos must stay fluid.
    #[test]
    fn large_catalogs_filter_quickly() {
        let names: Vec<String> = (0..50_000).map(|i| format!("DSC{i:05}.ARW")).collect();
        let list: Vec<(&str, u64)> = names.iter().enumerate().map(|(i, n)| (n.as_str(), i as u64)).collect();
        let folder = folder(&list);
        let mut record = Record::default();
        record.set_keywords(["Horse".into(), "Tournament Verden".into()]);
        let filter = Filter { text: "verden 4999".into(), ..Default::default() };
        let start = Instant::now();
        let found = filter.apply(&folder, |_| Some(&record));
        let took = start.elapsed();
        assert_eq!(found.len(), 15);
        // Generous, because the test also runs without full optimization and under load.
        assert!(took < Duration::from_millis(400), "{took:?}");
    }
}
