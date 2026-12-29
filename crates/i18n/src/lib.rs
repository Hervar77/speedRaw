//! Translations. The English text in the source code is the key, so English always works and a
//! missing entry simply shows the English text.
//!
//! A language is a JSON file as in `locales/`. Further files can be placed in the user's settings
//! folder without building the program again. See `docs/TRANSLATING.md`.

use std::collections::HashMap;
use std::fmt::Display;
use std::path::Path;
use std::sync::RwLock;

use serde::Deserialize;

/// Languages built into the program, besides English.
const BUILT_IN: &[(&str, &str)] = &[("de", include_str!("../../../locales/de.json"))];

pub const DEFAULT: &str = "en";

#[derive(Deserialize)]
struct File {
    /// Name of the language in that language.
    language: String,
    texts: HashMap<String, String>,
}

struct Language {
    code: String,
    name: String,
    texts: HashMap<String, &'static str>,
}

/// Languages live as long as the program, so that translations can be `&'static str`.
static LANGUAGES: RwLock<Vec<&'static Language>> = RwLock::new(Vec::new());
static ACTIVE: RwLock<Option<&'static Language>> = RwLock::new(None);

fn add(code: &str, json: &str) -> Result<(), serde_json::Error> {
    let file: File = serde_json::from_str(json)?;
    let texts = file
        .texts
        .into_iter()
        .filter(|(_, translation)| !translation.is_empty())
        .map(|(key, translation)| (key, &*translation.leak()))
        .collect();
    let language = Box::leak(Box::new(Language { code: code.to_owned(), name: file.language, texts }));
    let mut languages = LANGUAGES.write().unwrap_or_else(|e| e.into_inner());
    languages.retain(|l| l.code != code);
    languages.push(language);
    Ok(())
}

/// Loads the built-in languages and those in `folder`, where the file name is the language code.
/// Returns the files that could not be read.
pub fn load(folder: Option<&Path>) -> Vec<String> {
    for (code, json) in BUILT_IN {
        add(code, json).expect("built-in languages are checked by a test");
    }
    let mut broken = Vec::new();
    let files = folder.and_then(|f| std::fs::read_dir(f).ok()).into_iter().flatten().flatten();
    for path in files.map(|e| e.path()).filter(|p| p.extension().is_some_and(|e| e == "json")) {
        let code = path.file_stem().unwrap_or_default().to_string_lossy().into_owned();
        let result = std::fs::read_to_string(&path).map_err(|e| e.to_string());
        if let Err(e) = result.and_then(|json| add(&code, &json).map_err(|e| e.to_string())) {
            broken.push(format!("{}: {e}", path.display()));
        }
    }
    broken
}

/// Code and name of all languages, English first.
pub fn languages() -> Vec<(String, String)> {
    let mut all: Vec<_> = LANGUAGES
        .read()
        .unwrap_or_else(|e| e.into_inner())
        .iter()
        .map(|l| (l.code.clone(), l.name.clone()))
        .collect();
    all.sort_by_key(|l| l.1.to_lowercase());
    all.insert(0, (DEFAULT.to_owned(), "English".to_owned()));
    all
}

/// Unknown codes select English.
pub fn select(code: &str) {
    let found = LANGUAGES.read().unwrap_or_else(|e| e.into_inner()).iter().copied().find(|l| l.code == code);
    *ACTIVE.write().unwrap_or_else(|e| e.into_inner()) = found;
}

/// Translates a text without placeholders.
pub fn tr(text: &'static str) -> &'static str {
    lookup(text).unwrap_or(text)
}

/// Translates a text that is only known at run time, such as the name of a built-in preset.
pub fn tr_name(text: &str) -> String {
    lookup(text).unwrap_or(text).to_owned()
}

/// Marks a text in a constant for translation. [`tr`] translates it where it is used.
pub const fn mark(text: &'static str) -> &'static str {
    text
}

fn lookup(text: &str) -> Option<&'static str> {
    let active = *ACTIVE.read().unwrap_or_else(|e| e.into_inner());
    active?.texts.get(text).copied()
}

/// Translates a text with placeholders. The arguments belong to the placeholders of the English
/// text in their order. A translation may use the same names in any order.
#[macro_export]
macro_rules! tr {
    ($text:literal $(, $argument:expr)+ $(,)?) => {
        $crate::fill($text, &[$(&$argument as &dyn ::std::fmt::Display),+])
    };
}

/// Splits a text into pairs of literal text and the name of the placeholder that follows.
fn parts(text: &str) -> impl Iterator<Item = (&str, Option<&str>)> {
    text.split_inclusive('}').map(|part| {
        let open = part.rfind('{').filter(|_| part.ends_with('}'));
        open.map_or((part, None), |i| (&part[..i], Some(&part[i + 1..part.len() - 1])))
    })
}

/// Names of all placeholders in their order. For checking translations.
pub fn placeholders(text: &str) -> Vec<&str> {
    parts(text).filter_map(|(_, name)| name).collect()
}

pub fn fill(text: &'static str, arguments: &[&dyn Display]) -> String {
    let names = placeholders(text);
    let mut out = String::new();
    let mut next = 0;
    for (literal, name) in parts(tr(text)) {
        out.push_str(literal);
        let Some(name) = name else { continue };
        let index = if name.is_empty() {
            next += 1;
            names.iter().enumerate().filter(|(_, n)| n.is_empty()).nth(next - 1).map(|(i, _)| i)
        } else {
            names.iter().position(|n| *n == name).or_else(|| name.parse().ok())
        };
        match index.and_then(|i| arguments.get(i)) {
            Some(argument) => out.push_str(&argument.to_string()),
            // A mistake in a translation must be visible, but must not break anything.
            None => out.push_str(&format!("{{{name}}}")),
        }
    }
    out
}
