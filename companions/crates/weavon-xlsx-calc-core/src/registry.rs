use crate::eval::{Eval, Lazy};
use crate::operand::{Args, Operand};
use crate::{fn_array, fn_convert, fn_date, fn_info, fn_logic, fn_lookup, fn_math, fn_stats};
use crate::{fn_sum, fn_text};

/// How the engine runs a function.
///
/// The text of [`Body::Eager`] has one letter for each parameter. The letters
/// after `|` repeat for the arguments that follow.
///
/// - `v` takes one value. A range gives the cell in the row or the column of the
///   formula, an array makes the function run for each element, and an error
///   becomes the result.
/// - `e` is `v` for a function that reads errors, such as `ISERROR`.
/// - `r` takes a reference or an array as it is.
/// - `a` evaluates an array expression and propagates a scalar error.
#[derive(Clone, Copy)]
pub(crate) enum Body {
    /// The function has no fixed result, so its formula is refused.
    Volatile,
    /// The function decides which arguments to evaluate.
    Lazy(fn(&Lazy<'_, '_>) -> Eval<Operand>),
    Eager(&'static str, fn(&Args<'_, '_>) -> Eval<Operand>),
}

pub(crate) struct Function {
    pub(crate) name: &'static str,
    pub(crate) min: u8,
    pub(crate) max: u8,
    pub(crate) body: Body,
}

type Eager = fn(&Args<'_, '_>) -> Eval<Operand>;

const fn eager(name: &'static str, min: u8, max: u8, of: &'static str, run: Eager) -> Function {
    Function {
        name,
        min,
        max,
        body: Body::Eager(of, run),
    }
}

const fn lazy(
    name: &'static str,
    min: u8,
    max: u8,
    run: fn(&Lazy<'_, '_>) -> Eval<Operand>,
) -> Function {
    Function {
        name,
        min,
        max,
        body: Body::Lazy(run),
    }
}

const fn volatile(name: &'static str, min: u8, max: u8) -> Function {
    Function {
        name,
        min,
        max,
        body: Body::Volatile,
    }
}

/// The class of the argument with this index.
pub(crate) fn class(parameters: &str, index: usize) -> u8 {
    let (fixed, repeated) = parameters.split_once('|').unwrap_or((parameters, ""));
    match (fixed.as_bytes().get(index), repeated.len()) {
        (Some(class), _) => *class,
        (None, 0) => b'v',
        (None, length) => repeated.as_bytes()[(index - fixed.len()) % length],
    }
}

/// Removes the prefix that a file writes before a function that is newer than
/// the file format.
pub(crate) fn plain_name(written: &str) -> &str {
    let mut name = written;
    for prefix in ["_xlfn.", "_xlws."] {
        if let Some((head, rest)) = name.split_at_checked(prefix.len())
            && head.eq_ignore_ascii_case(prefix)
        {
            name = rest;
        }
    }
    name
}

/// Finds a function by its name in upper case.
pub(crate) fn find(name: &str) -> Option<(u16, &'static Function)> {
    let index = FUNCTIONS
        .binary_search_by(|entry| entry.name.cmp(name))
        .ok()?;
    Some((index as u16, &FUNCTIONS[index]))
}

pub(crate) fn get(index: u16) -> Option<&'static Function> {
    FUNCTIONS.get(usize::from(index))
}

/// Returns the names of the functions that the engine evaluates, in order.
pub fn supported_functions() -> impl Iterator<Item = &'static str> {
    let evaluated = |entry: &&Function| !matches!(entry.body, Body::Volatile);
    FUNCTIONS.iter().filter(evaluated).map(|entry| entry.name)
}

/// All functions in the order of their names.
static FUNCTIONS: [Function; 208] = [
    eager("ABS", 1, 1, "v", fn_math::abs),
    eager("ACOS", 1, 1, "v", fn_math::acos),
    eager("ADDRESS", 2, 5, "vvvvv", fn_lookup::address),
    eager("AGGREGATE", 3, 253, "vva", fn_sum::aggregate),
    eager("AND", 1, 255, "|r", fn_logic::and),
    eager("AREAS", 1, 1, "r", fn_lookup::areas),
    eager("ASIN", 1, 1, "v", fn_math::asin),
    eager("ATAN", 1, 1, "v", fn_math::atan),
    eager("ATAN2", 2, 2, "vv", fn_math::atan2),
    eager("AVEDEV", 1, 255, "|r", fn_stats::average_deviation),
    eager("AVERAGE", 1, 255, "|r", fn_stats::average),
    eager("AVERAGEA", 1, 255, "|r", fn_stats::average_a),
    eager("AVERAGEIF", 2, 3, "ava", fn_sum::average_if),
    eager("AVERAGEIFS", 3, 255, "a|av", fn_sum::average_ifs),
    eager("CEILING", 2, 2, "vv", fn_math::ceiling),
    eager("CELL", 1, 2, "vr", fn_info::cell),
    eager("CHAR", 1, 1, "v", fn_text::char_of),
    lazy("CHOOSE", 2, 255, fn_logic::choose),
    eager("CLEAN", 1, 1, "v", fn_text::clean),
    eager("CODE", 1, 1, "v", fn_text::code),
    eager("COLUMN", 0, 1, "r", fn_lookup::column),
    eager("COLUMNS", 1, 1, "r", fn_lookup::columns),
    eager("COMBIN", 2, 2, "vv", fn_math::combin),
    eager("CONCAT", 1, 255, "|r", fn_text::concat),
    eager("CONCATENATE", 1, 255, "|v", fn_text::concat),
    eager("CONVERT", 3, 3, "vvv", fn_convert::convert),
    eager("CORREL", 2, 2, "rr", fn_stats::correlation),
    eager("COS", 1, 1, "v", fn_math::cos),
    eager("COSH", 1, 1, "v", fn_math::cosh),
    eager("COUNT", 1, 255, "|r", fn_stats::count),
    eager("COUNTA", 1, 255, "|r", fn_stats::count_a),
    eager("COUNTBLANK", 1, 1, "r", fn_sum::count_blank),
    eager("COUNTIF", 2, 2, "av", fn_sum::count_ifs),
    eager("COUNTIFS", 2, 255, "|av", fn_sum::count_ifs),
    eager("COVAR", 2, 2, "rr", fn_stats::covariance_p),
    eager("COVARIANCE.P", 2, 2, "rr", fn_stats::covariance_p),
    eager("COVARIANCE.S", 2, 2, "rr", fn_stats::covariance_s),
    eager("DATE", 3, 3, "vvv", fn_date::date),
    eager("DATEDIF", 3, 3, "vvv", fn_date::date_difference),
    eager("DATEVALUE", 1, 1, "v", fn_date::date_value),
    eager("DAY", 1, 1, "v", fn_date::day),
    eager("DAYS", 2, 2, "vv", fn_date::days),
    eager("DEGREES", 1, 1, "v", fn_math::degrees),
    eager("DEVSQ", 1, 255, "|r", fn_stats::squared_deviation),
    eager("EDATE", 2, 2, "vv", fn_date::add_months),
    eager("EOMONTH", 2, 2, "vv", fn_date::end_of_month),
    eager("EVEN", 1, 1, "v", fn_math::even),
    eager("EXACT", 2, 2, "vv", fn_text::exact),
    eager("EXP", 1, 1, "v", fn_math::exp),
    eager("FACT", 1, 1, "v", fn_math::fact),
    eager("FALSE", 0, 0, "v", fn_logic::always_false),
    eager("FILTER", 2, 3, "aar", fn_array::filter),
    eager("FIND", 2, 3, "vvv", fn_text::find),
    eager("FINDB", 2, 3, "vvv", fn_text::find),
    eager("FIXED", 1, 3, "vvv", fn_text::fixed),
    eager("FLOOR", 2, 2, "vv", fn_math::floor),
    eager("FORECAST", 3, 3, "vrr", fn_stats::forecast),
    eager("FORECAST.LINEAR", 3, 3, "vrr", fn_stats::forecast),
    eager("FORMULATEXT", 1, 1, "r", fn_lookup::formula_text),
    eager("GCD", 1, 255, "|r", fn_math::gcd),
    eager("GEOMEAN", 1, 255, "|r", fn_stats::geometric_mean),
    eager("HARMEAN", 1, 255, "|r", fn_stats::harmonic_mean),
    eager("HLOOKUP", 3, 4, "vavv", fn_lookup::hlookup),
    eager("HOUR", 1, 1, "v", fn_date::hour),
    eager("HYPERLINK", 1, 2, "vv", fn_lookup::hyperlink),
    lazy("IF", 2, 3, fn_logic::if_else),
    lazy("IFERROR", 2, 2, fn_logic::if_error),
    lazy("IFNA", 2, 2, fn_logic::if_na),
    lazy("IFS", 2, 254, fn_logic::ifs),
    eager("INDEX", 2, 4, "avvv", fn_lookup::index),
    volatile("INDIRECT", 1, 2),
    volatile("INFO", 1, 1),
    eager("INT", 1, 1, "v", fn_math::int),
    eager("INTERCEPT", 2, 2, "rr", fn_stats::intercept),
    eager("ISBLANK", 1, 1, "e", fn_info::is_blank),
    eager("ISERR", 1, 1, "e", fn_info::is_err),
    eager("ISERROR", 1, 1, "e", fn_info::is_error),
    eager("ISEVEN", 1, 1, "v", fn_info::is_even),
    eager("ISLOGICAL", 1, 1, "e", fn_info::is_logical),
    eager("ISNA", 1, 1, "e", fn_info::is_na),
    eager("ISNUMBER", 1, 1, "e", fn_info::is_number),
    eager("ISODD", 1, 1, "v", fn_info::is_odd),
    eager("ISOWEEKNUM", 1, 1, "v", fn_date::iso_week_number),
    eager("ISTEXT", 1, 1, "e", fn_info::is_text),
    eager("KURT", 1, 255, "|r", fn_stats::kurtosis),
    eager("LARGE", 2, 2, "rv", fn_stats::large),
    eager("LCM", 1, 255, "|r", fn_math::lcm),
    eager("LEFT", 1, 2, "vv", fn_text::left),
    eager("LEFTB", 1, 2, "vv", fn_text::left),
    eager("LEN", 1, 1, "v", fn_text::length),
    eager("LENB", 1, 1, "v", fn_text::length),
    eager("LN", 1, 1, "v", fn_math::ln),
    eager("LOG", 1, 2, "vv", fn_math::log),
    eager("LOG10", 1, 1, "v", fn_math::log10),
    eager("LOOKUP", 2, 3, "vaa", fn_lookup::lookup),
    eager("LOWER", 1, 1, "v", fn_text::lower),
    eager("MATCH", 2, 3, "vav", fn_lookup::match_position),
    eager("MAX", 1, 255, "|r", fn_stats::maximum),
    eager("MAXA", 1, 255, "|r", fn_stats::maximum_a),
    eager("MAXIFS", 3, 255, "a|av", fn_sum::max_ifs),
    eager("MEDIAN", 1, 255, "|r", fn_stats::median_of),
    eager("MID", 3, 3, "vvv", fn_text::mid),
    eager("MIDB", 3, 3, "vvv", fn_text::mid),
    eager("MIN", 1, 255, "|r", fn_stats::minimum),
    eager("MINA", 1, 255, "|r", fn_stats::minimum_a),
    eager("MINIFS", 3, 255, "a|av", fn_sum::min_ifs),
    eager("MINUTE", 1, 1, "v", fn_date::minute),
    eager("MMULT", 2, 2, "aa", fn_math::matrix_product),
    eager("MOD", 2, 2, "vv", fn_math::modulo),
    eager("MODE", 1, 255, "|r", fn_stats::mode_of),
    eager("MODE.SNGL", 1, 255, "|r", fn_stats::mode_of),
    eager("MONTH", 1, 1, "v", fn_date::month),
    eager("MROUND", 2, 2, "vv", fn_math::mround),
    eager("N", 1, 1, "v", fn_info::n),
    eager("NA", 0, 0, "v", fn_info::na),
    eager("NETWORKDAYS", 2, 3, "vvr", fn_date::network_days),
    eager("NETWORKDAYS.INTL", 2, 4, "vvvr", fn_date::network_days_intl),
    eager("NORM.DIST", 4, 4, "vvvv", fn_stats::normal),
    eager("NORMDIST", 4, 4, "vvvv", fn_stats::normal),
    eager("NOT", 1, 1, "v", fn_logic::not),
    volatile("NOW", 0, 0),
    eager("NUMBERVALUE", 1, 3, "vvv", fn_text::number_value),
    eager("ODD", 1, 1, "v", fn_math::odd),
    volatile("OFFSET", 3, 5),
    eager("OR", 1, 255, "|r", fn_logic::or),
    eager("PEARSON", 2, 2, "rr", fn_stats::correlation),
    eager("PERCENTILE", 2, 2, "rv", fn_stats::percentile_inc),
    eager("PERCENTILE.INC", 2, 2, "rv", fn_stats::percentile_inc),
    eager("PI", 0, 0, "v", fn_math::pi),
    eager("POWER", 2, 2, "vv", fn_math::power_of),
    eager("PRODUCT", 1, 255, "|r", fn_sum::product),
    eager("PROPER", 1, 1, "v", fn_text::proper),
    eager("QUARTILE", 2, 2, "rv", fn_stats::quartile_inc),
    eager("QUARTILE.INC", 2, 2, "rv", fn_stats::quartile_inc),
    eager("QUOTIENT", 2, 2, "vv", fn_math::quotient),
    eager("RADIANS", 1, 1, "v", fn_math::radians),
    volatile("RAND", 0, 0),
    volatile("RANDARRAY", 0, 5),
    volatile("RANDBETWEEN", 2, 2),
    eager("RANK", 2, 3, "vrv", fn_stats::rank),
    eager("RANK.AVG", 2, 3, "vrv", fn_stats::rank_average),
    eager("RANK.EQ", 2, 3, "vrv", fn_stats::rank),
    eager("REPLACE", 4, 4, "vvvv", fn_text::replace),
    eager("REPLACEB", 4, 4, "vvvv", fn_text::replace),
    eager("REPT", 2, 2, "vv", fn_text::repeat),
    eager("RIGHT", 1, 2, "vv", fn_text::right),
    eager("RIGHTB", 1, 2, "vv", fn_text::right),
    eager("ROUND", 2, 2, "vv", fn_math::round),
    eager("ROUNDDOWN", 2, 2, "vv", fn_math::round_down),
    eager("ROUNDUP", 2, 2, "vv", fn_math::round_up),
    eager("ROW", 0, 1, "r", fn_lookup::row),
    eager("ROWS", 1, 1, "r", fn_lookup::rows),
    eager("RSQ", 2, 2, "rr", fn_stats::determination),
    eager("SEARCH", 2, 3, "vvv", fn_text::search),
    eager("SEARCHB", 2, 3, "vvv", fn_text::search),
    eager("SECOND", 1, 1, "v", fn_date::second),
    eager("SERIESSUM", 4, 4, "vvvr", fn_math::series_sum),
    eager("SIGN", 1, 1, "v", fn_math::sign),
    eager("SIN", 1, 1, "v", fn_math::sin),
    eager("SINH", 1, 1, "v", fn_math::sinh),
    eager("SKEW", 1, 255, "|r", fn_stats::skewness),
    eager("SLOPE", 2, 2, "rr", fn_stats::slope),
    eager("SMALL", 2, 2, "rv", fn_stats::small),
    eager("SQRT", 1, 1, "v", fn_math::sqrt),
    eager("STDEV", 1, 255, "|r", fn_stats::deviation_s),
    eager("STDEV.P", 1, 255, "|r", fn_stats::deviation_p),
    eager("STDEV.S", 1, 255, "|r", fn_stats::deviation_s),
    eager("STDEVA", 1, 255, "|r", fn_stats::deviation_a),
    eager("STDEVP", 1, 255, "|r", fn_stats::deviation_p),
    eager("SUBSTITUTE", 3, 4, "vvvv", fn_text::substitute),
    eager("SUBTOTAL", 2, 255, "v|r", fn_sum::subtotal),
    eager("SUM", 1, 255, "|r", fn_sum::sum),
    eager("SUMIF", 2, 3, "ava", fn_sum::sum_if),
    eager("SUMIFS", 3, 255, "a|av", fn_sum::sum_ifs),
    eager("SUMPRODUCT", 1, 255, "|a", fn_sum::sum_product),
    eager("SUMSQ", 1, 255, "|r", fn_sum::sum_of_squares),
    lazy("SWITCH", 3, 254, fn_logic::switch),
    eager("T", 1, 1, "v", fn_text::t),
    eager("TAN", 1, 1, "v", fn_math::tan),
    eager("TANH", 1, 1, "v", fn_math::tanh),
    eager("TEXT", 2, 2, "vv", fn_text::text),
    eager("TEXTAFTER", 2, 6, "vvvvvr", fn_text::text_after),
    eager("TEXTBEFORE", 2, 6, "vvvvvr", fn_text::text_before),
    eager("TEXTJOIN", 3, 255, "vv|r", fn_text::text_join),
    eager("TIME", 3, 3, "vvv", fn_date::time),
    eager("TIMEVALUE", 1, 1, "v", fn_date::time_value),
    volatile("TODAY", 0, 0),
    eager("TRANSPOSE", 1, 1, "a", fn_lookup::transpose),
    eager("TRIM", 1, 1, "v", fn_text::trim),
    eager("TRIMMEAN", 2, 2, "rv", fn_stats::trimmed_mean),
    eager("TRUE", 0, 0, "v", fn_logic::always_true),
    eager("TRUNC", 1, 2, "vv", fn_math::round_down),
    eager("UPPER", 1, 1, "v", fn_text::upper),
    eager("VALUE", 1, 1, "v", fn_text::value),
    eager("VAR", 1, 255, "|r", fn_stats::variance_of_sample),
    eager("VAR.P", 1, 255, "|r", fn_stats::variance_of_population),
    eager("VAR.S", 1, 255, "|r", fn_stats::variance_of_sample),
    eager("VARP", 1, 255, "|r", fn_stats::variance_of_population),
    eager("VLOOKUP", 3, 4, "vavv", fn_lookup::vlookup),
    eager("WEEKDAY", 1, 2, "vv", fn_date::day_of_week),
    eager("WEEKNUM", 1, 2, "vv", fn_date::week_number),
    eager("WORKDAY", 2, 3, "vvr", fn_date::workday),
    eager("WORKDAY.INTL", 2, 4, "vvvr", fn_date::workday_intl),
    eager("XLOOKUP", 3, 6, "vaarvv", fn_lookup::xlookup),
    eager("XMATCH", 2, 4, "vavv", fn_lookup::xmatch),
    eager("XOR", 1, 255, "|r", fn_logic::xor),
    eager("YEAR", 1, 1, "v", fn_date::year),
    eager("YEARFRAC", 2, 3, "vvv", fn_date::year_fraction),
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_table_is_in_order() {
        assert!(FUNCTIONS.is_sorted_by(|a, b| a.name < b.name));
    }

    #[test]
    fn repeated_parameters_cycle() {
        let classes = |parameters| {
            (0..5)
                .map(|index| class(parameters, index) as char)
                .collect::<String>()
        };
        assert_eq!(classes("r|rv"), "rrvrv");
        assert_eq!(classes("|r"), "rrrrr");
        assert_eq!(classes("vr"), "vrvvv");
    }
}
