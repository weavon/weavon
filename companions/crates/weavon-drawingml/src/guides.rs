use crate::{
    BoundedVec,
    DrawingError::{InvalidGeometry, UndefinedGuide},
    Fixed16, Fuel, MAX_GUIDES, Result, string,
    units::{Point, frame},
    xml::Node,
};
use weavon_base::math;

pub(crate) fn builtin(k: &str, (w, h): Point) -> Option<f64> {
    let (w, h) = (w as f64, h as f64);
    let ss = w.min(h);
    Some(match k {
        "l" | "t" => 0.,
        "r" | "w" => w,
        "b" | "h" => h,
        "hc" => w / 2.,
        "vc" => h / 2.,
        "ss" => ss,
        "ls" => w.max(h),
        "cd2" => 10800000.,
        "cd4" => 5400000.,
        "cd8" => 2700000.,
        "3cd4" => 16200000.,
        "3cd8" => 8100000.,
        "5cd8" => 13500000.,
        "7cd8" => 18900000.,
        "wd2" => w / 2.,
        "wd3" => w / 3.,
        "wd4" => w / 4.,
        "wd5" => w / 5.,
        "wd6" => w / 6.,
        "wd8" => w / 8.,
        "wd10" => w / 10.,
        "hd2" => h / 2.,
        "hd3" => h / 3.,
        "hd4" => h / 4.,
        "hd5" => h / 5.,
        "hd6" => h / 6.,
        "hd8" => h / 8.,
        "ssd2" => ss / 2.,
        "ssd4" => ss / 4.,
        "ssd6" => ss / 6.,
        "ssd8" => ss / 8.,
        "ssd16" => ss / 16.,
        "ssd32" => ss / 32.,
        _ => return None,
    })
}
pub(crate) fn apply(op: &str, [x, y, z]: [f64; 3]) -> Result<f64> {
    let div = |n| if z == 0. { 0. } else { n / z };
    let n = match op {
        "val" => x,
        "*/" => div(x * y),
        "+-" => x + y - z,
        "+/" => div(x + y),
        "?:" => {
            if x > 0. {
                y
            } else {
                z
            }
        }
        "abs" => x.abs(),
        "max" => x.max(y),
        "min" => x.min(y),
        "pin" => {
            if y < x {
                x
            } else {
                y.min(z)
            }
        }
        "mod" => math::hypot(math::hypot(x, y), z),
        "sqrt" => math::sqrt(x.max(0.)),
        "at2" => math::atan2(y, x).to_degrees() * 60000.,
        "cat2" | "sat2" => {
            let length = math::hypot(y, z);
            if length == 0. {
                if op == "cat2" { x } else { 0. }
            } else {
                let component = if op == "cat2" { y } else { z };
                x * (component / length)
            }
        }
        "sin" => x * math::sin_cos_degrees(y / 60000.).0,
        "cos" => x * math::sin_cos_degrees(y / 60000.).1,
        "tan" => x * math::tan(((y % 10800000.) / 60000.).to_radians()),
        _ => return Err(InvalidGeometry("guide operator")),
    };
    if n.is_finite() {
        Ok(n)
    } else {
        Err(InvalidGeometry("guide range"))
    }
}
pub struct Guides<'a> {
    pub(crate) size: Point,
    values: BoundedVec<(&'a str, f64)>,
}
impl<'a> Guides<'a> {
    pub fn new(size: Point) -> Result<Self> {
        frame(size)?;
        Ok(Self {
            size,
            values: BoundedVec::new(),
        })
    }
    pub fn value(&self, k: &str, f: &mut Fuel) -> Result<Fixed16> {
        self.operand(k, f).map(Fixed16::from_real)
    }
    pub(crate) fn operand(&self, k: &str, f: &mut Fuel) -> Result<f64> {
        f.step(k.len() + 1)?;
        let k = k.trim();
        if let Ok(n) = k.parse::<i64>() {
            return Ok(n as f64);
        }
        if let Some(x) = self.lookup(k, f)?.or_else(|| builtin(k, self.size)) {
            return Ok(x);
        }
        Err(UndefinedGuide(string(k, f)?))
    }
    pub(crate) fn lookup(&self, k: &str, f: &mut Fuel) -> Result<Option<f64>> {
        for &(name, v) in self.values.iter().rev() {
            f.step(k.len().min(name.len()) + 1)?;
            if name == k {
                return Ok(Some(v));
            }
        }
        Ok(None)
    }
    pub fn formula(&self, s: &str, f: &mut Fuel) -> Result<Fixed16> {
        self.evaluate(s, f).map(Fixed16::from_real)
    }
    fn evaluate(&self, s: &str, f: &mut Fuel) -> Result<f64> {
        f.step(s.len() + 1)?;
        let mut words = s.split_ascii_whitespace();
        let op = words.next().ok_or(InvalidGeometry("empty guide"))?;
        let arity = match op {
            "val" | "abs" | "sqrt" => 1,
            "at2" | "tan" | "cos" | "sin" | "max" | "min" => 2,
            _ => 3,
        };
        let mut args = [0.; 3];
        for a in &mut args[..arity] {
            *a = self.operand(words.next().ok_or(InvalidGeometry("missing operand"))?, f)?
        }
        if words.next().is_some() {
            return Err(InvalidGeometry("extra operand"));
        }
        apply(op, args)
    }
    pub fn define(&mut self, name: &'a str, formula: &str, f: &mut Fuel) -> Result<()> {
        if self.values.len() >= MAX_GUIDES {
            return Err(InvalidGeometry("guide limit"));
        }
        if name.is_empty() {
            return Err(InvalidGeometry("guide name"));
        }
        let v = self.evaluate(formula, f)?;
        self.values.push((name, v), f)?;
        Ok(())
    }
    pub(crate) fn parse(n: Node<'a>, size: Point, f: &mut Fuel) -> Result<Self> {
        let mut guides = Self::new(size)?;
        for list in n
            .children()
            .filter(|e| matches!(e.name(), "avLst" | "gdLst"))
        {
            for g in list.children().filter(|g| g.name() == "gd") {
                guides.define(g.get("name"), g.get("fmla"), f)?;
            }
        }
        Ok(guides)
    }
    pub(crate) fn count(&self) -> usize {
        self.values.len()
    }
}
