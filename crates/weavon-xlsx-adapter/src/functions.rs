//! Formula functions and their preflight rules.

use Returns::{Argument, MaybeText, NotText, Text, Volatile};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Returns {
    Volatile,
    NotText,
    Text,
    MaybeText,
    Argument { from: usize },
}

/// Reports whether the adapter can send a call to the engine. The name can have a
/// file prefix such as `_xlfn.`, in any case.
pub fn is_supported(name: &str) -> bool {
    matches!(returns(&plain_name(name)), Some(kind) if kind != Volatile)
}

#[inline(never)]
pub(crate) fn returns(plain_name: &str) -> Option<Returns> {
    for line in FUNCTIONS.split('\n') {
        if line.is_empty() {
            continue;
        }
        let (name, tag) = line.split_once(':').unwrap_or((line, "N"));
        match name.cmp(plain_name) {
            std::cmp::Ordering::Less => continue,
            std::cmp::Ordering::Greater => return None,
            std::cmp::Ordering::Equal => {
                return match tag {
                    "V" => Some(Volatile),
                    "N" => Some(NotText),
                    "T" => Some(Text),
                    "M" => Some(MaybeText),
                    "0" => Some(Argument { from: 0 }),
                    "1" => Some(Argument { from: 1 }),
                    _ => None,
                };
            }
        }
    }
    None
}

/// Returns the name in upper case, without the prefix that a file adds to a
/// function that is newer than Excel 2007.
pub(crate) fn plain_name(name: &str) -> String {
    let name = name.to_uppercase();
    let name = name.strip_prefix("_XLFN.").unwrap_or(&name);
    name.strip_prefix("_XLWS.").unwrap_or(name).to_owned()
}

/// Sorted `NAME` (`NotText`) or `NAME:TAG` lines (`V` Volatile, `T` Text,
/// `M` MaybeText, `0`/`1` Argument { from }). Packed into one string to avoid
/// `__DATA_CONST` relocations.
const FUNCTIONS: &str = concat!(
    "ABS\n",
    "ACOS\n",
    "ADDRESS:T\n",
    "AGGREGATE\n",
    "AND\n",
    "AREAS\n",
    "ASIN\n",
    "ATAN\n",
    "ATAN2\n",
    "AVEDEV\n",
    "AVERAGE\n",
    "AVERAGEA\n",
    "AVERAGEIF\n",
    "AVERAGEIFS\n",
    "CEILING\n",
    "CELL:M\n",
    "CHAR:T\n",
    "CHOOSE:1\n",
    "CLEAN:T\n",
    "CODE\n",
    "COLUMN\n",
    "COLUMNS\n",
    "COMBIN\n",
    "CONCAT:T\n",
    "CONCATENATE:T\n",
    "CONVERT\n",
    "CORREL\n",
    "COS\n",
    "COSH\n",
    "COUNT\n",
    "COUNTA\n",
    "COUNTBLANK\n",
    "COUNTIF\n",
    "COUNTIFS\n",
    "COVAR\n",
    "COVARIANCE.P\n",
    "COVARIANCE.S\n",
    "DATE\n",
    "DATEDIF\n",
    "DATEVALUE\n",
    "DAY\n",
    "DAYS\n",
    "DEGREES\n",
    "DEVSQ\n",
    "EDATE\n",
    "EOMONTH\n",
    "EVEN\n",
    "EXACT\n",
    "EXP\n",
    "FACT\n",
    "FALSE\n",
    "FILTER:M\n",
    "FIND\n",
    "FINDB\n",
    "FIXED:T\n",
    "FLOOR\n",
    "FORECAST\n",
    "FORECAST.LINEAR\n",
    "FORMULATEXT:T\n",
    "GCD\n",
    "GEOMEAN\n",
    "HARMEAN\n",
    "HLOOKUP:M\n",
    "HOUR\n",
    "HYPERLINK:T\n",
    "IF:1\n",
    "IFERROR:0\n",
    "IFNA:0\n",
    "IFS:0\n",
    "INDEX:M\n",
    "INDIRECT:V\n",
    "INFO:V\n",
    "INT\n",
    "INTERCEPT\n",
    "ISBLANK\n",
    "ISERR\n",
    "ISERROR\n",
    "ISEVEN\n",
    "ISLOGICAL\n",
    "ISNA\n",
    "ISNUMBER\n",
    "ISODD\n",
    "ISOWEEKNUM\n",
    "ISTEXT\n",
    "KURT\n",
    "LARGE\n",
    "LCM\n",
    "LEFT:T\n",
    "LEFTB:T\n",
    "LEN\n",
    "LENB\n",
    "LN\n",
    "LOG\n",
    "LOG10\n",
    "LOOKUP:M\n",
    "LOWER:T\n",
    "MATCH\n",
    "MAX\n",
    "MAXA\n",
    "MAXIFS\n",
    "MEDIAN\n",
    "MID:T\n",
    "MIDB:T\n",
    "MIN\n",
    "MINA\n",
    "MINIFS\n",
    "MINUTE\n",
    "MMULT\n",
    "MOD\n",
    "MODE\n",
    "MODE.SNGL\n",
    "MONTH\n",
    "MROUND\n",
    "N\n",
    "NA\n",
    "NETWORKDAYS\n",
    "NETWORKDAYS.INTL\n",
    "NORM.DIST\n",
    "NORMDIST\n",
    "NOT\n",
    "NOW:V\n",
    "NUMBERVALUE\n",
    "ODD\n",
    "OFFSET:V\n",
    "OR\n",
    "PEARSON\n",
    "PERCENTILE\n",
    "PERCENTILE.INC\n",
    "PI\n",
    "POWER\n",
    "PRODUCT\n",
    "PROPER:T\n",
    "QUARTILE\n",
    "QUARTILE.INC\n",
    "QUOTIENT\n",
    "RADIANS\n",
    "RAND:V\n",
    "RANDARRAY:V\n",
    "RANDBETWEEN:V\n",
    "RANK\n",
    "RANK.AVG\n",
    "RANK.EQ\n",
    "REPLACE:T\n",
    "REPLACEB:T\n",
    "REPT:T\n",
    "RIGHT:T\n",
    "RIGHTB:T\n",
    "ROUND\n",
    "ROUNDDOWN\n",
    "ROUNDUP\n",
    "ROW\n",
    "ROWS\n",
    "RSQ\n",
    "SEARCH\n",
    "SEARCHB\n",
    "SECOND\n",
    "SERIESSUM\n",
    "SIGN\n",
    "SIN\n",
    "SINH\n",
    "SKEW\n",
    "SLOPE\n",
    "SMALL\n",
    "SQRT\n",
    "STDEV\n",
    "STDEV.P\n",
    "STDEV.S\n",
    "STDEVA\n",
    "STDEVP\n",
    "SUBSTITUTE:T\n",
    "SUBTOTAL\n",
    "SUM\n",
    "SUMIF\n",
    "SUMIFS\n",
    "SUMPRODUCT\n",
    "SUMSQ\n",
    "SWITCH:1\n",
    "T:T\n",
    "TAN\n",
    "TANH\n",
    "TEXT:T\n",
    "TEXTAFTER:T\n",
    "TEXTBEFORE:T\n",
    "TEXTJOIN:T\n",
    "TIME\n",
    "TIMEVALUE\n",
    "TODAY:V\n",
    "TRANSPOSE:M\n",
    "TRIM:T\n",
    "TRIMMEAN\n",
    "TRUE\n",
    "TRUNC\n",
    "UPPER:T\n",
    "VALUE\n",
    "VAR\n",
    "VAR.P\n",
    "VAR.S\n",
    "VARP\n",
    "VLOOKUP:M\n",
    "WEEKDAY\n",
    "WEEKNUM\n",
    "WORKDAY\n",
    "WORKDAY.INTL\n",
    "XLOOKUP:M\n",
    "XMATCH\n",
    "XOR\n",
    "YEAR\n",
    "YEARFRAC\n",
);

#[cfg(test)]
mod tests {
    use super::FUNCTIONS;

    #[test]
    fn the_table_is_sorted_for_the_binary_search() {
        let names: Vec<&str> = FUNCTIONS
            .lines()
            .map(|line| line.split_once(':').map_or(line, |(name, _)| name))
            .collect();
        assert!(names.is_sorted_by(|a, b| a < b));
    }
}
