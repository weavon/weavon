mod table;
use crate::{
    BoundedVec,
    DrawingError::{InvalidGeometry, UnknownPreset},
    EvaluatedDrawing, FillMode, Fuel, MAX_GUIDES, Result,
    custom::{PathBuilder, text_rect},
    guides::{self, Guides},
    string,
    units::{Point, Rect, round},
};
use table::{BUILTINS, COMMANDS, CONSTANTS, OPERATORS, TABLE};
struct PresetDef {
    name: &'static str,
    adjustments: &'static [(&'static str, i64, u16, u16)],
    guides: usize,
    rect: bool,
    code: &'static [u16],
}
pub fn names() -> impl ExactSizeIterator<Item = &'static str> {
    TABLE.iter().map(|d| d.name)
}
fn preset(name: &str, f: &mut Fuel) -> Result<&'static PresetDef> {
    f.step(8)?;
    match TABLE.binary_search_by_key(&name, |p| p.name) {
        Ok(i) => Ok(&TABLE[i]),
        Err(_) => Err(UnknownPreset(string(name, f)?)),
    }
}
struct Program<'a> {
    values: BoundedVec<f64>,
    input: &'a [u16],
    size: Point,
}
impl<'a> Program<'a> {
    fn new(def: &'a PresetDef, g: &Guides<'_>, f: &mut Fuel) -> Result<Self> {
        let count = def.guides + def.adjustments.len();
        if count + g.count() > MAX_GUIDES {
            return Err(InvalidGeometry("guide limit"));
        }
        let mut vm = Self {
            values: BoundedVec::new(),
            input: def.code,
            size: g.size,
        };
        vm.values.try_reserve_exact(count, f)?;
        for &(name, default, _, _) in def.adjustments {
            f.step(1)?;
            vm.values
                .push(g.lookup(name, f)?.unwrap_or(default as f64), f)?;
        }
        for _ in 0..def.guides {
            f.step(1)?;
            let op = OPERATORS[vm.word() as usize];
            let args = core::array::from_fn(|_| vm.next());
            vm.values.push(guides::apply(op, args)?, f)?;
        }
        Ok(vm)
    }
    fn word(&mut self) -> u16 {
        let v = self.input[0];
        self.input = &self.input[1..];
        v
    }
    fn read(&self, x: u16) -> f64 {
        let i = (x & 16383) as usize;
        match x >> 14 {
            0 => self.values[i],
            1 => match BUILTINS[i] {
                "wd12" => self.size.0 as f64 / 12.,
                "wd32" => self.size.0 as f64 / 32.,
                name => guides::builtin(name, self.size).unwrap_or_default(),
            },
            _ => CONSTANTS[i] as f64,
        }
    }
    fn next(&mut self) -> f64 {
        let x = self.word();
        self.read(x)
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Adjustment {
    pub name: &'static str,
    pub default: i64,
    pub min: i64,
    pub max: i64,
}
pub fn adjustments(name: &str, size: Point, f: &mut Fuel) -> Result<BoundedVec<Adjustment>> {
    let def = preset(name, f)?;
    let vm = Program::new(def, &Guides::new(size)?, f)?;
    let mut out = BoundedVec::new();
    for &(name, default, lo, hi) in def.adjustments {
        f.step(1)?;
        out.push(
            Adjustment {
                name,
                default,
                min: round(vm.read(lo)),
                max: round(vm.read(hi)),
            },
            f,
        )?;
    }
    Ok(out)
}
pub(crate) fn evaluate(
    name: &str,
    g: &Guides<'_>,
    out: &mut EvaluatedDrawing,
    f: &mut Fuel,
) -> Result<Option<Rect>> {
    let def = preset(name, f)?;
    let mut vm = Program::new(def, g, f)?;
    let rect = def
        .rect
        .then(|| text_rect(core::array::from_fn(|_| vm.next())));
    let mut count = 0;
    while !vm.input.is_empty() {
        f.step(1)?;
        let grid = (round(vm.next()), round(vm.next()));
        let fill = [
            FillMode::Normal,
            FillMode::None,
            FillMode::Darken,
            FillMode::DarkenLess,
            FillMode::Lighten,
            FillMode::LightenLess,
        ][vm.word() as usize];
        let mut path = PathBuilder::new(g.size, grid, fill, vm.word() != 0);
        for _ in 0..vm.word() {
            let op = vm.word() as usize;
            let mut values = [0.; 6];
            for v in &mut values[..[2, 2, 4, 6, 4, 0][op]] {
                *v = vm.next()
            }
            path.command(COMMANDS[op], values, &mut count, f)?;
        }
        out.paths.push(path.path, f)?;
    }
    Ok(rect)
}
