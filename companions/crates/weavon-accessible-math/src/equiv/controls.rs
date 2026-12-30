/// The verdict that a scorer must give for a [`Control`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Expectation {
    /// The prediction has an error, so the trees must be different.
    Different,
    /// The two sources show the same formula, so the trees must be equal.
    Equal,
}

/// A pair of formulas with a known verdict.
///
/// Run all of [`CONTROLS`] before you use the numbers of a scorer. A scorer
/// that misjudges one of them gives numbers that you cannot trust.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Control {
    /// The error or the variant that the pair shows.
    pub name: &'static str,
    /// The verdict that a correct scorer gives.
    pub expectation: Expectation,
    /// The MathML of the correct formula.
    pub gold: &'static str,
    /// The MathML of the prediction.
    pub predicted: &'static str,
}

const fn planted(name: &'static str, gold: &'static str, predicted: &'static str) -> Control {
    Control {
        name,
        expectation: Expectation::Different,
        gold,
        predicted,
    }
}

const fn benign(name: &'static str, gold: &'static str, predicted: &'static str) -> Control {
    Control {
        name,
        expectation: Expectation::Equal,
        gold,
        predicted,
    }
}

/// The pairs that a scorer must judge correctly: 14 planted errors and 6
/// variants of the same formula.
pub const CONTROLS: &[Control] = &[
    planted(
        "swapped scripts in msubsup",
        "<math><msubsup><mi>x</mi><mi>i</mi><mn>2</mn></msubsup></math>",
        "<math><msubsup><mi>x</mi><mn>2</mn><mi>i</mi></msubsup></math>",
    ),
    planted(
        "swapped scripts in nested msup and msub",
        "<math><msup><msub><mi>x</mi><mi>i</mi></msub><mn>2</mn></msup></math>",
        "<math><msub><msup><mi>x</mi><mi>i</mi></msup><mn>2</mn></msub></math>",
    ),
    planted(
        "dropped prime",
        "<math><msup><mi>f</mi><mo>&#x2032;</mo></msup><mo>(</mo><mi>x</mi><mo>)</mo></math>",
        "<math><mi>f</mi><mo>(</mo><mi>x</mi><mo>)</mo></math>",
    ),
    planted(
        "dropped minus sign at the start",
        "<math><mo>&#x2212;</mo><mi>x</mi><mo>+</mo><mi>y</mi></math>",
        "<math><mi>x</mi><mo>+</mo><mi>y</mi></math>",
    ),
    planted(
        "dropped minus sign in an exponent",
        "<math><msup><mi>x</mi><mrow><mo>&#x2212;</mo><mn>1</mn></mrow></msup></math>",
        "<math><msup><mi>x</mi><mn>1</mn></msup></math>",
    ),
    planted(
        "footnote mark read as an exponent",
        "<math><mi>word</mi></math>",
        "<math><msup><mi>word</mi><mn>1</mn></msup></math>",
    ),
    planted(
        "exponent on the baseline",
        "<math><msup><mi>x</mi><mn>2</mn></msup></math>",
        "<math><mrow><mi>x</mi><mn>2</mn></mrow></math>",
    ),
    planted(
        "dropped exponent",
        "<math><mi>E</mi><mo>=</mo><mi>m</mi><msup><mi>c</mi><mn>2</mn></msup></math>",
        "<math><mi>E</mi><mo>=</mo><mi>m</mi><mi>c</mi></math>",
    ),
    planted(
        "swapped numerator and denominator",
        "<math><mfrac><mi>a</mi><mi>b</mi></mfrac></math>",
        "<math><mfrac><mi>b</mi><mi>a</mi></mfrac></math>",
    ),
    planted(
        "wrong operator sign",
        "<math><mi>a</mi><mo>+</mo><mi>b</mi></math>",
        "<math><mi>a</mi><mo>&#x2212;</mo><mi>b</mi></math>",
    ),
    planted(
        "missing subscript",
        "<math><msub><mi>x</mi><mi>i</mi></msub><mo>=</mo><mn>0</mn></math>",
        "<math><mi>x</mi><mo>=</mo><mn>0</mn></math>",
    ),
    planted(
        "dropped radical",
        "<math><msqrt><mi>x</mi><mo>+</mo><mn>1</mn></msqrt></math>",
        "<math><mi>x</mi><mo>+</mo><mn>1</mn></math>",
    ),
    planted(
        "altered matrix cell",
        "<math><mtable><mtr><mtd><mn>1</mn></mtd><mtd><mn>0</mn></mtd></mtr><mtr><mtd><mn>0\
         </mn></mtd><mtd><mn>1</mn></mtd></mtr></mtable></math>",
        "<math><mtable><mtr><mtd><mn>1</mn></mtd><mtd><mn>0</mn></mtd></mtr><mtr><mtd><mn>0\
         </mn></mtd><mtd><mn>7</mn></mtd></mtr></mtable></math>",
    ),
    planted(
        "dropped operator limit",
        "<math><munderover><mo>&#x2211;</mo><mrow><mi>i</mi><mo>=</mo><mn>1</mn></mrow><mi>n\
         </mi></munderover><msub><mi>a</mi><mi>i</mi></msub></math>",
        "<math><munder><mo>&#x2211;</mo><mrow><mi>i</mi><mo>=</mo><mn>1</mn></mrow></munder>\
         <msub><mi>a</mi><mi>i</mi></msub></math>",
    ),
    benign(
        "groups with no effect and invisible times",
        "<math><semantics><mrow><mrow><mi>a</mi></mrow><mo>&#x2062;</mo><mi>x</mi><mo>\
         &#x2212;</mo><mrow><mn>1</mn></mrow></mrow><annotation encoding='application/x-tex'>\
         ax-1</annotation></semantics></math>",
        "<math><mi>a</mi><mi>x</mi><mo>-</mo><mn>1</mn></math>",
    ),
    benign(
        "mfenced and parentheses",
        "<math><mi>f</mi><mo>&#x2061;</mo><mfenced open='(' close=')' separators=','><mi>x\
         </mi><mi>y</mi></mfenced></math>",
        "<math><mi>f</mi><mo>(</mo><mi>x</mi><mo>,</mo><mi>y</mi><mo>)</mo></math>",
    ),
    benign(
        "nested scripts and msubsup",
        "<math><msubsup><mi>x</mi><mi>i</mi><mn>2</mn></msubsup></math>",
        "<math><msup><msub><mi>x</mi><mi>i</mi></msub><mn>2</mn></msup></math>",
    ),
    benign(
        "limits of a sum as munderover and as msubsup",
        "<math><munderover><mo>&#x2211;</mo><mrow><mi>i</mi><mo>=</mo><mn>1</mn></mrow><mi>n\
         </mi></munderover><msub><mi>a</mi><mi>i</mi></msub></math>",
        "<math><msubsup><mo>&#x2211;</mo><mrow><mi>i</mi><mo>=</mo><mn>1</mn></mrow><mi>n\
         </mi></msubsup><msub><mi>a</mi><mi>i</mi></msub></math>",
    ),
    benign(
        "ASCII prime and italic letter",
        "<math><msup><mi>f</mi><mo>&#x2032;</mo></msup><mo>(</mo><mi>&#x1d465;</mi><mo>)</mo>\
         </math>",
        "<math><msup><mi>f</mi><mo>'</mo></msup><mo>(</mo><mi>x</mi><mo>)</mo></math>",
    ),
    benign(
        "period at the end of a displayed formula",
        "<math><mi>E</mi><mo>=</mo><mi>m</mi><msup><mi>c</mi><mn>2</mn></msup><mo>.</mo></math>",
        "<math><mi>E</mi><mo>=</mo><mi>m</mi><msup><mi>c</mi><mn>2</mn></msup></math>",
    ),
];
