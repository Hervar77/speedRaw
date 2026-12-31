//! Checks the source code against the language files, so that no text is forgotten.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use rd_i18n::{fill, languages, load, placeholders, select, tr};

/// The selected language is shared by the whole program.
static LANGUAGE: Mutex<()> = Mutex::new(());

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn sources(folder: &Path, out: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(folder).unwrap().flatten() {
        let path = entry.path();
        if path.is_dir() {
            sources(&path, out);
        } else if path.extension().is_some_and(|e| e == "rs") {
            out.push(path);
        }
    }
}

/// The string literal at the start of `code`.
fn literal(code: &str) -> Option<String> {
    let code = code.trim_start().strip_prefix('"')?;
    let mut out = String::new();
    let mut chars = code.chars();
    loop {
        match chars.next()? {
            '"' => return Some(out),
            '\\' => match chars.next()? {
                'n' => out.push('\n'),
                other => out.push(other),
            },
            c => out.push(c),
        }
    }
}

/// All texts marked for translation in the source code.
fn used() -> BTreeSet<String> {
    let mut files = Vec::new();
    for entry in std::fs::read_dir(root().join("crates")).unwrap().flatten() {
        if entry.file_name() != "i18n" {
            sources(&entry.path().join("src"), &mut files);
        }
    }
    let mut texts = BTreeSet::new();
    for file in files {
        let code = std::fs::read_to_string(file).unwrap();
        for start in ["tr(", "tr!(", "mark(", "SourceError("] {
            for (i, _) in code.match_indices(start) {
                let before = code[..i].chars().next_back().unwrap_or(' ');
                if !before.is_alphanumeric() && before != '_' {
                    texts.extend(literal(&code[i + start.len()..]));
                }
            }
        }
    }
    texts
}

fn shipped() -> Vec<(String, BTreeMap<String, String>)> {
    std::fs::read_dir(root().join("locales"))
        .unwrap()
        .flatten()
        .map(|entry| {
            let json: serde_json::Value =
                serde_json::from_str(&std::fs::read_to_string(entry.path()).unwrap()).unwrap();
            let texts = json["texts"].as_object().unwrap().iter();
            let texts = texts.map(|(k, v)| (k.clone(), v.as_str().unwrap().to_owned())).collect();
            (entry.file_name().to_string_lossy().into_owned(), texts)
        })
        .collect()
}

#[test]
fn every_text_is_translated() {
    let used = used();
    assert!(used.len() > 300, "only {} texts found", used.len());
    for (file, texts) in shipped() {
        let missing: Vec<_> = used.iter().filter(|t| !texts.contains_key(*t)).collect();
        assert!(missing.is_empty(), "{file} lacks {missing:#?}");
        let unused: Vec<_> = texts.keys().filter(|t| !used.contains(*t)).collect();
        assert!(unused.is_empty(), "{file} has obsolete entries {unused:#?}");
    }
}

/// Texts that go directly into the window without being translated.
#[test]
fn no_text_bypasses_the_translation() {
    // Names of keys and units look the same in every language.
    const ALLOWED: &[&str] = &["Esc"];
    const SHOWN_BY: &[&str] = &[
        "push_str(",
        "label(",
        "button(",
        "heading(",
        "weak(",
        "strong(",
        "colored_label(theme::ERROR,",
        "on_hover_text(",
        "hint_text(",
        "RichText::new(",
        "set_title(",
        "notice = Some((",
    ];
    let mut files = Vec::new();
    sources(&root().join("crates/app/src"), &mut files);
    let mut found = Vec::new();
    for file in files {
        let code = std::fs::read_to_string(&file).unwrap();
        let code = code.split("#[cfg(test)]\nmod tests").next().unwrap();
        for start in SHOWN_BY {
            for (i, _) in code.match_indices(start) {
                let rest = code[i + start.len()..].trim_start().trim_start_matches('&');
                let Some(text) = literal(rest.strip_prefix("format!(").unwrap_or(rest)) else { continue };
                let mut plain = text.clone();
                for name in placeholders(&text) {
                    plain = plain.replace(&format!("{{{name}}}"), " ");
                }
                let is_word = |w: &str| w.chars().count() > 2;
                if !ALLOWED.contains(&text.as_str()) && plain.split(|c: char| !c.is_alphabetic()).any(is_word)
                {
                    let line = code[..i].lines().count();
                    found.push(format!("{}:{line}: {text}", file.display()));
                }
            }
        }
    }
    assert!(found.is_empty(), "not translated: {found:#?}");
}

#[test]
fn placeholders_match() {
    for (file, texts) in shipped() {
        for (english, translation) in texts {
            let sorted = |text: &str| {
                let mut names: Vec<_> = placeholders(text).into_iter().map(str::to_owned).collect();
                names.sort();
                names
            };
            assert_eq!(sorted(&english), sorted(&translation), "{file}: {english}");
        }
    }
}

#[test]
fn users_can_add_languages() {
    let _guard = LANGUAGE.lock().unwrap();
    let dir = tempfile::tempdir().unwrap();
    let french =
        r#"{"language":"Français","texts":{"Photo":"Photographie","{a} of {b}":"{b} contient {a}"}}"#;
    std::fs::write(dir.path().join("fr.json"), french).unwrap();
    std::fs::write(dir.path().join("xx.json"), "{").unwrap();
    assert_eq!(load(Some(dir.path())).len(), 1);
    let names: Vec<_> = languages().into_iter().map(|l| l.1).collect();
    assert_eq!(names, ["English", "Deutsch", "Français"]);
    select("fr");
    assert_eq!((tr("Photo"), tr("Grid")), ("Photographie", "Grid"));
    assert_eq!(fill("{a} of {b}", &[&1, &2]), "2 contient 1");
    select("en");
    assert_eq!(tr("Photo"), "Photo");
}

#[test]
fn placeholders_are_filled() {
    let _guard = LANGUAGE.lock().unwrap();
    select("en");
    assert_eq!(fill("{} and {name}, {}", &[&1, &"x", &2.5]), "1 and x, 2.5");
    assert_eq!(fill("100 % {0}", &[&"y"]), "100 % y");
    assert_eq!(fill("{missing}", &[]), "{missing}");
}
