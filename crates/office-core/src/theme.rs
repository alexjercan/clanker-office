//! Color themes. Each JSON file must have all colors and no others.

use std::fs;
use std::path::Path;

use serde_json::Value;

use crate::resources::Resources;

pub const THEME_FOLDER: &str = "assets/office/themes";
pub const DEFAULT_THEME: &str = "warm-amber";
pub const THEME_LIMIT: usize = 16;
const NAME_MAX: usize = 63;
const EXTENSION: &str = "json";
const NAME: &str = "name";
const COLORS: &str = "colors";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Rgba {
    pub r: u8,
    pub g: u8,
    pub b: u8,
    pub a: u8,
}

impl Rgba {
    /// Read `#rrggbb` or `#rrggbbaa`.
    pub fn parse(text: &str) -> Option<Self> {
        let digits = text.strip_prefix('#')?;
        if !matches!(digits.len(), 6 | 8) || !digits.bytes().all(|c| c.is_ascii_hexdigit()) {
            return None;
        }
        let byte = |index: usize| u8::from_str_radix(&digits[index..index + 2], 16).ok();
        let a = if digits.len() == 8 { byte(6)? } else { u8::MAX };
        Some(Self {
            r: byte(0)?,
            g: byte(2)?,
            b: byte(4)?,
            a,
        })
    }
}

macro_rules! colors {
    ($($name:ident)*) => {
        #[derive(Clone, Debug, Default, PartialEq, Eq)]
        pub struct ThemeColors {
            $(pub $name: Rgba,)*
        }

        impl ThemeColors {
            /// The keys of a theme file.
            pub const KEYS: &[&str] = &[$(stringify!($name)),*];

            fn read(mut color: impl FnMut(&str) -> Result<Rgba, String>) -> Result<Self, String> {
                Ok(Self { $($name: color(stringify!($name))?,)* })
            }
        }
    };
}

colors! {
    casing casing_light casing_dark casing_shadow bezel bezel_inner screen panel input border border_active
    text muted heading accent accent_border accent_text button button_border primary primary_border
    primary_text danger danger_border danger_text danger_solid led scanline term term_text term_strong
    term_bar diff_added diff_added_text diff_removed diff_removed_text diff_hunk tool tool_hover
    tool_border tool_accent ok ok_border ok_text run run_border run_text err err_border err_text memo_in
    memo_in_border memo_in_head memo_in_text memo_out memo_out_border memo_out_head memo_out_text
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Theme {
    /// The file name without its extension.
    pub id: String,
    pub name: String,
    pub colors: ThemeColors,
}

impl Theme {
    /// `path` is only for the error texts.
    fn parse(id: &str, path: &str, data: &[u8]) -> Result<Self, String> {
        let root: Value =
            serde_json::from_slice(data).map_err(|_| format!("{path} is not valid JSON"))?;
        let root = root
            .as_object()
            .ok_or_else(|| format!("{path} must contain an object"))?;
        let name = root
            .get(NAME)
            .and_then(Value::as_str)
            .filter(|name| (1..=NAME_MAX).contains(&name.len()))
            .ok_or_else(|| format!("{path} needs a \"{NAME}\" of 1 to {NAME_MAX} bytes"))?;
        let colors = root
            .get(COLORS)
            .and_then(Value::as_object)
            .ok_or_else(|| format!("{path} needs a \"{COLORS}\" object"))?;
        if let Some(key) = colors
            .keys()
            .find(|key| !ThemeColors::KEYS.contains(&key.as_str()))
        {
            return Err(format!("{path} has an unknown color \"{key}\""));
        }
        let colors = ThemeColors::read(|key| {
            let value = colors
                .get(key)
                .ok_or_else(|| format!("{path} has no color \"{key}\""))?;
            value
                .as_str()
                .and_then(Rgba::parse)
                .ok_or_else(|| format!("{path}: the color \"{key}\" must be #rrggbb or #rrggbbaa"))
        })?;
        Ok(Self {
            id: id.to_owned(),
            name: name.to_owned(),
            colors,
        })
    }
}

/// All themes, sorted by ID. The default theme is always there.
#[derive(Clone, Debug)]
pub struct Themes {
    themes: Vec<Theme>,
}

impl Themes {
    pub fn load(resources: &Resources) -> Result<Self, String> {
        Self::load_folder(&resources.path(THEME_FOLDER))
    }

    fn load_folder(folder: &Path) -> Result<Self, String> {
        let unreadable = |error: std::io::Error| format!("Could not read {THEME_FOLDER}: {error}");
        let mut themes = Vec::new();
        for entry in fs::read_dir(folder).map_err(unreadable)? {
            let path = entry.map_err(unreadable)?.path();
            if path
                .extension()
                .is_none_or(|extension| extension != EXTENSION)
            {
                continue;
            }
            let id = path
                .file_stem()
                .and_then(|name| name.to_str())
                .ok_or_else(|| format!("{} has a name that is not UTF-8", path.display()))?;
            let name = format!("{THEME_FOLDER}/{id}.{EXTENSION}");
            let data =
                fs::read(&path).map_err(|error| format!("Could not read {name}: {error}"))?;
            themes.push(Theme::parse(id, &name, &data)?);
        }
        if themes.len() > THEME_LIMIT {
            return Err(format!("{THEME_FOLDER} has more than {THEME_LIMIT} themes"));
        }
        themes.sort_by(|a, b| a.id.cmp(&b.id));
        let themes = Self { themes };
        if themes.find(DEFAULT_THEME).is_none() {
            return Err(format!(
                "Could not find {THEME_FOLDER}/{DEFAULT_THEME}.{EXTENSION}"
            ));
        }
        Ok(themes)
    }

    pub fn all(&self) -> &[Theme] {
        &self.themes
    }

    pub fn find(&self, id: &str) -> Option<&Theme> {
        self.themes.iter().find(|theme| theme.id == id)
    }

    pub fn default_theme(&self) -> &Theme {
        self.find(DEFAULT_THEME)
            .expect("load checks that the default theme is there")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::resources::Resources;
    use serde_json::json;

    fn valid() -> Value {
        let colors: serde_json::Map<_, _> = ThemeColors::KEYS
            .iter()
            .map(|key| ((*key).to_owned(), json!("#01020304")))
            .collect();
        json!({"name": "Test", "colors": colors})
    }

    fn parse(value: &Value) -> Result<Theme, String> {
        Theme::parse("test", "test.json", value.to_string().as_bytes())
    }

    #[test]
    fn the_packaged_themes_are_valid() {
        let resources =
            Resources::at(concat!(env!("CARGO_MANIFEST_DIR"), "/../..").into()).unwrap();
        let themes = Themes::load(&resources).unwrap();
        let ids: Vec<_> = themes.all().iter().map(|theme| theme.id.as_str()).collect();
        assert_eq!(ids, ["phosphor-green", "retro-90s", "warm-amber"]);
        assert_eq!(
            themes.default_theme().colors.casing,
            Rgba {
                r: 0xcf,
                g: 0xc3,
                b: 0xab,
                a: 255
            }
        );
        assert!(themes.find("other").is_none());
    }

    #[test]
    fn errors_name_the_color() {
        assert_eq!(
            parse(&valid()).unwrap().colors.led,
            Rgba {
                r: 1,
                g: 2,
                b: 3,
                a: 4
            }
        );
        let mut theme = valid();
        theme["colors"].as_object_mut().unwrap().remove("led");
        assert_eq!(parse(&theme).unwrap_err(), "test.json has no color \"led\"");
        for bad in [
            json!("#12345"),
            json!("#12345g"),
            json!("red"),
            json!(5),
            json!("#+1+2+3"),
        ] {
            theme["colors"]["led"] = bad;
            let error = parse(&theme).unwrap_err();
            assert_eq!(
                error,
                "test.json: the color \"led\" must be #rrggbb or #rrggbbaa"
            );
        }
        theme = valid();
        theme["colors"]["other"] = json!("#000000");
        assert_eq!(
            parse(&theme).unwrap_err(),
            "test.json has an unknown color \"other\""
        );
        theme = valid();
        theme["name"] = json!("");
        assert_eq!(
            parse(&theme).unwrap_err(),
            "test.json needs a \"name\" of 1 to 63 bytes"
        );
        assert_eq!(
            parse(&json!([])).unwrap_err(),
            "test.json must contain an object"
        );
        assert_eq!(
            Theme::parse("a", "a.json", b"{").unwrap_err(),
            "a.json is not valid JSON"
        );
    }

    #[test]
    fn the_default_theme_must_be_there() {
        let root = tempfile::tempdir().unwrap();
        fs::write(root.path().join("a.json"), valid().to_string()).unwrap();
        fs::write(root.path().join("notes.txt"), "x").unwrap();
        let error = Themes::load_folder(root.path()).unwrap_err();
        assert_eq!(error, "Could not find assets/office/themes/warm-amber.json");
    }
}
