// Macros that write test cases as tables and test documents as short trees.
// The test modules of the format crates include this file by its path.

/// An array of tuples. Each row is a tuple, and `in` gives its first value to
/// each row below it.
#[allow(unused_macros, reason = "a test module uses a part of this file")]
macro_rules! rows {
    ($($($x:expr),+ => $y:expr;)+) => { [$(($($x,)+ $y)),+] };
    ($(in $c:literal: $($($x:expr),+ => $y:expr;)+)+) => { [$($(($c, $($x,)+ $y)),+),+] };
}

/// An `assert_eq!` for each row. `f(a): b => c;` checks `f(a, b)` against `c`,
/// and `f?` adds the `?` operator.
#[allow(unused_macros, reason = "a test module uses a part of this file")]
macro_rules! assert_rows {
    (@ $f:ident ($($p:expr),*) ($($x:expr),+) $y:expr, $($q:tt)?) => {
        assert_eq!($f($($p,)* $($x),+) $($q)?, $y, "{}", stringify!($($x),+))
    };
    ($f:ident: $($($x:expr),+ => $y:expr;)+) => { $(assert_rows!(@ $f () ($($x),+) $y,);)+ };
    ($f:ident?: $($($x:expr),+ => $y:expr;)+) => { $(assert_rows!(@ $f () ($($x),+) $y, ?);)+ };
    ($f:ident $p:tt: $($($x:expr),+ => $y:expr;)+) => { $(assert_rows!(@ $f $p ($($x),+) $y,);)+ };
    ($f:ident $p:tt?: $($($x:expr),+ => $y:expr;)+) => { $(assert_rows!(@ $f $p ($($x),+) $y, ?);)+ };
    ($($x:expr => $y:expr;)+) => { $(assert_eq!($x, $y, "{}", stringify!($x));)+ };
}

/// A document with these blocks and no metadata.
#[allow(unused_macros, reason = "a test module uses a part of this file")]
macro_rules! doc {
    ($($x:tt)*) => { weavon_ast::Pandoc { blocks: ast!($($x)*), ..Default::default() } };
}

/// The `Attr` of `"id" "class" "class", "key" = "value"`.
#[allow(unused_macros, reason = "a test module uses a part of this file")]
macro_rules! attr {
    () => { weavon_ast::Attr::default() };
    ($id:literal $($class:literal)* $(, $k:literal = $v:literal)*) => {
        weavon_ast::Attr::new($id, vec![$($class.into()),*], vec![$(($k.into(), $v.into())),*])
    };
}

/// A table with these columns and rows. Each column is an alignment and a width.
#[allow(unused_macros, reason = "a test module uses a part of this file")]
macro_rules! table {
    ([$($align:ident $($w:literal)?),*] $(, $($part:tt)*)?) => {
        table!(vec![$(table!(@col $align $($w)?)),*] $(, $($part)*)?)
    };
    (@col $align:ident) => {
        weavon_ast::ColSpec {
            align: weavon_ast::Alignment::$align,
            width: weavon_ast::ColWidth::ColWidthDefault,
        }
    };
    (@col $align:ident $w:literal) => {
        weavon_ast::ColSpec {
            align: weavon_ast::Alignment::$align,
            width: weavon_ast::ColWidth::ColWidth($w),
        }
    };
    ($cols:expr $(, caption: $c:expr)? $(, head: $h:expr)? $(, body: $b:expr)? $(, foot: $f:expr)?) => {
        weavon_ast::Block::Table(Box::new(weavon_ast::Table {
            col_specs: $cols.into(),
            $(caption: weavon_ast::Caption { short: None, long: $c },)?
            $(head: weavon_ast::TableHead { rows: $h, ..Default::default() },)?
            $(bodies: vec![weavon_ast::TableBody { body: $b, ..Default::default() }],)?
            $(foot: weavon_ast::TableFoot { rows: $f, ..Default::default() },)?
            ..Default::default()
        }))
    };
}

/// A table row of cells.
#[allow(unused_macros, reason = "a test module uses a part of this file")]
macro_rules! row {
    ($($cell:expr),*) => { weavon_ast::Row { cells: vec![$($cell),*], ..Default::default() } };
}

/// A table cell with its content, and an alignment, row span and column span.
#[allow(unused_macros, reason = "a test module uses a part of this file")]
macro_rules! cell {
    ($align:ident $rows:literal $columns:literal, $content:expr) => {
        weavon_ast::Cell {
            align: weavon_ast::Alignment::$align,
            row_span: $rows,
            col_span: $columns,
            content: $content,
            ..Default::default()
        }
    };
    ($content:expr) => {
        weavon_ast::Cell {
            content: $content,
            ..Default::default()
        }
    };
}

/// A list of blocks or inlines. A node is its variant, its attributes in braces
/// and its content in brackets. A string is a `Str`, and `_` is a `Space`. Other
/// nodes are a variable, a call, or an expression in parentheses.
#[allow(unused_macros, reason = "a test module uses a part of this file")]
macro_rules! ast {
    (@ [$($o:tt)*]) => { vec![$($o)*] };
    (@ [$($o:tt)*] _ $($r:tt)*) => { ast!(@ [$($o)* weavon_ast::Inline::Space,] $($r)*) };
    (@ [$($o:tt)*] $s:literal $($r:tt)*) => {
        ast!(@ [$($o)* weavon_ast::Inline::Str($s.into()),] $($r)*)
    };
    (@ [$($o:tt)*] SoftBreak $($r:tt)*) => {
        ast!(@ [$($o)* weavon_ast::Inline::SoftBreak,] $($r)*)
    };
    (@ [$($o:tt)*] LineBreak $($r:tt)*) => {
        ast!(@ [$($o)* weavon_ast::Inline::LineBreak,] $($r)*)
    };
    (@ [$($o:tt)*] HorizontalRule $($r:tt)*) => {
        ast!(@ [$($o)* weavon_ast::Block::HorizontalRule,] $($r)*)
    };
    (@ [$($o:tt)*] Para [$($x:tt)*] $($r:tt)*) => {
        ast!(@ [$($o)* weavon_ast::Block::Para(ast!($($x)*)),] $($r)*)
    };
    (@ [$($o:tt)*] Plain [$($x:tt)*] $($r:tt)*) => {
        ast!(@ [$($o)* weavon_ast::Block::Plain(ast!($($x)*)),] $($r)*)
    };
    (@ [$($o:tt)*] BlockQuote [$($x:tt)*] $($r:tt)*) => {
        ast!(@ [$($o)* weavon_ast::Block::BlockQuote(ast!($($x)*)),] $($r)*)
    };
    (@ [$($o:tt)*] LineBlock [$([$($x:tt)*])*] $($r:tt)*) => {
        ast!(@ [$($o)* weavon_ast::Block::LineBlock(vec![$(ast!($($x)*)),*]),] $($r)*)
    };
    (@ [$($o:tt)*] BulletList [$([$($x:tt)*])*] $($r:tt)*) => {
        ast!(@ [$($o)* weavon_ast::Block::BulletList(vec![$(ast!($($x)*)),*]),] $($r)*)
    };
    (@ [$($o:tt)*] OrderedList [$([$($x:tt)*])*] $($r:tt)*) => {
        ast!(@ [$($o)* weavon_ast::Block::ordered_list(
            weavon_ast::ListAttributes::default(), vec![$(ast!($($x)*)),*]
        ),] $($r)*)
    };
    (@ [$($o:tt)*] OrderedList ($n:literal $s:ident $d:ident) [$([$($x:tt)*])*] $($r:tt)*) => {
        ast!(@ [$($o)* weavon_ast::Block::ordered_list(
            weavon_ast::ListAttributes {
                start: $n,
                style: weavon_ast::ListNumberStyle::$s,
                delim: weavon_ast::ListNumberDelim::$d,
            },
            vec![$(ast!($($x)*)),*],
        ),] $($r)*)
    };
    (@ [$($o:tt)*] DefinitionList [$([$($t:tt)*] ($([$($x:tt)*])*))*] $($r:tt)*) => {
        ast!(@ [$($o)* weavon_ast::Block::DefinitionList(
            vec![$((ast!($($t)*), vec![$(ast!($($x)*)),*])),*]
        ),] $($r)*)
    };
    (@ $o:tt Header $n:literal [$($x:tt)*] $($r:tt)*) => { ast!(@ $o Header $n {} [$($x)*] $($r)*) };
    (@ [$($o:tt)*] Header $n:literal {$($a:tt)*} [$($x:tt)*] $($r:tt)*) => {
        ast!(@ [$($o)* weavon_ast::Block::header($n, attr!($($a)*), ast!($($x)*)),] $($r)*)
    };
    (@ $o:tt Div [$($x:tt)*] $($r:tt)*) => { ast!(@ $o Div {} [$($x)*] $($r)*) };
    (@ [$($o:tt)*] Div {$($a:tt)*} [$($x:tt)*] $($r:tt)*) => {
        ast!(@ [$($o)* weavon_ast::Block::div(attr!($($a)*), ast!($($x)*)),] $($r)*)
    };
    (@ $o:tt Figure [$($x:tt)*] $($r:tt)*) => { ast!(@ $o Figure {} [$($x)*] $($r)*) };
    (@ [$($o:tt)*] Figure {$($a:tt)*} [$($x:tt)*] $($r:tt)*) => {
        ast!(@ [$($o)* weavon_ast::Block::figure(
            attr!($($a)*), weavon_ast::Caption::default(), ast!($($x)*)
        ),] $($r)*)
    };
    (@ $o:tt CodeBlock $s:literal $($r:tt)*) => { ast!(@ $o CodeBlock {} $s $($r)*) };
    (@ [$($o:tt)*] CodeBlock {$($a:tt)*} $s:literal $($r:tt)*) => {
        ast!(@ [$($o)* weavon_ast::Block::code_block(attr!($($a)*), $s.into()),] $($r)*)
    };
    (@ [$($o:tt)*] RawBlock $f:literal $s:literal $($r:tt)*) => {
        ast!(@ [$($o)* weavon_ast::Block::raw_block(weavon_ast::Format::new($f), $s.into()),] $($r)*)
    };
    (@ [$($o:tt)*] RawInline $f:literal $s:literal $($r:tt)*) => {
        ast!(@ [$($o)* weavon_ast::Inline::raw_inline(weavon_ast::Format::new($f), $s.into()),] $($r)*)
    };
    (@ $o:tt Code $s:literal $($r:tt)*) => { ast!(@ $o Code {} $s $($r)*) };
    (@ [$($o:tt)*] Code {$($a:tt)*} $s:literal $($r:tt)*) => {
        ast!(@ [$($o)* weavon_ast::Inline::code(attr!($($a)*), $s.into()),] $($r)*)
    };
    (@ [$($o:tt)*] Math $k:ident $s:literal $($r:tt)*) => {
        ast!(@ [$($o)* weavon_ast::Inline::Math(weavon_ast::MathType::$k, $s.into()),] $($r)*)
    };
    (@ [$($o:tt)*] Quoted $k:ident [$($x:tt)*] $($r:tt)*) => {
        ast!(@ [$($o)* weavon_ast::Inline::Quoted(weavon_ast::QuoteType::$k, ast!($($x)*)),] $($r)*)
    };
    (@ $o:tt Span [$($x:tt)*] $($r:tt)*) => { ast!(@ $o Span {} [$($x)*] $($r)*) };
    (@ [$($o:tt)*] Span {$($a:tt)*} [$($x:tt)*] $($r:tt)*) => {
        ast!(@ [$($o)* weavon_ast::Inline::span(attr!($($a)*), ast!($($x)*)),] $($r)*)
    };
    (@ $o:tt $k:ident [$($x:tt)*] -> $($r:tt)*) => { ast!(@ $o $k {} [$($x)*] -> $($r)*) };
    (@ $o:tt $k:ident {$($a:tt)*} [$($x:tt)*] -> $u:literal $($r:tt)*) => {
        ast!(@ $o $k {$($a)*} [$($x)*] -> ($u, "") $($r)*)
    };
    (@ [$($o:tt)*] Link {$($a:tt)*} [$($x:tt)*] -> ($u:expr, $t:expr) $($r:tt)*) => {
        ast!(@ [$($o)* weavon_ast::Inline::link(
            attr!($($a)*), ast!($($x)*), weavon_ast::Target::new($u, $t)
        ),] $($r)*)
    };
    (@ [$($o:tt)*] Image {$($a:tt)*} [$($x:tt)*] -> ($u:expr, $t:expr) $($r:tt)*) => {
        ast!(@ [$($o)* weavon_ast::Inline::image(
            attr!($($a)*), ast!($($x)*), weavon_ast::Target::new($u, $t)
        ),] $($r)*)
    };
    (@ [$($o:tt)*] $k:ident [$($x:tt)*] $($r:tt)*) => {
        ast!(@ [$($o)* weavon_ast::Inline::$k(ast!($($x)*)),] $($r)*)
    };
    (@ [$($o:tt)*] $m:ident!($($x:tt)*) $($r:tt)*) => { ast!(@ [$($o)* $m!($($x)*),] $($r)*) };
    (@ [$($o:tt)*] $f:ident ($($x:tt)*) $($r:tt)*) => { ast!(@ [$($o)* $f($($x)*),] $($r)*) };
    (@ [$($o:tt)*] $v:ident $($r:tt)*) => { ast!(@ [$($o)* $v,] $($r)*) };
    (@ [$($o:tt)*] ($e:expr) $($r:tt)*) => { ast!(@ [$($o)* $e,] $($r)*) };
    ($($x:tt)*) => { ast!(@ [] $($x)*) };
}
