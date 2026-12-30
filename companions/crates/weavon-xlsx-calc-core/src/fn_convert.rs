use crate::eval::{Eval, Stop, number};
use crate::operand::{Args, Operand};
use crate::value::ExcelError;

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Mass,
    Length,
    Time,
    Pressure,
    Force,
    Energy,
    Power,
    Magnetism,
    Temperature,
    Volume,
    Area,
    Information,
    Speed,
}

use Kind::{
    Area, Energy, Force, Information, Length, Magnetism, Mass, Power, Pressure, Speed, Temperature,
    Time, Volume,
};

/// The names of a unit, its size in the base unit of its kind, and the power of
/// a metric prefix. The power is 0 for a unit that takes no prefix.
type Unit = (&'static str, Kind, f64, i32);

const INCH: f64 = 0.0254;
const POINT: f64 = INCH / 72.0;
const LIGHT_YEAR: f64 = 9.460_730_472_580_8e15;
const SURVEY_MILE: f64 = 6_336_000.0 / 3_937.0;

static UNITS: [Unit; 104] = [
    ("g", Mass, 1.0, 1),
    ("sg", Mass, 14_593.902_937_206_4, 0),
    ("lbm", Mass, 453.592_37, 0),
    ("u", Mass, 1.660_538_782_834e-24, 1),
    ("ozm", Mass, 28.349_523_125, 0),
    ("grain", Mass, 0.064_798_91, 0),
    ("cwt shweight", Mass, 45_359.237, 0),
    ("uk_cwt lcwt hweight", Mass, 50_802.345_44, 0),
    ("stone", Mass, 6_350.293_18, 0),
    ("ton", Mass, 907_184.74, 0),
    ("uk_ton LTON brton", Mass, 1_016_046.908_8, 0),
    ("m", Length, 1.0, 1),
    ("mi", Length, 1_609.344, 0),
    ("Nmi", Length, 1_852.0, 0),
    ("in", Length, INCH, 0),
    ("ft", Length, 0.3048, 0),
    ("yd", Length, 0.9144, 0),
    ("ang", Length, 1e-10, 1),
    ("ell", Length, 1.143, 0),
    ("ly", Length, LIGHT_YEAR, 1),
    ("parsec pc", Length, 3.085_677_581_281_55e16, 1),
    ("Picapt Pica", Length, POINT, 0),
    ("pica", Length, INCH / 6.0, 0),
    ("survey_mi", Length, SURVEY_MILE, 0),
    ("yr", Time, 31_557_600.0, 0),
    ("day d", Time, 86_400.0, 0),
    ("hr", Time, 3_600.0, 0),
    ("mn min", Time, 60.0, 0),
    ("sec s", Time, 1.0, 1),
    ("Pa p", Pressure, 1.0, 1),
    ("atm at", Pressure, 101_325.0, 1),
    ("mmHg", Pressure, 133.322, 1),
    ("psi", Pressure, 6_894.757_293_168_36, 0),
    ("Torr", Pressure, 101_325.0 / 760.0, 0),
    ("N", Force, 1.0, 1),
    ("dyn dy", Force, 1e-5, 1),
    ("lbf", Force, 4.448_221_615_260_5, 0),
    ("pond", Force, 9.806_65e-3, 1),
    ("J", Energy, 1.0, 1),
    ("e", Energy, 1e-7, 1),
    ("c", Energy, 4.184, 1),
    ("cal", Energy, 4.186_8, 1),
    ("eV ev", Energy, 1.602_176_487e-19, 1),
    ("HPh hh", Energy, 2_684_519.537_696_17, 0),
    ("Wh wh", Energy, 3_600.0, 1),
    ("flb", Energy, 1.355_817_948_331_4, 0),
    ("BTU btu", Energy, 1_055.055_852_62, 0),
    ("HP h", Power, 745.699_871_582_27, 0),
    ("PS", Power, 735.498_75, 0),
    ("W w", Power, 1.0, 1),
    ("T", Magnetism, 1.0, 1),
    ("ga", Magnetism, 1e-4, 1),
    ("C cel", Temperature, 1.0, 0),
    ("F fah", Temperature, 1.0, 0),
    ("K kel", Temperature, 1.0, 1),
    ("Rank", Temperature, 1.0, 0),
    ("Reau", Temperature, 1.0, 0),
    ("tsp", Volume, 4.928_921_593_75e-6, 0),
    ("tspm", Volume, 5e-6, 0),
    ("tbs", Volume, 1.478_676_478_125e-5, 0),
    ("oz", Volume, 2.957_352_956_25e-5, 0),
    ("cup", Volume, 2.365_882_365e-4, 0),
    ("pt us_pt", Volume, 4.731_764_73e-4, 0),
    ("uk_pt", Volume, 5.682_612_5e-4, 0),
    ("qt", Volume, 9.463_529_46e-4, 0),
    ("uk_qt", Volume, 1.136_522_5e-3, 0),
    ("gal", Volume, 3.785_411_784e-3, 0),
    ("uk_gal", Volume, 4.546_09e-3, 0),
    ("l L lt", Volume, 1e-3, 1),
    ("ang3 ang^3", Volume, 1e-30, 3),
    ("barrel", Volume, 0.158_987_294_928, 0),
    ("bushel", Volume, 0.035_239_070_166_88, 0),
    ("ft3 ft^3", Volume, 0.028_316_846_592, 0),
    ("in3 in^3", Volume, 1.638_706_4e-5, 0),
    ("ly3 ly^3", Volume, LIGHT_YEAR * LIGHT_YEAR * LIGHT_YEAR, 0),
    ("m3 m^3", Volume, 1.0, 3),
    ("mi3 mi^3", Volume, 1_609.344 * 1_609.344 * 1_609.344, 0),
    ("yd3 yd^3", Volume, 0.764_554_857_984, 0),
    ("Nmi3 Nmi^3", Volume, 6_352_182_208.0, 0),
    (
        "Picapt3 Picapt^3 Pica3 Pica^3",
        Volume,
        POINT * POINT * POINT,
        0,
    ),
    ("GRT regton", Volume, 2.831_684_659_2, 0),
    ("MTON", Volume, 1.132_673_863_68, 0),
    ("uk_acre", Area, 4_046.856_422_4, 0),
    ("us_acre", Area, SURVEY_MILE * SURVEY_MILE / 640.0, 0),
    ("ang2 ang^2", Area, 1e-20, 2),
    ("ar", Area, 100.0, 1),
    ("ft2 ft^2", Area, 0.092_903_04, 0),
    ("ha", Area, 10_000.0, 0),
    ("in2 in^2", Area, INCH * INCH, 0),
    ("ly2 ly^2", Area, LIGHT_YEAR * LIGHT_YEAR, 0),
    ("m2 m^2", Area, 1.0, 2),
    ("Morgen", Area, 2_500.0, 0),
    ("mi2 mi^2", Area, 1_609.344 * 1_609.344, 0),
    ("Nmi2 Nmi^2", Area, 3_429_904.0, 0),
    ("Picapt2 Picapt^2 Pica2 Pica^2", Area, POINT * POINT, 0),
    ("yd2 yd^2", Area, 0.836_127_36, 0),
    ("bit", Information, 1.0, 1),
    ("byte", Information, 8.0, 1),
    ("admkn", Speed, 6_080.0 * 0.3048 / 3_600.0, 0),
    ("kn", Speed, 1_852.0 / 3_600.0, 0),
    ("m/h m/hr", Speed, 1.0 / 3_600.0, 1),
    ("m/s m/sec", Speed, 1.0, 1),
    ("mph", Speed, 0.447_04, 0),
    ("ly/h", Speed, LIGHT_YEAR / 3_600.0, 0),
];

/// The metric prefixes and their powers of ten.
const PREFIXES: [(&str, i32); 21] = [
    ("Y", 24),
    ("Z", 21),
    ("E", 18),
    ("P", 15),
    ("T", 12),
    ("G", 9),
    ("M", 6),
    ("k", 3),
    ("h", 2),
    ("da", 1),
    ("e", 1),
    ("d", -1),
    ("c", -2),
    ("m", -3),
    ("u", -6),
    ("n", -9),
    ("p", -12),
    ("f", -15),
    ("a", -18),
    ("z", -21),
    ("y", -24),
];

/// The prefixes for bits and bytes, each 1024 times the one before.
const BINARY_PREFIXES: [&str; 8] = ["ki", "Mi", "Gi", "Ti", "Pi", "Ei", "Zi", "Yi"];

fn unit(name: &str) -> Option<(&'static Unit, f64)> {
    let find = |name: &str| {
        let mut units = UNITS.iter();
        units.find(|unit| unit.0.split(' ').any(|known| known == name))
    };
    if let Some(unit) = find(name) {
        return Some((unit, unit.2));
    }
    for (prefix, power) in BINARY_PREFIXES.iter().zip(1..) {
        let known = name.strip_prefix(prefix).and_then(find);
        if let Some(unit) = known.filter(|unit| unit.1 == Information) {
            return Some((unit, unit.2 * 1024_f64.powi(power)));
        }
    }
    PREFIXES.iter().find_map(|(prefix, power)| {
        let unit = find(name.strip_prefix(prefix)?)?;
        (unit.3 > 0).then(|| (unit, unit.2 * 10_f64.powi(power * unit.3)))
    })
}

/// The size of one degree in kelvin, and the zero of the scale in kelvin.
fn scale(name: &str) -> (f64, f64) {
    match name.split(' ').next() {
        Some("C") => (1.0, 273.15),
        Some("F") => (5.0 / 9.0, 459.67 * 5.0 / 9.0),
        Some("Rank") => (5.0 / 9.0, 0.0),
        Some("Reau") => (1.25, 273.15),
        _ => (1.0, 0.0),
    }
}

pub(crate) fn convert(args: &Args<'_, '_>) -> Eval<Operand> {
    let value = args.num(0)?;
    let (Some((from, from_size)), Some((to, to_size))) =
        (unit(&args.text(1)?), unit(&args.text(2)?))
    else {
        return Err(Stop::Error(ExcelError::Na));
    };
    if from.1 != to.1 {
        return Err(Stop::Error(ExcelError::Na));
    }
    if from.1 == Temperature {
        if from.0 == to.0 {
            return number(value * from_size / to_size);
        }
        let (from_degree, from_zero) = scale(from.0);
        let (to_degree, to_zero) = scale(to.0);
        let kelvin = value * from_size * from_degree + from_zero;
        return number((kelvin - to_zero) / to_degree / to_size);
    }
    number(value * from_size / to_size)
}
