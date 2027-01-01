//! Tables of the language Lua, in which DxO PhotoLab and Lightroom write their settings.

/// Deeper than any real file.
const MAX_DEPTH: usize = 32;

#[derive(Debug, Clone, PartialEq)]
pub enum Value {
    Text(String),
    Number(f32),
    Switch(bool),
    /// Entries without a name are numbered in Lua, here they have no name.
    Table(Vec<(Option<String>, Value)>),
}

impl Value {
    pub fn get(&self, name: &str) -> Option<&Self> {
        let Self::Table(entries) = self else { return None };
        // What is set twice counts the way it was set last.
        entries.iter().rev().find(|(n, _)| n.as_deref() == Some(name)).map(|(_, v)| v)
    }

    pub fn entries(&self) -> impl Iterator<Item = &Self> {
        let entries = if let Self::Table(entries) = self { &entries[..] } else { &[] };
        entries.iter().map(|(_, v)| v)
    }

    pub fn text(&self) -> Option<&str> {
        if let Self::Text(text) = self { Some(text) } else { None }
    }

    pub fn number(&self) -> Option<f32> {
        if let Self::Number(number) = self { Some(*number) } else { None }
    }
}

struct Reader<'a>(&'a str);

impl<'a> Reader<'a> {
    fn peek(&mut self) -> Option<char> {
        self.0 = self.0.trim_start();
        self.0.chars().next()
    }

    fn take(&mut self, wanted: char) -> bool {
        let found = self.peek() == Some(wanted);
        if found {
            self.0 = &self.0[wanted.len_utf8()..];
        }
        found
    }

    fn word(&mut self) -> Option<&'a str> {
        self.peek()?;
        let end = self.0.find(|c: char| c.is_whitespace() || "{}=,\"".contains(c)).unwrap_or(self.0.len());
        let (word, rest) = self.0.split_at(end);
        self.0 = rest;
        (!word.is_empty()).then_some(word)
    }

    fn text(&mut self) -> Option<String> {
        let mut out = String::new();
        let mut chars = self.0.char_indices();
        while let Some((i, c)) = chars.next() {
            match c {
                '"' => {
                    self.0 = &self.0[i + 1..];
                    return Some(out);
                }
                '\\' => match chars.next()?.1 {
                    'n' => out.push('\n'),
                    't' => out.push('\t'),
                    c => out.push(c),
                },
                c => out.push(c),
            }
        }
        None
    }

    fn value(&mut self, depth: usize) -> Option<Value> {
        if self.take('"') {
            return self.text().map(Value::Text);
        }
        if self.take('{') {
            return (depth < MAX_DEPTH).then(|| self.table(depth + 1))?;
        }
        Some(match self.word()? {
            "true" => Value::Switch(true),
            "false" => Value::Switch(false),
            word => word.parse().map_or_else(|_| Value::Text(word.to_owned()), Value::Number),
        })
    }

    fn table(&mut self, depth: usize) -> Option<Value> {
        let mut entries = Vec::new();
        loop {
            if self.take('}') {
                return Some(Value::Table(entries));
            }
            if self.take(',') {
                continue;
            }
            let before = self.0;
            let name = self.word().filter(|_| self.take('='));
            if name.is_none() {
                self.0 = before;
            }
            entries.push((name.map(str::to_owned), self.value(depth)?));
        }
    }
}

/// The value of a text such as `name = { … }`. `None` if it is something else.
pub fn assigned(text: &str, name: &str) -> Option<Value> {
    let mut reader = Reader(text.trim_start_matches('\u{feff}'));
    (reader.word()? == name && reader.take('=')).then(|| reader.value(0))?
}
