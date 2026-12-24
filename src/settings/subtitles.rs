use crate::settings::anchor::Anchor;
use eframe::egui::{Align2, Color32, Vec2, vec2};
use serde::{Deserialize, Deserializer, Serialize};

#[derive(Deserialize, Serialize, Clone, PartialEq, Eq, Hash)]
#[serde(default)]
pub struct SettingsUI {
    pub(crate) max_blocks: usize,
    #[serde(deserialize_with = "deserialize_pair_as_i32")]
    pub(crate) offset: (i32, i32),
    pub(crate) anchor: Anchor,
    pub(crate) font_size: usize,
    pub(crate) background_color: [u8; 4],
    pub(crate) text_color: [u8; 3],
    pub(crate) enable_high_priority: bool,
    pub(crate) is_text_outline: bool,
    pub(crate) max_lines: usize,
    pub(crate) monitor: Option<String>,
}

impl SettingsUI {
    pub const DEFAULT_BACKGROUND_COLOR: [u8; 4] = [0, 0, 0, 150];
    pub const DEFAULT_TEXT_COLOR: [u8; 3] = [255, 255, 0]; // yellow
}

impl Default for SettingsUI {
    fn default() -> Self {
        Self {
            enable_high_priority: true,
            offset: (0, -30),
            anchor: Anchor::CenterBottom,
            font_size: 21,
            background_color: Self::DEFAULT_BACKGROUND_COLOR,
            text_color: Self::DEFAULT_TEXT_COLOR,
            max_blocks: 3,
            is_text_outline: false,
            max_lines: 3,
            monitor: None,
        }
    }
}

impl SettingsUI {
    pub fn text_color(&self) -> Color32 {
        let color = self.text_color;
        Color32::from_rgb(color[0], color[1], color[2])
    }

    pub fn background_color(&self) -> Color32 {
        let color = self.background_color;
        Color32::from_rgba_unmultiplied(color[0], color[1], color[2], color[3])
    }

    pub fn get_anchor(&self) -> (Align2, Vec2) {
        (
            self.anchor.align(),
            vec2(self.offset.0 as f32, self.offset.1 as f32),
        )
    }
}

fn deserialize_pair_as_i32<'de, D>(deserializer: D) -> Result<(i32, i32), D::Error>
where
    D: Deserializer<'de>,
{
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Num {
        Int(i32),
        Float(f32),
    }

    impl Num {
        fn into_i32(self) -> i32 {
            match self {
                Num::Int(v) => v,
                Num::Float(v) => v.round() as i32,
            }
        }
    }

    let (a, b) = <(Num, Num)>::deserialize(deserializer)?;
    Ok((a.into_i32(), b.into_i32()))
}
