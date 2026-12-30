use crate::{
    DrawingError::InvalidGeometry,
    Fuel, Result,
    colors::COLORS,
    units::round,
    xml::{Document, Node},
};
use weavon_base::math::{linear_to_srgb, srgb_to_linear};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Color {
    pub rgb: [u8; 3],
    pub alpha: i32,
}
impl Color {
    pub const BLACK: Self = Self::opaque([0; 3]);
    pub const fn opaque(rgb: [u8; 3]) -> Self {
        Self { rgb, alpha: 100000 }
    }
}
const SLOTS: [&str; 12] = [
    "dk1", "lt1", "dk2", "lt2", "accent1", "accent2", "accent3", "accent4", "accent5", "accent6",
    "hlink", "folHlink",
];
fn slot(name: &str) -> Option<usize> {
    SLOTS.iter().position(|&x| x == name)
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ThemePalette {
    pub colors: [Color; 12],
    map: [usize; 12],
}
impl Default for ThemePalette {
    fn default() -> Self {
        Self {
            colors: [
                0u32, 0xffffff, 0x44546a, 0xe7e6e6, 0x4472c4, 0xed7d31, 0xa5a5a5, 0xffc000,
                0x5b9bd5, 0x70ad47, 0x0563c1, 0x954f72,
            ]
            .map(|n| {
                let [_, r, g, b] = n.to_be_bytes();
                Color::opaque([r, g, b])
            }),
            map: core::array::from_fn(|i| i),
        }
    }
}
fn percent(raw: &str) -> f64 {
    let (v, scale) = raw.strip_suffix('%').map_or((raw, 100000.), |s| (s, 100.));
    v.parse::<f64>()
        .ok()
        .filter(|v| v.is_finite())
        .unwrap_or(0.)
        .clamp(-1e12, 1e12)
        / scale
}
fn hue_to_rgb([h, s, l]: [f64; 3]) -> [f64; 3] {
    let l = l.clamp(0., 1.);
    let span = (1. - (2. * l - 1.).abs()) * s.clamp(0., 1.);
    [0., 4., 2.].map(|shift| {
        let pos = ((h + shift) % 6. + 6.) % 6.;
        l + span * (((pos - 3.).abs() - 1.).clamp(0., 1.) - 0.5)
    })
}
fn hsl([r, g, b]: [f64; 3]) -> [f64; 3] {
    let hi = r.max(g).max(b);
    let lo = r.min(g).min(b);
    let d = hi - lo;
    let l = (hi + lo) / 2.;
    if d == 0. {
        return [0., 0., l];
    }
    let h = if r == hi {
        (g - b) / d
    } else if g == hi {
        2. + (b - r) / d
    } else {
        4. + (r - g) / d
    };
    [(h + 6.) % 6., d / (1. - (2. * l - 1.).abs()), l]
}
impl<'a> Node<'a> {
    pub(crate) fn fill(self) -> Option<Self> {
        self.children()
            .find(|n| matches!(n.name(), "solidFill" | "gradFill" | "pattFill"))
            .map(|n| {
                if n.name() == "pattFill" {
                    n.child("fgClr").unwrap_or(n)
                } else {
                    n
                }
            })
    }
}

fn system_color(key: &str) -> Result<[u8; 3]> {
    let rgb: u32 = match key {
        "windowText" | "btnText" | "captionText" | "infoText" | "menuText" => 0x000000,
        "window" | "btnHighlight" | "highlightText" => 0xffffff,
        "highlight" | "menuHighlight" => 0x0078d7,
        "hotLight" => 0x0066cc,
        "grayText" | "btnShadow" => 0x808080,
        "btnFace" | "menu" | "menuBar" => 0xf0f0f0,
        "activeBorder" => 0xb4b4b4,
        "activeCaption" => 0x99b4d1,
        "appWorkspace" => 0xababab,
        "background" => 0x000000,
        "gradientActiveCaption" => 0xb9d1ea,
        "gradientInactiveCaption" => 0xd7e4f2,
        "inactiveBorder" => 0xf4f7fc,
        "inactiveCaption" => 0xbfcddb,
        "inactiveCaptionText" => 0x434e54,
        "infoBk" => 0xffffe1,
        "scrollBar" => 0xc8c8c8,
        "windowFrame" => 0x646464,
        "3dDkShadow" => 0x696969,
        "3dLight" => 0xe3e3e3,
        _ => return Err(InvalidGeometry("system color")),
    };
    let [_, r, g, b] = rgb.to_be_bytes();
    Ok([r, g, b])
}
impl ThemePalette {
    pub fn from_xml(input: &str, f: &mut Fuel) -> Result<Self> {
        let mut theme = Self::default();
        theme.apply_xml(input, f)?;
        Ok(theme)
    }
    pub fn apply_xml(&mut self, input: &str, f: &mut Fuel) -> Result<()> {
        let doc = Document::parse(input, f)?;
        for n in doc.root().all() {
            f.step(1)?;
            match n.name() {
                "clrScheme" => {
                    for child in n.children() {
                        if let Some(i) = slot(child.name())
                            && let Some(c) = self.paint(child, f)?
                        {
                            self.colors[i] = c
                        }
                    }
                }
                "clrMap" | "overrideClrMapping" => {
                    for (i, k) in SLOTS.iter().enumerate() {
                        let key = ["tx1", "bg1", "tx2", "bg2"].get(i).unwrap_or(k);
                        if let Some(j) = slot(n.get(key)) {
                            self.map[i] = j
                        }
                    }
                }
                _ => {}
            }
        }
        Ok(())
    }
    pub fn scheme(&self, key: &str) -> Option<Color> {
        let i = match key {
            "phClr" | "tx1" => 0,
            "bg1" => 1,
            "tx2" => 2,
            "bg2" => 3,
            _ => {
                let i = slot(key)?;
                if i < 4 {
                    return Some(self.colors[i]);
                }
                i
            }
        };
        Some(self.colors[self.map[i]])
    }
    pub fn resolve_xml(&self, input: &str, f: &mut Fuel) -> Result<Color> {
        let doc = Document::parse(input, f)?;
        self.paint(doc.root(), f)?
            .ok_or(InvalidGeometry("missing color"))
    }
    pub(crate) fn paint(&self, container: Node<'_>, f: &mut Fuel) -> Result<Option<Color>> {
        let Some(n) = container.all().find(|n| {
            matches!(
                n.name(),
                "schemeClr" | "srgbClr" | "scrgbClr" | "hslClr" | "prstClr" | "sysClr"
            )
        }) else {
            return Ok(None);
        };
        let key = n.get("val");
        let mut alpha = 1.;
        let channels = |rgb: [u8; 3]| rgb.map(|x| x as f64 / 255.);
        let mut rgb = match n.name() {
            "sysClr" if n.attr("lastClr").is_none() => channels(system_color(key)?),
            "schemeClr" => {
                let c = self.scheme(key).ok_or(InvalidGeometry("theme color"))?;
                alpha = c.alpha as f64 / 100000.;
                channels(c.rgb)
            }
            "scrgbClr" => ["r", "g", "b"].map(|k| linear_to_srgb(percent(n.get(k)).clamp(0., 1.))),
            "hslClr" => hue_to_rgb([
                n.int("hue", 0) as f64 / 3600000.,
                percent(n.get("sat")),
                percent(n.get("lum")),
            ]),
            "prstClr" => channels(
                COLORS[COLORS
                    .binary_search_by_key(&key, |a| a.0)
                    .map_err(|_| InvalidGeometry("preset color"))?]
                .1,
            ),
            _ => {
                let hex = n.attr("lastClr").unwrap_or(key);
                if hex.len() != 6 || !hex.bytes().all(|c| c.is_ascii_hexdigit()) {
                    return Err(InvalidGeometry("sRGB hex"));
                }
                let [_, r, g, b] = u32::from_str_radix(hex, 16)
                    .map_err(|_| InvalidGeometry("sRGB"))?
                    .to_be_bytes();
                channels([r, g, b])
            }
        };
        for m in n.children() {
            f.step(1)?;
            let v = percent(m.get("val"));
            match m.name() {
                "alpha" => alpha = v,
                "alphaOff" => alpha += v,
                "alphaMod" => alpha *= v,
                "tint" | "shade" => {
                    rgb = rgb.map(|x| {
                        let v = v.clamp(0., 1.);
                        linear_to_srgb(
                            srgb_to_linear(x) * v + if m.name() == "tint" { 1. - v } else { 0. },
                        )
                    })
                }
                other => {
                    let mut h = hsl(rgb);
                    match other {
                        "lumMod" => h[2] *= v,
                        "lumOff" => h[2] += v,
                        "satMod" => h[1] *= v,
                        "satOff" => h[1] += v,
                        "hueMod" => h[0] *= v,
                        "hueOff" => h[0] += m.int("val", 0) as f64 / 3600000.,
                        _ => continue,
                    }
                    rgb = hue_to_rgb(h)
                }
            }
            alpha = alpha.clamp(0., 1.);
        }
        Ok(Some(Color {
            rgb: rgb.map(|x| round(x * 255.) as u8),
            alpha: round(alpha * 100000.) as i32,
        }))
    }
}
