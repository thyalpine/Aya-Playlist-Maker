use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Serialize, Deserialize, Clone, Copy, Debug)]
pub enum Resolution {
    Sd480,
    Hd720,
    Hd1080,
}

impl Resolution {
    pub fn size(self) -> (u32, u32) {
        match self {
            Resolution::Sd480 => (854, 480),
            Resolution::Hd720 => (1280, 720),
            Resolution::Hd1080 => (1920, 1080),
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Watermark {
    pub path: PathBuf,
    pub x: f32,
    pub y: f32,
    pub width: f32,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Clip {
    pub path: PathBuf,
    pub trim_start: Option<f64>,
    pub trim_end: Option<f64>,
    pub show_watermark: bool,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Profile {
    pub resolution: Resolution,
    pub watermark: Option<Watermark>,
    pub clips: Vec<Clip>,
}

impl Profile {
    /// Saves the profile as a human-readable .apm file.
    pub fn save(&self, path: &str) -> Result<(), String> {
        let json = serde_json::to_string_pretty(self).map_err(|e| e.to_string())?;
        std::fs::write(path, json).map_err(|e| format!("could not write {path}: {e}"))
    }

    /// Loads a profile from a .apm file.
    pub fn load(path: &str) -> Result<Profile, String> {
        let text = std::fs::read_to_string(path)
            .map_err(|e| format!("could not read {path}: {e}"))?;
        serde_json::from_str(&text)
            .map_err(|e| format!("{path} is not a valid .apm file: {e}"))
    }
}
