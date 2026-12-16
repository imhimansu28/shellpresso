use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::{
    fs,
    io::Write,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
};

/// Default terminal/task font size (pt) and zoom bounds.
pub const DEFAULT_FONT_SIZE: f32 = 12.0;
pub const FONT_SIZE_RANGE: std::ops::RangeInclusive<f32> = 9.0..=32.0;
pub const FONT_OPTIONS: [&str; 13] = [
    "Fira Code iScript",
    "Fira Code",
    "Menlo",
    "SF Mono",
    "Cascadia Code",
    "Kopi Blend",
    "Kopi Sharp",
    "Kopi Flow",
    "Kopi Slim",
    "KopiBlend Nerd Font",
    "KopiSharp Nerd Font",
    "KopiFlow Nerd Font",
    "KopiSlim Nerd Font",
];
pub const FONT_WEIGHTS: [&str; 4] = ["Regular", "Medium", "SemiBold", "Bold"];

pub fn is_kopi_font(font: &str) -> bool {
    matches!(
        font,
        "Kopi Blend"
            | "Kopi Sharp"
            | "Kopi Flow"
            | "Kopi Slim"
            | "KopiBlend Nerd Font"
            | "KopiSharp Nerd Font"
            | "KopiFlow Nerd Font"
            | "KopiSlim Nerd Font"
    )
}

/// Resolve the exact macOS ATS family and style for a Kopi weight/italic combo.
fn kopi_face(base: &str, weight: &str, italic: bool) -> (String, &'static str) {
    let style = if italic { "Italic" } else { "Regular" };
    match weight {
        // Iosevka and Nerd Font Patcher register Medium/SemiBold as sibling families.
        "Medium" => (format!("{base} Medium"), style),
        "SemiBold" => {
            // Standard Iosevka uses "Semibold"; Nerd Font Patcher uses "SemiBold".
            let suffix = if base.ends_with("Nerd Font") {
                "SemiBold"
            } else {
                "Semibold"
            };
            (format!("{base} {suffix}"), style)
        }
        "Bold" => (
            base.to_string(),
            if italic { "Bold Italic" } else { "Bold" },
        ),
        _ => (base.to_string(), style),
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub theme: usize,
    pub font_family: String,
    pub font_weight: String,
    pub italic: bool,
    pub font_size: f32,
    pub line_adjust: i32,
    pub org_file: Option<PathBuf>,
    pub sidebar: bool,
    pub spotify_enabled: bool,
    pub music_visible: bool,
    pub daily_quote_visible: bool,
    pub watermark_enabled: bool,
    pub coffee_prompt: bool,
    pub fuzzy_completion: bool,
    /// Global, persistent: notify whenever a command in any tab runs long.
    pub notify_long_commands: bool,
}
impl Default for Settings {
    fn default() -> Self {
        Self {
            theme: 0,
            font_family: "Fira Code iScript".into(),
            font_weight: "Regular".into(),
            italic: true,
            font_size: DEFAULT_FONT_SIZE,
            line_adjust: -1,
            org_file: None,
            sidebar: true,
            spotify_enabled: false,
            music_visible: false,
            daily_quote_visible: true,
            watermark_enabled: true,
            coffee_prompt: false,
            fuzzy_completion: false,
            notify_long_commands: false,
        }
    }
}
/// Terminal cell-height adjustment (px) accepted from settings and the UI.
pub const LINE_ADJUST: std::ops::RangeInclusive<i32> = -2..=6;
pub fn data_dir() -> Result<PathBuf> {
    let dir = if let Some(dir) = std::env::var_os("SHELLPRESSO_DATA_DIR") {
        PathBuf::from(dir)
    } else {
        let home = PathBuf::from(std::env::var_os("HOME").context("HOME is not set")?);
        let dir = home.join("Library/Application Support/shellpresso");
        migrate_legacy_dir(
            &home.join("Library/Application Support/shellwithcoffee"),
            &dir,
        )?;
        dir
    };
    fs::create_dir_all(&dir)?;
    fs::set_permissions(&dir, fs::Permissions::from_mode(0o700))?;
    Ok(dir)
}
/// The app was renamed from shellwithcoffee. Move (never copy or merge) its
/// settings and history once, so nothing is duplicated or reset.
fn migrate_legacy_dir(legacy: &Path, dir: &Path) -> Result<()> {
    if fs::symlink_metadata(dir).is_err() && legacy.is_dir() {
        fs::rename(legacy, dir).with_context(|| {
            format!(
                "Move app data from {} to {}; nothing was changed",
                legacy.display(),
                dir.display()
            )
        })?;
    }
    Ok(())
}
impl Settings {
    pub fn load() -> Result<Self> {
        let path = data_dir()?.join("settings.json");
        let mut settings: Self = if path.exists() {
            serde_json::from_slice(&fs::read(&path)?)
                .context("Invalid settings.json; file has not been modified")?
        } else {
            Self::default()
        };
        settings.theme = settings.theme.min(THEMES.len() - 1);
        settings.font_size = if settings.font_size.is_finite() {
            settings
                .font_size
                .clamp(*FONT_SIZE_RANGE.start(), *FONT_SIZE_RANGE.end())
        } else {
            DEFAULT_FONT_SIZE
        };
        settings.line_adjust = settings
            .line_adjust
            .clamp(*LINE_ADJUST.start(), *LINE_ADJUST.end());
        Ok(settings)
    }
    pub fn save(&self) -> Result<()> {
        let dir = data_dir()?;
        let mut file = tempfile::NamedTempFile::new_in(&dir)?;
        file.write_all(&serde_json::to_vec_pretty(self)?)?;
        file.as_file().sync_all()?;
        file.persist(dir.join("settings.json"))?;
        Ok(())
    }
    pub fn colors(&self) -> Theme {
        THEMES[self.theme.min(THEMES.len() - 1)]
    }
    pub fn terminal_config(&self, watermark_path: &str) -> String {
        let c = self.colors();
        let font = self.font_family.replace(['\n', '\r', '"'], "");
        let weight = self.font_weight.as_str();
        // Cascadia's cursive glyphs need ss01; its installed variable faces
        // expose real SemiBold styles instead of synthetic thickening.
        let cascadia = font == "Cascadia Code";
        let kopi = is_kopi_font(&font);
        let (resolved_family, style) = if kopi {
            kopi_face(&font, weight, self.italic)
        } else if cascadia {
            let w = if weight == "Regular" {
                "SemiBold"
            } else {
                weight
            };
            let st = match (w, self.italic) {
                ("Medium", true) => "Medium Italic",
                ("Medium", false) => "Medium",
                ("Bold", true) => "Bold Italic",
                ("Bold", false) => "Bold",
                (_, true) => "SemiBold Italic",
                (_, false) => "SemiBold",
            };
            (font.clone(), st)
        } else {
            let st = match (weight, self.italic) {
                ("Medium", true) => "Medium Italic",
                ("Medium", false) => "Medium",
                ("SemiBold", true) => "SemiBold Italic",
                ("SemiBold", false) => "SemiBold",
                ("Bold", true) => "Bold Italic",
                ("Bold", false) => "Bold",
                (_, true) => "Italic",
                (_, false) => "Regular",
            };
            (font.clone(), st)
        };
        // clipboard-write = allow (Ghostty's default): TUIs like Textual copy
        // their own selection via OSC 52. Reads stay behind the deny-by-default policy.
        let mut s = format!(
            "background = #{:06x}\nforeground = #{:06x}\ncursor-color = #{:06x}\nselection-background = #{:06x}\nselection-foreground = #{:06x}\nfont-family = \"{}\"\nfont-style = {}\nfont-size = {}\nadjust-cell-height = {}\nwindow-padding-x = 12\nwindow-padding-y = 10\nscrollback-limit-bytes = 20000000\nshell-integration = none\nclipboard-read = ask\nclipboard-write = allow\ncopy-on-select = false\n",
            c.bg,
            c.fg,
            c.accent,
            c.selection,
            c.fg,
            resolved_family,
            style,
            self.font_size,
            self.line_adjust
        );
        if cascadia {
            s.push_str("font-feature = calt, ss01\nfont-family-italic = Cascadia Code\nfont-style-italic = SemiBold Italic\nfont-family-bold = Cascadia Code\nfont-family-bold-italic = Cascadia Code\nfont-style-bold-italic = Bold Italic\n");
            s.push_str(if self.italic {
                "font-style-bold = Bold Italic\n"
            } else {
                "font-style-bold = Bold\n"
            });
        } else if kopi {
            // Bind Kopi's explicit italic/bold faces and OpenType programming ligatures.
            let (italic_fam, italic_st) = kopi_face(&font, weight, true);
            let bold_st = if self.italic { "Bold Italic" } else { "Bold" };
            s.push_str(&format!(
                "font-feature = calt\nfont-family-italic = \"{italic_fam}\"\nfont-style-italic = {italic_st}\nfont-family-bold = \"{font}\"\nfont-style-bold = {bold_st}\nfont-family-bold-italic = \"{font}\"\nfont-style-bold-italic = Bold Italic\n"
            ));
        }
        // Ghostty strips only the outer quotes of a path value and decodes no
        // escapes, so write the path literally. The caller rejects control
        // characters; an inner quote is safe because only the outer pair is removed.
        if self.watermark_enabled {
            let path = watermark_path;
            s.push_str(&format!("background-image = \"{path}\"\nbackground-image-position = center\nbackground-image-fit = none\nbackground-image-repeat = false\nbackground-image-opacity = 0.045\n"));
        } else {
            s.push_str("background-image = \"\"\n");
        }
        for (i, color) in c.palette.iter().enumerate() {
            s.push_str(&format!("palette = {i}=#{color:06x}\n"));
        }
        // App shortcuts own terminal zoom so Ghostty's internal font_size_adjusted
        // flag cannot freeze subsequent GPUI zoom or Settings font updates.
        s.push_str(
            "keybind = super+equal=unbind\nkeybind = super+plus=unbind\nkeybind = super+minus=unbind\nkeybind = super+zero=unbind\n",
        );
        s
    }
}
#[derive(Clone, Copy)]
pub struct Theme {
    pub name: &'static str,
    pub bg: u32,
    pub panel: u32,
    pub fg: u32,
    pub muted: u32,
    pub accent: u32,
    pub line: u32,
    pub selection: u32,
    pub palette: [u32; 16],
}
pub const THEMES: &[Theme] = &[
    Theme {
        name: "Coffee · light",
        bg: 0xfffcf8,
        panel: 0xf6f0e8,
        fg: 0x3e302a,
        muted: 0x82746a,
        accent: 0x946044,
        line: 0xe9dfd4,
        selection: 0xe8d8c7,
        palette: [
            0x3e302a, 0xb74640, 0x50744c, 0x9d7129, 0x526f9a, 0x936a96, 0x408381, 0xd9cbbd,
            0x8c7e72, 0xd05f55, 0x68885d, 0xb78b41, 0x718db0, 0xa982ae, 0x62a09a, 0xfffcf8,
        ],
    },
    Theme {
        name: "Dracula · light-inspired",
        bg: 0xfffbeb,
        panel: 0xf3efdf,
        fg: 0x34313f,
        muted: 0x797383,
        accent: 0x7547ae,
        line: 0xe5dfd1,
        selection: 0xe6dcee,
        palette: [
            0x34313f, 0xbf3b3b, 0x347b46, 0x946e16, 0x6358a5, 0xa34283, 0x267e86, 0xe3dfd0,
            0x777181, 0xd44747, 0x419b55, 0xaf8422, 0x8070bd, 0xbe569a, 0x399da4, 0xfffbeb,
        ],
    },
    Theme {
        name: "Dracula",
        bg: 0x282a36,
        panel: 0x232530,
        fg: 0xf8f8f2,
        muted: 0x9499b5,
        accent: 0xbd93f9,
        line: 0x3d4051,
        selection: 0x44475a,
        palette: [
            0x21222c, 0xff5555, 0x50fa7b, 0xf1fa8c, 0xbd93f9, 0xff79c6, 0x8be9fd, 0xf8f8f2,
            0x6272a4, 0xff6e6e, 0x69ff94, 0xffffa5, 0xd6acff, 0xff92df, 0xa4ffff, 0xffffff,
        ],
    },
    Theme {
        name: "Catppuccin · Mocha",
        bg: 0x1e1e2e,
        panel: 0x181825,
        fg: 0xcdd6f4,
        muted: 0x9399b2,
        accent: 0xcba6f7,
        line: 0x313244,
        selection: 0x45475a,
        palette: [
            0x45475a, 0xf38ba8, 0xa6e3a1, 0xf9e2af, 0x89b4fa, 0xf5c2e7, 0x94e2d5, 0xbac2de,
            0x585b70, 0xf38ba8, 0xa6e3a1, 0xf9e2af, 0x89b4fa, 0xf5c2e7, 0x94e2d5, 0xa6adc8,
        ],
    },
    Theme {
        name: "Nord",
        bg: 0x2e3440,
        panel: 0x292e39,
        fg: 0xeceff4,
        muted: 0x9ca9bd,
        accent: 0x88c0d0,
        line: 0x434c5e,
        selection: 0x434c5e,
        palette: [
            0x3b4252, 0xbf616a, 0xa3be8c, 0xebcb8b, 0x81a1c1, 0xb48ead, 0x88c0d0, 0xe5e9f0,
            0x4c566a, 0xbf616a, 0xa3be8c, 0xebcb8b, 0x81a1c1, 0xb48ead, 0x8fbcbb, 0xeceff4,
        ],
    },
    Theme {
        name: "Gruvbox · dark",
        bg: 0x282828,
        panel: 0x242424,
        fg: 0xebdbb2,
        muted: 0xa89984,
        accent: 0xd79921,
        line: 0x504945,
        selection: 0x504945,
        palette: [
            0x282828, 0xcc241d, 0x98971a, 0xd79921, 0x458588, 0xb16286, 0x689d6a, 0xa89984,
            0x928374, 0xfb4934, 0xb8bb26, 0xfabd2f, 0x83a598, 0xd3869b, 0x8ec07c, 0xebdbb2,
        ],
    },
    // Appended: persisted settings use stable numeric theme indices.
    Theme {
        name: "Gruvbox Light Hard",
        bg: 0xf9f5d7,
        panel: 0xf9f5d7,
        fg: 0x3c3836,
        muted: 0x7c6f64,
        accent: 0x427b58,
        line: 0xebdbb2,
        selection: 0xebdbb2,
        palette: [
            0xebdbb2, 0xcc241d, 0x98971a, 0xd79921, 0x458588, 0xb16286, 0x689d6a, 0x7c6f64,
            0x928374, 0x9d0006, 0x79740e, 0xb57614, 0x076678, 0x8f3f71, 0x427b58, 0x3c3836,
        ],
    },
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn legacy_data_moves_once_and_never_overwrites_new_data() {
        let root = tempfile::tempdir().unwrap();
        let legacy = root.path().join("shellwithcoffee");
        let dir = root.path().join("shellpresso");
        fs::create_dir_all(legacy.join("backups.noindex")).unwrap();
        fs::write(legacy.join("settings.json"), "{\"theme\":2}").unwrap();
        migrate_legacy_dir(&legacy, &dir).unwrap();
        assert!(!legacy.exists());
        assert_eq!(
            fs::read_to_string(dir.join("settings.json")).unwrap(),
            "{\"theme\":2}"
        );
        assert!(dir.join("backups.noindex").is_dir());
        // Once migrated, a reappearing legacy folder is left alone.
        fs::create_dir(&legacy).unwrap();
        fs::write(legacy.join("settings.json"), "{}").unwrap();
        migrate_legacy_dir(&legacy, &dir).unwrap();
        assert!(legacy.join("settings.json").exists());
        assert_eq!(
            fs::read_to_string(dir.join("settings.json")).unwrap(),
            "{\"theme\":2}"
        );
        // Fresh installs without legacy data are unaffected.
        let fresh = root.path().join("fresh");
        migrate_legacy_dir(&root.path().join("missing"), &fresh).unwrap();
        assert!(!fresh.exists());
    }

    #[test]
    fn gruvbox_light_hard_preserves_indices_and_configures_terminal() {
        assert_eq!(THEMES[5].name, "Gruvbox · dark");
        let settings = Settings {
            theme: 6,
            ..Settings::default()
        };
        assert_eq!(settings.colors().name, "Gruvbox Light Hard");
        let config = settings.terminal_config("/tmp/logo.png");
        assert!(config.contains("background = #f9f5d7\n"));
        assert!(config.contains("foreground = #3c3836\n"));
        assert!(config.contains("cursor-color = #427b58\n"));
        assert!(config.contains("selection-foreground = #3c3836\n"));
        assert_eq!(
            config
                .lines()
                .filter(|line| line.starts_with("palette = "))
                .count(),
            16
        );
        assert!(config.contains("palette = 12=#076678\n"));
        let restored: Settings =
            serde_json::from_slice(&serde_json::to_vec(&settings).unwrap()).unwrap();
        assert_eq!(restored.colors().name, "Gruvbox Light Hard");
    }

    #[test]
    fn existing_settings_keep_spotify_opt_in() {
        let settings: Settings = serde_json::from_str(
            r#"{"theme":1,"font_family":"SF Mono","font_size":16,"history_enabled":false,"spotify_client_id":"legacy"}"#,
        )
        .unwrap();
        assert_eq!(settings.theme, 1);
        assert_eq!(settings.font_family, "SF Mono");
        assert_eq!(settings.font_size, 16.);
        assert!(!settings.spotify_enabled && !settings.music_visible);
        assert!(settings.daily_quote_visible && settings.watermark_enabled);
        assert!(!settings.coffee_prompt && !settings.fuzzy_completion);
        // Settings saved before this option existed default to off.
        assert!(!settings.notify_long_commands);
        assert!(
            !settings
                .terminal_config("/tmp/logo.png")
                .contains("font-feature")
        );
        let mut cascadia = Settings {
            font_family: "Cascadia Code".into(),
            ..Settings::default()
        };
        let config = cascadia.terminal_config("/tmp/logo.png");
        assert!(config.contains("font-style = SemiBold Italic\n"));
        assert!(config.contains("font-feature = calt, ss01\n"));
        assert!(config.contains("font-style-bold = Bold Italic\n"));
        assert!(config.contains("font-style-bold-italic = Bold Italic\n"));
        cascadia.italic = false;
        let config = cascadia.terminal_config("/tmp/logo.png");
        assert!(config.contains("font-style = SemiBold\n"));
        assert!(config.contains("font-style-bold = Bold\n"));
        assert!(config.contains("font-style-italic = SemiBold Italic\n"));
        let kopi = Settings {
            font_family: "KopiBlend Nerd Font".into(),
            font_weight: "SemiBold".into(),
            italic: true,
            ..Settings::default()
        };
        let kopi_config = kopi.terminal_config("/tmp/logo.png");
        assert!(kopi_config.contains("font-family = \"KopiBlend Nerd Font SemiBold\"\n"));
        assert!(kopi_config.contains("font-style = Italic\n"));
        assert!(kopi_config.contains("font-style-bold = Bold Italic\n"));
        assert!(kopi_config.contains("font-feature = calt\n"));
        let kopi_std = Settings {
            font_family: "Kopi Flow".into(),
            font_weight: "SemiBold".into(),
            italic: false,
            ..Settings::default()
        };
        let kopi_std_config = kopi_std.terminal_config("/tmp/logo.png");
        assert!(kopi_std_config.contains("font-family = \"Kopi Flow Semibold\"\n"));
        assert!(kopi_std_config.contains("font-style = Regular\n"));
        assert!(kopi_std_config.contains("font-family-italic = \"Kopi Flow Semibold\"\n"));
        assert!(kopi_std_config.contains("font-style-italic = Italic\n"));
        assert!(kopi_std_config.contains("font-style-bold = Bold\n"));
        let config = settings.terminal_config("/tmp/terminal logo.png");
        assert!(config.contains("background-image = \"/tmp/terminal logo.png\""));
        assert!(config.contains("background-image-position = center"));
        assert!(config.contains("background-image-fit = none"));
        assert!(config.contains("background-image-opacity = 0.045"));
        // Ghostty decodes no escapes in path values: write them literally.
        assert!(
            settings
                .terminal_config("/tmp/a\\b\"c.png")
                .contains(r#"background-image = "/tmp/a\b"c.png""#)
        );
        let restored: Settings =
            serde_json::from_slice(&serde_json::to_vec(&settings).unwrap()).unwrap();
        assert!(!restored.spotify_enabled);
        assert!(restored.daily_quote_visible && restored.watermark_enabled);
        let mut hidden = restored;
        hidden.watermark_enabled = false;
        hidden.coffee_prompt = true;
        hidden.fuzzy_completion = true;
        hidden.notify_long_commands = true;
        let opted_in: Settings =
            serde_json::from_slice(&serde_json::to_vec(&hidden).unwrap()).unwrap();
        assert!(opted_in.coffee_prompt && opted_in.fuzzy_completion);
        // The global notification choice survives a restart.
        assert!(opted_in.notify_long_commands);
        assert!(
            hidden
                .terminal_config("/tmp/logo.png")
                .contains("background-image = \"\"")
        );
        for unbind in [
            "keybind = super+equal=unbind",
            "keybind = super+plus=unbind",
            "keybind = super+minus=unbind",
            "keybind = super+zero=unbind",
        ] {
            assert!(config.contains(unbind));
        }
    }
}
