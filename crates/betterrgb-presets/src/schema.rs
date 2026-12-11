//! Preset metadata, typed UI controls and parameter values.
//!
//! These types are shared by the daemon (HTTP API), the CLI validator and the UI
//! (serialized as JSON).

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fmt;

/// 8-bit RGB color. Serialized as `"#rrggbb"`; also accepts `{ "r": .., "g": .., "b": .. }`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct Rgb {
    pub r: u8,
    pub g: u8,
    pub b: u8,
}

impl Rgb {
    pub const BLACK: Rgb = Rgb { r: 0, g: 0, b: 0 };

    pub const fn new(r: u8, g: u8, b: u8) -> Self {
        Rgb { r, g, b }
    }

    /// Parses `#rrggbb`, `rrggbb` or `#rgb`.
    pub fn parse_hex(s: &str) -> Option<Rgb> {
        let s = s.trim().trim_start_matches('#');
        let v = |i: usize, n: usize| u8::from_str_radix(&s[i..i + n], 16).ok();
        match s.len() {
            6 if s.is_ascii() => Some(Rgb::new(v(0, 2)?, v(2, 2)?, v(4, 2)?)),
            3 if s.is_ascii() => Some(Rgb::new(v(0, 1)? * 17, v(1, 1)? * 17, v(2, 1)? * 17)),
            _ => None,
        }
    }

    pub fn to_hex(self) -> String {
        format!("#{:02x}{:02x}{:02x}", self.r, self.g, self.b)
    }
}

impl Serialize for Rgb {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&self.to_hex())
    }
}

impl<'de> Deserialize<'de> for Rgb {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        #[serde(untagged)]
        enum Repr {
            Hex(String),
            Obj { r: u8, g: u8, b: u8 },
        }
        match Repr::deserialize(d)? {
            Repr::Hex(h) => Rgb::parse_hex(&h).ok_or_else(|| serde::de::Error::custom(format!("invalid color '{h}'"))),
            Repr::Obj { r, g, b } => Ok(Rgb::new(r, g, b)),
        }
    }
}

impl fmt::Display for Rgb {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.to_hex())
    }
}

/// Preset metadata (`meta` table in the preset file).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Default)]
pub struct PresetMeta {
    pub name: String,
    pub category: String,
    pub tags: Vec<String>,
    pub author: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub version: String,
}

/// Allowed preset categories. Keeps the gallery filters tidy.
pub const CATEGORIES: &[&str] = &[
    "Ambient", "Nature", "Abstract", "Retro", "Space", "Reactive", "Solid", "Utility",
];

/// A typed UI control declared by a preset (`controls` array in the preset file).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum Control {
    Slider {
        id: String,
        label: String,
        min: f64,
        max: f64,
        step: f64,
        default: f64,
    },
    Color {
        id: String,
        label: String,
        default: Rgb,
    },
    Toggle {
        id: String,
        label: String,
        default: bool,
    },
    Dropdown {
        id: String,
        label: String,
        options: Vec<String>,
        default: String,
    },
}

impl Control {
    pub fn id(&self) -> &str {
        match self {
            Control::Slider { id, .. }
            | Control::Color { id, .. }
            | Control::Toggle { id, .. }
            | Control::Dropdown { id, .. } => id,
        }
    }

    pub fn default_value(&self) -> ParamValue {
        match self {
            Control::Slider { default, .. } => ParamValue::Number(*default),
            Control::Color { default, .. } => ParamValue::Color(*default),
            Control::Toggle { default, .. } => ParamValue::Bool(*default),
            Control::Dropdown { default, .. } => ParamValue::Choice(default.clone()),
        }
    }

    /// Coerces/validates a value for this control. Numbers are clamped to the slider range.
    pub fn coerce(&self, v: &ParamValue) -> Result<ParamValue, String> {
        match (self, v) {
            (Control::Slider { min, max, .. }, ParamValue::Number(n)) => {
                if !n.is_finite() {
                    return Err(format!("{}: value must be finite", self.id()));
                }
                Ok(ParamValue::Number(n.clamp(*min, *max)))
            }
            (Control::Color { .. }, ParamValue::Color(c)) => Ok(ParamValue::Color(*c)),
            (Control::Color { .. }, ParamValue::Choice(s)) => Rgb::parse_hex(s)
                .map(ParamValue::Color)
                .ok_or_else(|| format!("{}: invalid color '{s}'", self.id())),
            (Control::Toggle { .. }, ParamValue::Bool(b)) => Ok(ParamValue::Bool(*b)),
            (Control::Dropdown { options, .. }, ParamValue::Choice(s)) => {
                if options.iter().any(|o| o == s) {
                    Ok(ParamValue::Choice(s.clone()))
                } else {
                    Err(format!("{}: '{s}' is not one of {:?}", self.id(), options))
                }
            }
            _ => Err(format!("{}: wrong value type", self.id())),
        }
    }
}

/// A parameter value as stored in config and sent over the API.
///
/// JSON form: numbers, booleans, `"#rrggbb"` strings for colors and plain strings for dropdowns.
#[derive(Clone, Debug, PartialEq)]
pub enum ParamValue {
    Number(f64),
    Bool(bool),
    Color(Rgb),
    Choice(String),
}

impl Serialize for ParamValue {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        match self {
            ParamValue::Number(n) => s.serialize_f64(*n),
            ParamValue::Bool(b) => s.serialize_bool(*b),
            ParamValue::Color(c) => s.serialize_str(&c.to_hex()),
            ParamValue::Choice(c) => s.serialize_str(c),
        }
    }
}

impl<'de> Deserialize<'de> for ParamValue {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let v = serde_json::Value::deserialize(d)?;
        match v {
            serde_json::Value::Number(n) => Ok(ParamValue::Number(n.as_f64().unwrap_or(0.0))),
            serde_json::Value::Bool(b) => Ok(ParamValue::Bool(b)),
            serde_json::Value::String(s) => Ok(match Rgb::parse_hex(&s) {
                Some(c) if s.starts_with('#') => ParamValue::Color(c),
                _ => ParamValue::Choice(s),
            }),
            other => Err(serde::de::Error::custom(format!("unsupported param value {other}"))),
        }
    }
}

pub type ParamMap = BTreeMap<String, ParamValue>;

/// Builds a full, validated parameter map: defaults overridden by any valid `overrides`.
/// Unknown keys and invalid values are dropped (so stale saved params never break a preset).
pub fn resolve_params(controls: &[Control], overrides: &ParamMap) -> ParamMap {
    controls
        .iter()
        .map(|c| {
            let v = overrides
                .get(c.id())
                .and_then(|v| c.coerce(v).ok())
                .unwrap_or_else(|| c.default_value());
            (c.id().to_string(), v)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hex_roundtrip() {
        assert_eq!(Rgb::parse_hex("#ff8000"), Some(Rgb::new(255, 128, 0)));
        assert_eq!(Rgb::parse_hex("0f0"), Some(Rgb::new(0, 255, 0)));
        assert_eq!(Rgb::parse_hex("#zzz"), None);
        assert_eq!(Rgb::new(1, 2, 3).to_hex(), "#010203");
    }

    #[test]
    fn param_json() {
        let m: ParamMap =
            serde_json::from_str(r##"{"a":1.5,"b":true,"c":"#00ff00","d":"fast"}"##).unwrap();
        assert_eq!(m["a"], ParamValue::Number(1.5));
        assert_eq!(m["b"], ParamValue::Bool(true));
        assert_eq!(m["c"], ParamValue::Color(Rgb::new(0, 255, 0)));
        assert_eq!(m["d"], ParamValue::Choice("fast".into()));
        let back = serde_json::to_string(&m).unwrap();
        assert!(back.contains("\"#00ff00\""));
    }

    #[test]
    fn resolve_clamps_and_drops() {
        let controls = vec![
            Control::Slider { id: "s".into(), label: "S".into(), min: 0.0, max: 1.0, step: 0.1, default: 0.5 },
            Control::Dropdown { id: "d".into(), label: "D".into(), options: vec!["x".into(), "y".into()], default: "x".into() },
        ];
        let mut o = ParamMap::new();
        o.insert("s".into(), ParamValue::Number(9.0));
        o.insert("d".into(), ParamValue::Choice("nope".into()));
        o.insert("zzz".into(), ParamValue::Bool(true));
        let r = resolve_params(&controls, &o);
        assert_eq!(r.len(), 2);
        assert_eq!(r["s"], ParamValue::Number(1.0));
        assert_eq!(r["d"], ParamValue::Choice("x".into()));
    }
}
