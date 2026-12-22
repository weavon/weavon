const READABLE_LIGHT: f64 = 0.4;
const ROUNDING: f64 = 1e-9;

pub(super) type Light = [f64; 3];

pub(super) const NO_LIGHT: Light = [0.0; 3];

pub(super) fn is_dark(light: Light) -> bool {
    most(light) < READABLE_LIGHT - ROUNDING
}

pub(super) fn most(light: Light) -> f64 {
    light.into_iter().fold(0.0, f64::max)
}

pub(super) fn through(first: Light, second: Light) -> Light {
    std::array::from_fn(|at| first[at] * second[at])
}

#[derive(Debug, Clone, Copy)]
pub(super) struct Color([f64; 3]);

impl Color {
    pub(super) const BLACK: Color = Color([0.0; 3]);
    pub(super) const WHITE: Color = Color([1.0; 3]);

    pub(super) fn from_components(components: &[f64]) -> Option<Self> {
        let color = match *components {
            [gray] => [gray; 3],
            [red, green, blue] => [red, green, blue],
            [cyan, magenta, yellow, black] => [cyan, magenta, yellow].map(|ink| 1.0 - ink - black),
            _ => return None,
        };
        Some(Color(color.map(|component| component.clamp(0.0, 1.0))))
    }

    fn brightness(self) -> f64 {
        let Color([red, green, blue]) = self;
        0.3 * red + 0.59 * green + 0.11 * blue
    }

    pub(super) fn contrast(self, other: Color) -> f64 {
        (self.brightness() - other.brightness()).abs()
    }

    pub(super) fn is_dark(self) -> bool {
        self.brightness() <= 0.5
    }

    pub(super) fn is_white(self) -> bool {
        self.0.iter().all(|&component| component >= 0.8)
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) enum Blend {
    Normal,
    /// `/Multiply` and `/Darken`, which make no color lighter.
    Multiply,
    Other,
}

#[derive(Debug, Clone, Copy)]
pub(super) struct Ink {
    pub(super) known_color: Option<Color>,
    pub(super) opacity: f64,
    is_device: bool,
}

impl Ink {
    pub(super) fn new(known_color: Option<Color>, opacity: f64) -> Self {
        Ink {
            known_color,
            opacity,
            is_device: true,
        }
    }

    pub(super) fn set_space(&mut self, is_device: bool) {
        self.is_device = is_device;
        self.known_color = is_device.then_some(Color::BLACK);
    }

    pub(super) fn set_device_color(&mut self, components: &[f64]) {
        self.is_device = true;
        self.set_color(components);
    }

    pub(super) fn set_color(&mut self, components: &[f64]) {
        self.known_color = Color::from_components(components).filter(|_| self.is_device);
    }

    pub(super) fn light(&self, blend: Blend) -> Light {
        let clear = 1.0 - self.opacity;
        match (blend, self.known_color) {
            (Blend::Multiply, Some(Color(color))) => {
                color.map(|component| clear + self.opacity * component)
            }
            _ => [clear; 3],
        }
    }

    pub(super) fn over(&self, below: Color, blend: Blend) -> Option<Color> {
        let Color(own) = self.known_color?;
        let own = match blend {
            Blend::Normal => own.map(|component| component * self.opacity),
            Blend::Multiply => [0.0; 3],
            Blend::Other => return None,
        };
        let below = through(below.0, self.light(blend));
        Some(Color(std::array::from_fn(|at| below[at] + own[at])))
    }
}
