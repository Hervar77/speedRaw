# Translating

English is the language of the source code and the default. Every other language is one JSON file. `locales/de.json` is the first one and a good template.

```json
{
  "language": "Français",
  "texts": {
    "Open folder": "Ouvrir un dossier",
    "Import {} of {}": "Importation {} sur {}"
  }
}
```

- `language` is the name shown in the settings.
- The key is the English text, exactly as in `de.json`. Missing entries show the English text.
- Keep placeholders such as `{}` and `{count}`. Named ones may change their order.
- `"."` is the decimal separator, and `"{year}-{month}-{day}, {hour}:{minute}"` the order of a date.

## Trying a translation without building

Save the file as `<code>.json`, for example `fr.json`, in the folder `languages` inside the settings folder (Linux: `~/.config/raw-developer/languages`). Restart the program and choose the language in the settings.

## Adding a language to the program

1. Put the file into `locales/`.
2. Add it to `BUILT_IN` in `crates/i18n/src/lib.rs`.
3. Run `cargo test -p lrc-i18n`. It lists missing texts, obsolete entries and wrong placeholders.

## In the source code

- `tr("Text")` translates a text, `tr!("{count} photos", count)` one with placeholders.
- `mark("Text")` marks a text in a constant. Call `tr` where it is used.
- The test finds these calls by itself. After adding a text, add the German translation as well.
