use weavon_vector_raster::{Command::*, *};

pub fn fuel() -> Fuel {
    Fuel::new(1024 << 20, 3_900_000_000, 64)
}

pub struct Faces {
    pub sans: Vec<u8>,
    pub serif: Vec<u8>,
}
impl Faces {
    #[cfg(not(target_arch = "wasm32"))]
    pub fn load() -> Self {
        let read = |key, name| {
            std::fs::read(
                std::env::var(key)
                    .unwrap_or_else(|_| format!("/System/Library/Fonts/Supplemental/{name}")),
            )
            .unwrap()
        };
        Self {
            sans: read("RASTER_TTF", "Arial.ttf"),
            serif: read("RASTER_CFF", "STIXGeneral.otf"),
        }
    }
    #[cfg(target_arch = "wasm32")]
    pub fn load() -> Self {
        Self {
            sans: include_bytes!(env!("RASTER_TTF")).to_vec(),
            serif: include_bytes!(env!("RASTER_CFF")).to_vec(),
        }
    }
}

struct Face<'a> {
    font: Font<'a>,
    metrics: &'a [u8],
    first: u16,
}
impl<'a> Face<'a> {
    fn new(data: &'a [u8], first: u16, f: &mut Fuel) -> Result<Self> {
        let font = Font::parse(data, f)?;
        let record = data[12..]
            .chunks(16)
            .find(|r| r.starts_with(b"hmtx"))
            .ok_or(Error::Font)?;
        let offset = u32::from_be_bytes(record[8..12].try_into().unwrap());
        Ok(Self {
            font,
            metrics: &data[offset as usize..],
            first,
        })
    }
    fn label(&self, c: &mut Canvas, s: &str, style: Text, f: &mut Fuel) -> Result<()> {
        let run = s.bytes().map(|b| {
            let id = u16::from(b) - 32 + self.first;
            let i = usize::from(id) * 4;
            let advance = u16::from_be_bytes([self.metrics[i], self.metrics[i + 1]]);
            (id, 0, 0, i32::from(advance), 0)
        });
        c.shaped(&self.font, run, style, f)
    }
}
const INK: Color = Color(23, 43, 61, 255);
const BLUE: Color = Color(14, 102, 143, 255);
const TEAL: Color = Color(14, 176, 150, 255);
const ORANGE: Color = Color(231, 105, 56, 255);
const PAPER: Color = Color(249, 248, 243, 255);
pub fn render(dpi: u32, faces: &Faces, f: &mut Fuel) -> Result<Canvas> {
    let k = dpi as f64 / 72.;
    let m = Affine::scale(k, k);
    let mut c = Canvas::new(612 * dpi / 72, 792 * dpi / 72, f)?;
    let sans = Face::new(&faces.sans, 3, f)?;
    let serif = Face::new(&faces.serif, 1, f)?;
    let text = |x, y, size, color| Text {
        origin: Point(x, y),
        size,
        dpi: dpi as f64,
        color,
        ..Text::default()
    };
    let comp = Composite::default();
    let nz = FillRule::NonZero;
    c.fill(&rectangle(0., 0., 612., 792.), m, nz, PAPER.into(), comp, f)?;
    c.fill(&rectangle(44., 44., 524., 1.), m, nz, INK.into(), comp, f)?;
    sans.label(
        &mut c,
        "FIELD NOTES    /    07",
        text(44., 66., 10., INK),
        f,
    )?;
    sans.label(&mut c, "APRIL   2026", text(507., 66., 9., BLUE), f)?;
    serif.label(&mut c, "Light on the water", text(42., 131., 48., INK), f)?;
    sans.label(
        &mut c,
        "Hourly readings from three stations along the estuary.",
        text(46., 158., 13., INK),
        f,
    )?;
    let box_path = rectangle(44., 188., 524., 288.);
    let stops = [
        Stop(0., Color(214, 239, 235, 255)),
        Stop(1., Color(238, 240, 249, 255)),
    ];
    let sky = Paint::Gradient {
        kind: Gradient::Linear(Point(44. * k, 188. * k), Point(568. * k, 476. * k)),
        stops: &stops,
        space: Space::Srgb,
        spread: Spread::Pad,
    };
    c.fill(&box_path, m, nz, sky, comp, f)?;
    c.push_clip(&box_path, m, nz, f)?;
    c.push_clip(&circle(Point(315., 292.), 308.), m, nz, f)?;
    let mut mask = Canvas::new(c.size().0, c.size().1, f)?;
    let fade = [Stop(0., Color::WHITE), Stop(1., Color::TRANSPARENT)];
    mask.fill(
        &box_path,
        m,
        nz,
        Paint::Gradient {
            kind: Gradient::Linear(Point(0., 280. * k), Point(0., 486. * k)),
            stops: &fade,
            space: Space::Srgb,
            spread: Spread::Pad,
        },
        comp,
        f,
    )?;
    c.push_mask(mask.soft_mask(MaskMode::Alpha, f)?, f)?;
    drop(mask);
    let wave = [
        MoveTo(Point(20., 387.)),
        CubicTo(Point(108., 380.), Point(144., 176.), Point(258., 316.)),
        CubicTo(Point(380., 448.), Point(432., 112.), Point(610., 279.)),
    ];
    let area = [
        wave[0],
        wave[1],
        wave[2],
        LineTo(Point(610., 500.)),
        LineTo(Point(20., 500.)),
        Close,
    ];
    let colors = [Stop(0., TEAL), Stop(0.7, BLUE), Stop(1., INK)];
    c.fill(
        &area,
        m,
        nz,
        Paint::Gradient {
            kind: Gradient::Radial {
                start: Point(130. * k, 290. * k),
                r0: 0.,
                end: Point(245. * k, 250. * k),
                r1: 360. * k,
            },
            stops: &colors,
            spread: Spread::Pad,
            space: Space::Srgb,
        },
        Composite {
            blend: Blend::Multiply,
            opacity: 195,
            ..comp
        },
        f,
    )?;
    c.pop_mask()?;
    for j in 0..5 {
        let y = 230. + j as f64 * 50.;
        c.stroke(
            &[MoveTo(Point(56., y)), LineTo(Point(556., y))],
            m,
            Stroke {
                width: 0.65,
                dash: &[3., 4.],
                ..Stroke::default()
            },
            Color(40, 75, 100, 94).into(),
            comp,
            f,
        )?;
    }
    c.stroke(
        &wave,
        m,
        Stroke {
            width: 2.,
            join: Join::Round,
            ..Stroke::default()
        },
        BLUE.into(),
        comp,
        f,
    )?;
    let mut line = vec![];
    for (j, y) in [
        368., 336., 324., 352., 298., 301., 295., 275., 294., 262., 267., 218.,
    ]
    .into_iter()
    .enumerate()
    {
        let p = Point(66. + j as f64 * 43.5, y);
        line.push(if j == 0 { MoveTo(p) } else { LineTo(p) });
    }
    c.stroke(
        &line,
        m,
        Stroke {
            width: 2.2,
            join: Join::Round,
            ..Stroke::default()
        },
        ORANGE.into(),
        comp,
        f,
    )?;
    for cmd in line {
        if let MoveTo(p) | LineTo(p) = cmd {
            c.fill(&circle(p, 4.), m, nz, ORANGE.into(), comp, f)?;
            c.fill(&circle(p, 1.8), m, nz, PAPER.into(), comp, f)?;
        }
    }
    c.pop_mask()?;
    c.pop_mask()?;
    for (j, hour) in ["06", "08", "10", "12", "14", "16", "18"]
        .iter()
        .enumerate()
    {
        sans.label(&mut c, hour, text(54. + j as f64 * 82., 495., 10., INK), f)?;
    }
    c.begin_group(
        Group {
            isolated: true,
            knockout: false,
        },
        f,
    )?;
    for (center, color) in [
        (Point(96., 572.), TEAL),
        (Point(135., 572.), ORANGE),
        (Point(115., 607.), BLUE),
    ] {
        c.fill(
            &circle(center, 39.),
            m,
            nz,
            color.into(),
            Composite {
                blend: Blend::Multiply,
                opacity: 210,
                ..comp
            },
            f,
        )?;
    }
    c.end_group(comp, f)?;
    serif.label(&mut c, "An afternoon rise", text(211., 555., 26., INK), f)?;
    for (i, s) in [
        "The west bank stayed in shade through the morning.",
        "At noon the tide turned. By four, the two outer stations",
        "recorded their highest readings of the day.",
    ]
    .iter()
    .enumerate()
    {
        sans.label(&mut c, s, text(212., 581. + i as f64 * 17., 12., INK), f)?;
    }
    c.fill(&rectangle(44., 683., 524., 1.), m, nz, INK.into(), comp, f)?;
    for (j, (label, color, value)) in [
        ("WEST BANK", BLUE, "14.6"),
        ("INLET", TEAL, "18.2"),
        ("EAST BANK", ORANGE, "21.7"),
    ]
    .iter()
    .enumerate()
    {
        let x = 44. + j as f64 * 181.;
        sans.label(&mut c, label, text(x, 709., 9., INK), f)?;
        serif.label(&mut c, value, text(x, 745., 29., *color), f)?;
    }
    Ok(c)
}
