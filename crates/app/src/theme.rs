//! Colores. En Omarchy se toman del tema activo y cambian con él; en los demás
//! sitios, los propios de Lupa en claro u oscuro.

use std::collections::HashMap;
use std::path::PathBuf;

use iced::theme::Mode;
use iced::{Color, color};
use lupa_core::Kind;
use lupa_core::config::Appearance;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Palette {
    pub background: Color,
    /// Un paso por encima del fondo: campos, botones, panel.
    pub surface: Color,
    pub selection: Color,
    pub line: Color,
    pub text: Color,
    pub muted: Color,
    pub accent: Color,
    /// Texto sobre el color de acento.
    pub on_accent: Color,
    /// Rotulador con el que se marca lo encontrado.
    pub marker: Color,
    pub on_marker: Color,
    pub danger: Color,
    kinds: [Color; 8],
    pub radius: f32,
}

impl Palette {
    pub fn resolve(choice: Appearance, system: Mode) -> Palette {
        match choice {
            Appearance::Dark => Self::dark(),
            Appearance::Light => Self::light(),
            Appearance::Auto => Self::omarchy().unwrap_or(match system {
                Mode::Light => Self::light(),
                _ => Self::dark(),
            }),
        }
    }

    pub fn kind(&self, kind: Kind) -> Color {
        self.kinds[kind as usize]
    }

    /// El ámbar viene de la primera versión de Lupa.
    fn dark() -> Palette {
        Palette {
            background: color!(0x1c1d1f),
            surface: color!(0x26282b),
            selection: color!(0x31343a),
            line: color!(0x34373b),
            text: color!(0xe9e8e4),
            muted: color!(0x9b9d9f),
            accent: color!(0xf0ad3e),
            on_accent: color!(0x221803),
            marker: color!(0x6b4a0f),
            on_marker: color!(0xffe2a8),
            danger: color!(0xef7f72),
            kinds: [
                color!(0x8fb8ef),
                color!(0x86c98f),
                color!(0xeb9c6d),
                color!(0xd69be0),
                color!(0x7dc8c5),
                color!(0xe58fa6),
                color!(0xb9ac8b),
                color!(0x9b9d9f),
            ],
            radius: 6.0,
        }
    }

    fn light() -> Palette {
        Palette {
            background: color!(0xfcfcfb),
            surface: color!(0xf1f1ef),
            selection: color!(0xe6e7e8),
            line: color!(0xdcdddc),
            text: color!(0x202224),
            muted: color!(0x65686b),
            accent: color!(0x9a5b00),
            on_accent: color!(0xffffff),
            marker: color!(0xffdc85),
            on_marker: color!(0x3a2500),
            danger: color!(0xb3372a),
            kinds: [
                color!(0x2f62ad),
                color!(0x2c7a3a),
                color!(0xad5417),
                color!(0x8b429a),
                color!(0x17736f),
                color!(0xa93b5a),
                color!(0x716339),
                color!(0x65686b),
            ],
            radius: 6.0,
        }
    }

    fn omarchy() -> Option<Palette> {
        let raw = std::fs::read_to_string(omarchy_dir()?.join("theme/colors.toml")).ok()?;
        let mut palette = Self::from_omarchy(&raw)?;
        palette.radius = hyprland_rounding().unwrap_or(0.0).min(10.0);
        Some(palette)
    }

    fn from_omarchy(raw: &str) -> Option<Palette> {
        let table: toml::Table = toml::from_str(raw).ok()?;
        let colors: HashMap<&str, Color> = table
            .iter()
            .filter_map(|(key, value)| Some((key.as_str(), value.as_str()?.parse().ok()?)))
            .collect();
        let get = |key: &str| colors.get(key).copied();
        let (background, text) = (get("background")?, get("foreground")?);
        let accent = get("accent").unwrap_or(text);
        let or_accent = |key: &str| get(key).unwrap_or(accent);
        let marker = mix(background, or_accent("yellow"), 0.35);
        Some(Palette {
            background,
            surface: mix(background, text, 0.06),
            selection: mix(background, text, 0.14),
            line: mix(background, text, 0.16),
            text: get("bright_foreground").unwrap_or(text),
            // Los temas traen un gris propio, pero a menudo no se lee.
            muted: mix(background, text, 0.68),
            accent,
            on_accent: readable_on(accent),
            marker,
            on_marker: readable_on(marker),
            danger: or_accent("red"),
            kinds: [
                or_accent("blue"),
                or_accent("green"),
                or_accent("orange"),
                or_accent("magenta"),
                or_accent("cyan"),
                or_accent("red"),
                or_accent("yellow"),
                mix(background, text, 0.68),
            ],
            radius: 0.0,
        })
    }

    pub fn to_iced(self) -> iced::Theme {
        iced::Theme::custom(
            "Lupa",
            iced::theme::Palette {
                background: self.background,
                text: self.text,
                primary: self.accent,
                success: self.accent,
                warning: self.accent,
                danger: self.danger,
            },
        )
    }
}

/// Carpeta que Omarchy actualiza en cada cambio de tema.
pub fn omarchy_dir() -> Option<PathBuf> {
    if !cfg!(target_os = "linux") {
        return None;
    }
    let home = std::env::home_dir()?;
    [".local/state/omarchy/current", ".config/omarchy/current"]
        .iter()
        .map(|dir| home.join(dir))
        .find(|dir| dir.join("theme/colors.toml").exists())
}

/// Las esquinas de Lupa van como las de las demás ventanas.
fn hyprland_rounding() -> Option<f32> {
    std::env::var_os("HYPRLAND_INSTANCE_SIGNATURE")?;
    let out = std::process::Command::new("hyprctl")
        .args(["getoption", "decoration:rounding", "-j"])
        .output()
        .ok()?;
    let value: serde_json::Value = serde_json::from_slice(&out.stdout).ok()?;
    Some(value["int"].as_i64()? as f32)
}

fn mix(from: Color, to: Color, amount: f32) -> Color {
    let blend = |a: f32, b: f32| a + (b - a) * amount;
    Color::from_rgb(blend(from.r, to.r), blend(from.g, to.g), blend(from.b, to.b))
}

fn readable_on(color: Color) -> Color {
    if color.relative_luminance() > 0.22 { color!(0x111111) } else { color!(0xf7f7f7) }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn contrast(a: Color, b: Color) -> f32 {
        let (a, b) = (a.relative_luminance(), b.relative_luminance());
        (a.max(b) + 0.05) / (a.min(b) + 0.05)
    }

    fn check(name: &str, p: Palette) {
        for (what, fg, bg, min) in [
            ("texto", p.text, p.background, 7.0),
            ("texto elegido", p.text, p.selection, 7.0),
            ("secundario", p.muted, p.background, 4.5),
            ("botón", p.on_accent, p.accent, 4.5),
            ("marca", p.on_marker, p.marker, 4.5),
        ] {
            let ratio = contrast(fg, bg);
            assert!(ratio >= min, "{name}, {what}: {ratio:.2}");
        }
        for color in p.kinds {
            assert!(contrast(color, p.background) >= 3.0, "{name}: {color:?}");
        }
    }

    #[test]
    fn own_palettes_are_readable() {
        check("oscuro", Palette::dark());
        check("claro", Palette::light());
    }

    #[test]
    fn omarchy_themes_load_even_if_incomplete() {
        let p = Palette::from_omarchy(
            "background = \"#1a1b26\"\nforeground = \"#a9b1d6\"\naccent = \"#7aa2f7\"\nmode = \"dark\"",
        )
        .unwrap();
        assert_eq!(p.accent, color!(0x7aa2f7));
        assert!(contrast(p.on_accent, p.accent) > 4.5);
        assert!(Palette::from_omarchy("nada = 1").is_none());
    }
}
