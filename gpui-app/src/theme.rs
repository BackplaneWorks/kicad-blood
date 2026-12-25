//! Color themes for the native GPUI KiCad editor.
//!
//! Surface tokens follow Backplane's square-corner desktop palette (`NIGHT` / `DAYLIGHT` / `style.css`),
//! paired with standard KiCad 9/10 PCB copper, silkscreen, fab, courtyard, and schematic layer colors.

use std::path::{Path, PathBuf};

use gpui::{Rgba, rgb, rgba};

/// One of the files with what the person has chosen.
pub(crate) fn settings_file(name: &str) -> Option<PathBuf> {
    let var = |name| std::env::var_os(name).filter(|v| !v.is_empty()).map(PathBuf::from);
    let base = if cfg!(target_os = "windows") {
        var("APPDATA")
    } else if cfg!(target_os = "macos") {
        var("HOME").map(|h| h.join("Library/Application Support"))
    } else {
        var("XDG_CONFIG_HOME").or_else(|| Some(var("HOME")?.join(".config")))
    };
    Some(base?.join("kicad-blood").join(name))
}

/// Built-in UI + canvas theme presets.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ThemePreset {
    #[default]
    BackplaneDark,
    KicadDefaultDark,
    BackplaneLight,
}

impl ThemePreset {
    pub fn label(self) -> &'static str {
        match self {
            Self::BackplaneDark => "Backplane Dark",
            Self::KicadDefaultDark => "KiCad Dark",
            Self::BackplaneLight => "Backplane Light",
        }
    }

    pub const ALL: [Self; 3] = [Self::BackplaneDark, Self::BackplaneLight, Self::KicadDefaultDark];

    fn key(self) -> &'static str {
        match self {
            Self::BackplaneDark => "dark",
            Self::KicadDefaultDark => "kicad-dark",
            Self::BackplaneLight => "light",
        }
    }
    fn from_key(key: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|p| p.key() == key.trim())
    }
    /// The one after this, round and round.
    pub fn next(self) -> Self {
        let i = Self::ALL.iter().position(|p| *p == self).unwrap_or(0);
        Self::ALL[(i + 1) % Self::ALL.len()]
    }
    /// Where the person's choice is kept.
    fn file() -> Option<PathBuf> {
        settings_file("theme")
    }
    fn read(file: &Path) -> Option<Self> {
        Self::from_key(&std::fs::read_to_string(file).ok()?)
    }
    fn write(self, file: &Path) -> std::io::Result<()> {
        std::fs::create_dir_all(file.parent().unwrap_or(Path::new(".")))?;
        std::fs::write(file, self.key())
    }
    /// The next start begins with this one.
    pub fn remember(self) -> Result<(), String> {
        let file = Self::file().ok_or("There is no settings folder")?;
        self.write(&file).map_err(|e| format!("{}: {e}", file.display()))
    }

    pub fn is_light(self) -> bool {
        matches!(self, Self::BackplaneLight)
    }
}

/// Complete surface and semantic palette for editor chrome and panels.
#[derive(Debug, Clone, Copy)]
pub struct Theme {
    pub preset: ThemePreset,
    pub bg: u32,
    pub panel: u32,
    pub raise: u32,
    pub hover: u32,
    pub active: u32,
    pub line: u32,
    pub rule: u32,
    pub text: u32,
    pub dim: u32,
    pub faint: u32,
    pub accent: u32,
    pub on_accent: u32,
    pub canvas_bg: u32,
    pub danger: u32,
    pub warn: u32,
    pub ok: u32,
    pub info: u32,
}

impl Theme {
    pub fn from_preset(preset: ThemePreset) -> Self {
        match preset {
            ThemePreset::BackplaneDark => Self {
                preset,
                bg: 0x111820,
                panel: 0x19232e,
                raise: 0x20303b,
                hover: 0x273947,
                active: 0x2b4554,
                line: 0x34404e,
                rule: 0x425263,
                text: 0xf1f5fa,
                dim: 0xafbdcc,
                faint: 0x899eaf,
                accent: 0x76e0c3,
                on_accent: 0x0f2826,
                canvas_bg: 0x0b1016,
                danger: 0xf87171,
                warn: 0xfbbf24,
                ok: 0x4ade80,
                info: 0x60a5fa,
            },
            ThemePreset::KicadDefaultDark => Self {
                preset,
                bg: 0x18181b,
                panel: 0x202024,
                raise: 0x2a2a30,
                hover: 0x33333b,
                active: 0x3a3a46,
                line: 0x3f3f48,
                rule: 0x52525b,
                text: 0xf4f4f5,
                dim: 0xb8b8c2,
                faint: 0x8e8e99,
                accent: 0x38bdf8,
                on_accent: 0x091822,
                canvas_bg: 0x000000,
                danger: 0xff453a,
                warn: 0xffd60a,
                ok: 0x30d158,
                info: 0x64d2ff,
            },
            ThemePreset::BackplaneLight => Self {
                preset,
                bg: 0xf3f6f7,
                panel: 0xffffff,
                raise: 0xe6efef,
                hover: 0xdbe7e8,
                active: 0xcbe0e1,
                line: 0xcbd6db,
                rule: 0xb7c9cd,
                text: 0x1d3440,
                dim: 0x49606d,
                faint: 0x5c7079,
                accent: 0x066454,
                on_accent: 0xffffff,
                canvas_bg: 0xfafbfb,
                danger: 0xdc2626,
                warn: 0xd97706,
                ok: 0x16a34a,
                info: 0x2563eb,
            },
        }
    }

    pub fn bg(&self) -> Rgba {
        rgb(self.bg)
    }
    pub fn panel(&self) -> Rgba {
        rgb(self.panel)
    }
    pub fn raise(&self) -> Rgba {
        rgb(self.raise)
    }
    pub fn hover(&self) -> Rgba {
        rgb(self.hover)
    }
    pub fn active(&self) -> Rgba {
        rgb(self.active)
    }
    pub fn line(&self) -> Rgba {
        rgb(self.line)
    }
    pub fn rule(&self) -> Rgba {
        rgb(self.rule)
    }
    pub fn text(&self) -> Rgba {
        rgb(self.text)
    }
    pub fn dim(&self) -> Rgba {
        rgb(self.dim)
    }
    pub fn faint(&self) -> Rgba {
        rgb(self.faint)
    }
    pub fn accent(&self) -> Rgba {
        rgb(self.accent)
    }
    pub fn on_accent(&self) -> Rgba {
        rgb(self.on_accent)
    }
    pub fn canvas_bg(&self) -> Rgba {
        rgb(self.canvas_bg)
    }
    pub fn danger(&self) -> Rgba {
        rgb(self.danger)
    }
    pub fn warn(&self) -> Rgba {
        rgb(self.warn)
    }
    pub fn ok(&self) -> Rgba {
        rgb(self.ok)
    }
    pub fn info(&self) -> Rgba {
        rgb(self.info)
    }

    /// Return a semi-transparent backdrop for modal overlays (e.g. Command Palette).
    pub fn overlay_backdrop(&self) -> Rgba {
        if self.preset.is_light() {
            rgba(0x1d344048)
        } else {
            rgba(0x05080cb8)
        }
    }
}

impl Default for Theme {
    fn default() -> Self {
        // Tests look the same whatever the person at this machine prefers.
        let kept = || if cfg!(test) { None } else { ThemePreset::read(&ThemePreset::file()?) };
        let asked = std::env::var("KICAD_BLOOD_THEME").ok().and_then(|k| ThemePreset::from_key(&k));
        Self::from_preset(asked.or_else(kept).unwrap_or_default())
    }
}

/// Standard KiCad 9/10 PCB & schematic layer color as `0xRRGGBB`.
pub fn layer_color_u32(layer: &str) -> u32 {
    match layer {
        "F.Cu" => 0xc83434,
        "B.Cu" => 0x4d7fc4,
        "In1.Cu" => 0xc2c200,
        "In2.Cu" => 0xc200c2,
        "In3.Cu" => 0x00c2c2,
        "In4.Cu" => 0x4dc44d,
        "In5.Cu" => 0xd9822b,
        "In6.Cu" => 0x8f6ed5,
        "F.SilkS" | "F.Silkscreen" => 0xf2eda1,
        "B.SilkS" | "B.Silkscreen" => 0xe8b2a7,
        "F.Fab" => 0xafafaf,
        "B.Fab" => 0x585d84,
        "F.CrtYd" | "F.Courtyard" => 0xff26e2,
        "B.CrtYd" | "B.Courtyard" => 0x26e9ff,
        "F.Mask" => 0xd864ff,
        "B.Mask" => 0x02ffee,
        "F.Paste" => 0xb4a09a,
        "B.Paste" => 0x00c2c2,
        "F.Adhes" | "F.Adhesive" => 0x3b6cb7,
        "B.Adhes" | "B.Adhesive" => 0x2e8b57,
        "Edge.Cuts" => 0xd0d2cd,
        "Margin" => 0xd864ff,
        "Dwgs.User" | "User.Drawings" => 0xc2c2c2,
        "Cmts.User" | "User.Comments" => 0x4a88b8,
        "Eco1.User" | "User.Eco1" => 0x5cb85c,
        "Eco2.User" | "User.Eco2" => 0xd9a05b,
        // Schematic logical layers
        "Wires" => 0x22c55e,
        "Buses" => 0x3b82f6,
        "Symbols" => 0xe05252,
        "Labels" => 0xf1f5fa,
        "Power" => 0xf59e0b,
        "Sheets" => 0xc084fc,
        "Notes" => 0x94a3b8,
        _ if layer.starts_with("In") && layer.ends_with(".Cu") => 0xa3a300,
        _ => 0x9ca3af,
    }
}

/// Standard KiCad layer color as a GPUI `Rgba`.
pub fn layer_color(layer: &str) -> Rgba {
    rgb(layer_color_u32(layer))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_chosen_theme_is_kept() {
        let file = std::env::temp_dir().join(format!("blood-theme-{}", std::process::id())).join("deep/theme");
        assert_eq!(ThemePreset::read(&file), None);
        for preset in ThemePreset::ALL {
            preset.write(&file).unwrap();
            assert_eq!(ThemePreset::read(&file), Some(preset));
        }
        assert_eq!(ThemePreset::BackplaneDark.next().next().next(), ThemePreset::BackplaneDark);
        std::fs::remove_dir_all(file.ancestors().nth(2).unwrap()).unwrap();
    }

    fn rel_luminance(c: u32) -> f64 {
        let ch = |shift: u32| {
            let v = ((c >> shift) & 0xff) as f64 / 255.0;
            if v <= 0.04045 {
                v / 12.92
            } else {
                ((v + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * ch(16) + 0.7152 * ch(8) + 0.0722 * ch(0)
    }

    fn contrast(a: u32, b: u32) -> f64 {
        let la = rel_luminance(a);
        let lb = rel_luminance(b);
        (la.max(lb) + 0.05) / (la.min(lb) + 0.05)
    }

    #[test]
    fn theme_presets_meet_wcag_aa_contrast() {
        for preset in [
            ThemePreset::BackplaneDark,
            ThemePreset::KicadDefaultDark,
            ThemePreset::BackplaneLight,
        ] {
            let t = Theme::from_preset(preset);
            for bg in [t.bg, t.panel, t.raise] {
                assert!(
                    contrast(bg, t.text) >= 4.5,
                    "{:?} text contrast too low",
                    preset
                );
                assert!(
                    contrast(bg, t.dim) >= 4.5,
                    "{:?} dim contrast too low",
                    preset
                );
            }
            assert!(
                contrast(t.accent, t.on_accent) >= 4.5,
                "{:?} accent contrast too low",
                preset
            );
        }
    }

    #[test]
    fn standard_kicad_layer_colors_are_distinct() {
        assert_ne!(layer_color_u32("F.Cu"), layer_color_u32("B.Cu"));
        assert_ne!(layer_color_u32("F.SilkS"), layer_color_u32("F.Cu"));
        assert_eq!(layer_color_u32("F.SilkS"), layer_color_u32("F.Silkscreen"));
        assert_eq!(layer_color_u32("F.CrtYd"), layer_color_u32("F.Courtyard"));
        assert_eq!(layer_color_u32("In12.Cu"), 0xa3a300);
    }
}
