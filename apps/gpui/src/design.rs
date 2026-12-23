// The platform and the comparison surface consume the same values.
use serde::Deserialize;

#[derive(Deserialize, Debug)]
#[serde(deny_unknown_fields)]
pub struct Design {
    pub light: Palette,
    pub dark: Palette,
    pub metrics: Metrics,
}

#[derive(Deserialize, Debug)]
#[serde(deny_unknown_fields)]
pub struct Palette {
    pub canvas: String,
    pub panel: String,
    pub text: String,
    pub secondary: String,
    pub hover: String,
    pub stroke: String,
    pub focus: String,
}

#[derive(Deserialize, Debug)]
#[serde(deny_unknown_fields)]
pub struct Metrics {
    pub unit: f32,
    pub gap: f32,
    pub inset: f32,
    pub control: f32,
    pub bar: f32,
    pub radius: f32,
    pub body: f32,
    pub line: f32,
    pub title: f32,
    pub ring: f32,
}

impl Design {
    pub fn load() -> Self {
        serde_json::from_str(include_str!("../design.json")).expect("checked-in design tokens")
    }
    pub fn palette(&self, dark: bool) -> &Palette {
        if dark { &self.dark } else { &self.light }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn luminance(s: &str) -> f64 {
        assert_eq!(s.len(), 6);
        [0.2126, 0.7152, 0.0722]
            .iter()
            .enumerate()
            .map(|(i, w)| {
                let channel = u8::from_str_radix(&s[i * 2..i * 2 + 2], 16).unwrap() as f64 / 255.;
                w * if channel <= 0.04045 {
                    channel / 12.92
                } else {
                    ((channel + 0.055) / 1.055).powf(2.4)
                }
            })
            .sum()
    }
    #[test]
    fn contrast_including_hover_and_focus() {
        let design = Design::load();
        for dark in [false, true] {
            let p = design.palette(dark);
            for surface in [&p.canvas, &p.panel, &p.hover] {
                for (ink, minimum) in [(&p.text, 4.5), (&p.secondary, 4.5), (&p.focus, 3.)] {
                    let (a, b) = (luminance(ink), luminance(surface));
                    assert!(
                        (a.max(b) + 0.05) / (a.min(b) + 0.05) >= minimum,
                        "{ink} on {surface}"
                    );
                }
            }
            assert_ne!(luminance(&p.stroke), luminance(&p.canvas));
        }
    }
    #[test]
    fn consistent_control_geometry() {
        let m = Design::load().metrics;
        assert!(m.control >= 32. && m.bar >= m.control + 2. * m.gap);
        assert!(m.ring >= 2. && m.line >= m.body && m.title > m.body);
        for x in [m.inset, m.gap, m.control, m.bar, m.radius, m.line] {
            assert_eq!(x % m.unit, 0.);
        }
    }
}
