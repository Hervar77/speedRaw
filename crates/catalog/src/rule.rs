//! Conditions of albums that fill themselves, and the text a search looks through.

use rd_core::{EditState, PhotoInfo};
use rd_library::folder_name;
use rd_sidecar::{Flag, Label, Record};
use serde::{Deserialize, Serialize};
use std::path::Path;

/// Everything has to apply.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Rule {
    /// All words must occur, see [`Rule::names`].
    pub text: String,
    /// At least this many stars.
    pub stars: u8,
    /// `None`: any.
    pub flag: Option<Flag>,
    /// `None`: any.
    pub label: Option<Label>,
    pub edited: bool,
    pub keyword: Option<String>,
    /// Folder of the catalog, `None`: all.
    pub folder: Option<i64>,
}

impl Rule {
    pub fn words(&self) -> Vec<String> {
        self.text.split_whitespace().map(str::to_lowercase).collect()
    }

    /// Everything but the words.
    pub fn marks(&self, record: Option<&Record>) -> bool {
        record.map_or(0, |r| r.rating) >= self.stars
            && self.flag.is_none_or(|f| f == record.map_or(Flag::None, |r| r.flag))
            && self.label.is_none_or(|l| l == record.map_or(Label::None, |r| r.label))
            && self.keyword.as_ref().is_none_or(|k| record.is_some_and(|r| r.keywords.contains(k)))
            && (!self.edited || record.is_some_and(|r| r.edit != EditState::default()))
    }

    /// Whether every word occurs in the text from [`search_text`] or in a keyword.
    pub fn names(words: &[String], text: &str, keywords: &[String]) -> bool {
        words.iter().all(|word| {
            text.contains(word.as_str()) || keywords.iter().any(|k| k.to_lowercase().contains(word.as_str()))
        })
    }
}

/// Name, folder, camera, lens and date in lower case.
pub fn search_text(photo: &Path, info: Option<&PhotoInfo>) -> String {
    let name = photo.file_name().unwrap_or_default().to_string_lossy();
    let folder = photo.parent().map(folder_name).unwrap_or_default();
    let mut text = format!("{name} {folder}");
    if let Some(info) = info {
        let lens = info.lens.as_deref().unwrap_or("");
        // "2024:03:09" should also be found as "2024-03-09".
        let taken = info.taken.as_deref().unwrap_or("").get(..10).unwrap_or("").replace(':', "-");
        text.push_str(&format!(" {} {} {lens} {taken}", info.make, info.model));
    }
    text.to_lowercase()
}
