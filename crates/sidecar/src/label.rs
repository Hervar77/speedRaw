use serde::{Deserialize, Serialize};

/// Color label. Other programs store its name, often in the language of the user.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Label {
    #[default]
    None,
    Red,
    Yellow,
    Green,
    Blue,
    Purple,
}

/// English, German, French, Spanish, Italian, Dutch and Portuguese.
const NAMES: [(Label, &[&str]); 5] = [
    (Label::Red, &["red", "rot", "rouge", "rojo", "rosso", "rood", "vermelho"]),
    (Label::Yellow, &["yellow", "gelb", "jaune", "amarillo", "giallo", "geel", "amarelo"]),
    (Label::Green, &["green", "grün", "vert", "verde", "groen"]),
    (Label::Blue, &["blue", "blau", "bleu", "azul", "blu", "blauw"]),
    (
        Label::Purple,
        &["purple", "lila", "violett", "violet", "púrpura", "morado", "viola", "paars", "roxo", "magenta"],
    ),
];

impl Label {
    pub const COLORS: [Self; 5] = [Self::Red, Self::Yellow, Self::Green, Self::Blue, Self::Purple];

    /// Names users have made up are not known, they are left alone.
    pub fn from_name(name: &str) -> Self {
        let name = name.trim().to_lowercase();
        NAMES.iter().find(|(_, names)| names.contains(&name.as_str())).map_or(Self::None, |(label, _)| *label)
    }

    /// As Adobe programs write it in English.
    pub fn name(self) -> Option<&'static str> {
        match self {
            Self::None => None,
            Self::Red => Some("Red"),
            Self::Yellow => Some("Yellow"),
            Self::Green => Some("Green"),
            Self::Blue => Some("Blue"),
            Self::Purple => Some("Purple"),
        }
    }

    /// 0 for none, then in the order of [`Self::COLORS`].
    pub fn number(self) -> u8 {
        Self::COLORS.iter().position(|c| *c == self).map_or(0, |i| i as u8 + 1)
    }

    pub fn from_number(number: i64) -> Self {
        usize::try_from(number - 1).ok().and_then(|i| Self::COLORS.get(i).copied()).unwrap_or_default()
    }
}
