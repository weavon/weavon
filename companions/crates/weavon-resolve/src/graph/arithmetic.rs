use super::relation::Equation;
use crate::rational::Rational;

#[derive(Debug, Clone, Copy)]
pub(super) struct Measured {
    pub(super) value: Rational,
    pub(super) max_error: Rational,
}

impl Measured {
    pub(super) fn negated(self) -> Option<Self> {
        Some(Measured {
            value: Rational::ZERO.sub(self.value)?,
            ..self
        })
    }

    fn times(self, factor: Rational) -> Option<Self> {
        Some(Measured {
            value: self.value.mul(factor)?,
            max_error: self.max_error.mul(factor.abs()?)?,
        })
    }

    fn add(self, other: Self) -> Option<Self> {
        Some(Measured {
            value: self.value.add(other.value)?,
            max_error: self.max_error.add(other.max_error)?,
        })
    }
}

pub(super) fn evaluate(equation: &Equation, inputs: &[Measured], scale: i128) -> Option<Measured> {
    if let Some(coefficients) = equation.coefficients() {
        let zero = Measured {
            value: Rational::ZERO,
            max_error: Rational::ZERO,
        };
        return inputs
            .iter()
            .zip(coefficients)
            .try_fold(zero, |sum, (input, factor)| {
                sum.add(input.times(factor.rational()?)?)
            });
    }
    match equation {
        Equation::Product(_) => product(inputs),
        Equation::Ratio { .. } | Equation::GrowthRate { .. } => {
            let [top, base] = inputs else {
                return None;
            };
            let mut ratio = quotient(*top, *base)?;
            if matches!(equation, Equation::GrowthRate { .. }) {
                ratio.value = ratio.value.sub(Rational::ONE)?;
            }
            ratio.times(Rational::integer(scale))
        }
        _ => None,
    }
}

fn product(inputs: &[Measured]) -> Option<Measured> {
    let (mut value, mut size, mut largest) = (Rational::ONE, Rational::ONE, Rational::ONE);
    for input in inputs {
        value = value.mul(input.value)?;
        size = size.mul(input.value.abs()?)?;
        largest = largest.mul(input.value.abs()?.add(input.max_error)?)?;
    }
    Some(Measured {
        value,
        max_error: largest.sub(size)?,
    })
}

fn quotient(top: Measured, base: Measured) -> Option<Measured> {
    Some(Measured {
        value: top.value.div(base.value)?,
        max_error: max_quotient_error(top, base)?,
    })
}

fn max_quotient_error(top: Measured, base: Measured) -> Option<Rational> {
    let base_size = base.value.abs()?;
    let smallest_base = base_size.sub(base.max_error)?;
    if smallest_base <= Rational::ZERO {
        return None;
    }
    let from_base = top.value.abs()?.mul(base.max_error)?;
    let from_top = base_size.mul(top.max_error)?;
    from_base.add(from_top)?.div(base_size.mul(smallest_base)?)
}
