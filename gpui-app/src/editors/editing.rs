//! How the person likes the editors to work, kept beside their choice of colours: KiCad's
//! `editing.rotation_angle` and `editing.flip_left_right`.
use super::tools::Mirror;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Editing {
    /// What `R` goes on by, in degrees.
    pub step: f64,
    /// Which way `F` turns things over.
    pub flip: Mirror,
    /// A click on a free end on a sheet starts a wire: KiCad's `drawing.auto_start_wires`.
    pub start_wires: bool,
}
impl Default for Editing {
    fn default() -> Self {
        Self { step: 90., flip: Mirror::Horizontal, start_wires: true }
    }
}

/// Above 0 and up to a whole turn, to the tenth of a degree that KiCad keeps.
pub fn step(text: &str) -> Result<f64, String> {
    let wrong = || "The step is a number of degrees from 0.1 to 360".to_owned();
    let text = text.trim();
    let text = text.strip_suffix("deg").or(text.strip_suffix('°')).unwrap_or(text).trim().replace(',', ".");
    let v: f64 = text.parse().map_err(|_| wrong())?;
    let v = (v * 10.).round() / 10.;
    if (0.1..=360.).contains(&v) { Ok(v) } else { Err(wrong()) }
}

impl Editing {
    fn file() -> Option<PathBuf> {
        crate::theme::settings_file("editing.json")
    }
    fn read(file: &Path) -> Option<Self> {
        let mut own: Self = serde_json::from_slice(&std::fs::read(file).ok()?).ok()?;
        own.step = step(&own.step.to_string()).unwrap_or(Self::default().step);
        Some(own)
    }
    fn write(self, file: &Path) -> Result<(), String> {
        let shown = |e: &dyn std::fmt::Display| format!("{}: {e}", file.display());
        std::fs::create_dir_all(file.parent().unwrap_or(Path::new("."))).map_err(|e| shown(&e))?;
        let text = serde_json::to_vec_pretty(&self).map_err(|e| shown(&e))?;
        std::fs::write(file, text).map_err(|e| shown(&e))
    }
    /// As it was left, or as KiCad has it at first.
    pub fn kept() -> Self {
        if cfg!(test) { Self::default() } else { Self::file().and_then(|f| Self::read(&f)).unwrap_or_default() }
    }
    pub fn remember(self) -> Result<(), String> {
        self.write(&Self::file().ok_or("There is no settings folder")?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_step_is_an_angle() {
        for (text, is) in [("45", 45.), (" 22,5 ", 22.5), ("30°", 30.), ("15 deg", 15.), ("360", 360.), ("7.46", 7.5)] {
            assert_eq!(step(text), Ok(is), "{text}");
        }
        for text in ["", "0", "-45", "0.04", "361", "NaN", "inf", "x"] {
            assert!(step(text).is_err(), "{text}");
        }
    }
    #[test]
    fn they_are_kept() {
        let folder = std::env::temp_dir().join(format!("blood-editing-{}", std::process::id()));
        let file = folder.join("deep/editing.json");
        assert_eq!(Editing::read(&file), None);
        let own = Editing { step: 22.5, flip: Mirror::Vertical, start_wires: false };
        own.write(&file).unwrap();
        assert_eq!(Editing::read(&file), Some(own));
        for (text, is) in [(r#"{"flip":"vertical"}"#, Some(Editing { flip: Mirror::Vertical, ..Editing::default() })), (r#"{"step":0}"#, Some(Editing::default())), ("{", None)] {
            std::fs::write(&file, text).unwrap();
            assert_eq!(Editing::read(&file), is, "{text}");
        }
        std::fs::remove_dir_all(folder).unwrap();
    }
}
