//! The values of a format. One declaration of a type gives both its form in
//! the file and the checks of the load.

use std::rc::Rc;

use crate::budget::MeteredVec;
use crate::engine::{Cmd, Meaning};
use crate::error::{Halt, Limit};
use crate::format::{FormatError, Formatted, Reader, Stored, Writer, require};
use crate::hyphen::{Level, PatternNode};
use crate::math::MAX_MATH_CHAR;
use crate::mouth::Encoding;
use crate::node::{
    BoxKind, BoxNode, Discretionary, GlueKind, GlueSet, Glyph, Held, Insert, KernKind, Language,
    LeaderItem, LeaderKind, Leaders, Ligature, List, Margin, Mark, MathEdge, Node, Nodes, Rule,
    Whatsit,
};
use crate::primitives::{GlueParam, Primitive};
use crate::scaled::{Glue, Order, Scaled};
use crate::scan::MAX_REGISTER;
use crate::store::{Glues, Lists, Scalars, Var};
use crate::token::{Cat, Macro, Name, Prefixes, Shared, Spelling, Token, TokenList, Word};

/// A condition after `where` applies to a value that the load made.
macro_rules! records {
    ($($type:ident $(where |$value:ident, $context:pat_param| $check:expr;)? {
        $($field:ident)*
    })*) => {$(
        impl Stored for $type {
            fn save(&self, out: &mut Writer) -> Formatted<()> {
                $(self.$field.save(out)?;)*
                Ok(())
            }

            fn load(input: &mut Reader<'_>) -> Formatted<Self> {
                $(let $field = Stored::load(input)?;)*
                let loaded = $type { $($field),* };
                $({
                    let ($value, $context) = (&loaded, &*input);
                    require($check)?;
                })?
                Ok(loaded)
            }
        }
    )*};
}

/// Each variant has a number. A format cannot have a value of a variant that
/// is not in the declaration.
macro_rules! choices {
    ($($type:ident $(where |$value:ident, $context:pat_param| $check:expr;)? {
        $($number:literal $variant:ident $(($($field:ident),*))?)*
    })*) => {$(
        impl Stored for $type {
            fn save(&self, out: &mut Writer) -> Formatted<()> {
                match self {
                    $($type::$variant $(($($field),*))? => {
                        out.raw(&[$number])?;
                        $($($field.save(out)?;)*)?
                    })*
                    #[allow(unreachable_patterns, reason = "most types have each variant")]
                    _ => return Err(FormatError::NotComplete),
                }
                Ok(())
            }

            fn load(input: &mut Reader<'_>) -> Formatted<Self> {
                let loaded = match u8::load(input)? {
                    $($number => {
                        $($(let $field = Stored::load(input)?;)*)?
                        $type::$variant $(($($field),*))?
                    })*
                    _ => return Err(FormatError::Damaged),
                };
                $({
                    let ($value, $context) = (&loaded, &*input);
                    require($check)?;
                })?
                Ok(loaded)
            }
        }
    )*};
}

records! {
    BoxNode { kind width height depth shift glue is_display list }
    Discretionary { pre post replace }
    Glue { width stretch stretch_order shrink shrink_order is_new }
    Glyph where |glyph, input| usize::from(glyph.font) < input.fonts; { font code }
    Insert { class size max_depth split_top cost list }
    Language { number left_min right_min }
    Leaders { kind glue item }
    Level { letters level }
    Ligature { glyph original left_boundary right_boundary }
    Mark { class text }
    PatternNode { letter sibling child levels }
    Prefixes { long outer protected }
    Rule { width height depth }
}

choices! {
    Encoding { 0 Utf8 1 Bytes }
    Order { 0 Normal 1 Fil 2 Fill 3 Filll }
    BoxKind { 0 Horizontal 1 Vertical }
    GlueSet { 0 Natural 1 Stretch(order, ratio) 2 Shrink(order, ratio) }
    KernKind { 0 Font 1 Explicit 2 Accent 3 Mu 4 Margin(margin) }
    Margin { 0 Left 1 Right }
    GlueKind { 0 Normal 1 Param(param) 2 NonScript 3 Mu }
    LeaderKind { 0 Aligned 1 Centered 2 Expanded }
    LeaderItem { 0 Box(boxed) 1 Rule(rule) }
    MathEdge { 0 On 1 Off }
    Whatsit {
        0 Special(text) 1 Write(stream, text) 2 OpenOut(stream, name) 3 CloseOut(stream)
        4 Language(language) 5 SavePosition
    }
    Node {
        0 Char(glyph) 1 Ligature(ligature) 2 Kern(size, kind) 3 Glue(glue, kind)
        4 Leaders(leaders) 5 Penalty(penalty) 6 Rule(rule) 7 Box(boxed)
        8 Discretionary(parts) 9 Mark(mark) 10 Insert(insert) 11 Adjust(list)
        12 Whatsit(whatsit) 13 Math(edge, size)
    }
    Spelling { 0 Control(text) 1 Active(ch) 2 Font(text) }
    Scalars { 0 Count 1 Dimen }
    Glues { 0 Skip 1 MuSkip }
    Lists { 0 Toks }
    Var where |var, _| var.index() <= MAX_REGISTER as u32; {
        0 Scalar(table, index) 1 Glue(table, index) 2 Toks(table, index)
    }
    Cmd where |cmd, input| match cmd {
        Cmd::MathCharDef(code) => (0..=MAX_MATH_CHAR).contains(code),
        Cmd::Font(font) => (*font as usize) < input.fonts,
        _ => true,
    }; {
        0 Undefined 1 Frozen 2 Char(ch, cat) 3 Primitive(primitive) 4 CharDef(ch)
        5 MathCharDef(code) 6 Var(var) 7 Font(font) 8 EndTemplate 9 EndCell
    }
    Meaning { 0 Cmd(cmd) 1 Macro(code) }
}

macro_rules! integers {
    ($($type:ident)*) => {$(
        impl Stored for $type {
            fn save(&self, out: &mut Writer) -> Formatted<()> {
                out.raw(&self.to_le_bytes())
            }

            fn load(input: &mut Reader<'_>) -> Formatted<Self> {
                input.array().map($type::from_le_bytes)
            }
        }
    )*};
}

integers! { u8 u16 u32 u64 i32 }

/// The largest quotient of two sizes with 32 bits. The ratio of a [`GlueSet`]
/// is such a quotient.
const LARGEST_QUOTIENT: f64 = -(i32::MIN as f64);

macro_rules! converted {
    ($($type:ty as $form:ty: |$value:ident| $save:expr, |$saved:ident, $context:pat_param| $load:expr;)*) => {$(
        impl Stored for $type {
            fn save(&self, out: &mut Writer) -> Formatted<()> {
                let $value = self;
                <$form>::save(&$save, out)
            }

            fn load(input: &mut Reader<'_>) -> Formatted<Self> {
                let $saved = <$form>::load(input)?;
                let $context = input;
                $load.ok_or(FormatError::Damaged)
            }
        }
    )*};
}

converted! {
    bool as u8: |value| u8::from(*value), |saved, _| (saved < 2).then_some(saved == 1);
    usize as u32: |value| u32::try_from(*value).unwrap_or(u32::MAX), |saved, _| Some(saved as usize);
    char as u32: |value| u32::from(*value), |saved, _| char::from_u32(saved);
    f64 as u64: |value| value.to_bits(), |saved, _| Some(f64::from_bits(saved)).filter(|ratio| ratio.abs() <= LARGEST_QUOTIENT);
    Scaled as i32: |value| value.0, |saved, _| Some(Scaled(saved));
    Cat as u8: |value| *value as u8, |saved, _| Cat::of_token(saved);
    Name as Token: |value| Token::name(*value), |saved, _| saved.as_name();
    Token as u32: |value| value.bits(), |saved, input| Token::from_bits(saved, input.names);
    Word as u32: |value| value.bits(), |saved, input| Word::from_bits(saved, input.names);
    Primitive as u16: |value| value.number(), |saved, _| Primitive::from_number(saved);
    GlueParam as u8: |value| *value as u8, |saved, _| GlueParam::ALL.get(usize::from(saved)).copied();
}

impl Stored for Rc<str> {
    fn save(&self, out: &mut Writer) -> Formatted<()> {
        out.text(self.as_bytes())
    }

    fn load(input: &mut Reader<'_>) -> Formatted<Self> {
        let text = input.text()?;
        // The owner of the copy pays for it, but only after the copy.
        let _room = input.meter.lease(text.len())?;
        Ok(text.into())
    }
}

impl<T: Stored> Stored for Option<T> {
    fn save(&self, out: &mut Writer) -> Formatted<()> {
        self.is_some().save(out)?;
        self.as_ref().map_or(Ok(()), |value| value.save(out))
    }

    fn load(input: &mut Reader<'_>) -> Formatted<Self> {
        bool::load(input)?.then(|| T::load(input)).transpose()
    }
}

impl<T: Stored> Stored for Held<T> {
    fn save(&self, out: &mut Writer) -> Formatted<()> {
        (**self).save(out)
    }

    fn load(input: &mut Reader<'_>) -> Formatted<Self> {
        Ok(Held::new(T::load(input)?, &input.meter)?)
    }
}

fn save_items<T: Stored>(items: &[T], out: &mut Writer) -> Formatted<()> {
    out.count(items.len())?;
    items.iter().try_for_each(|item| item.save(out))
}

fn load_items<T: Stored>(input: &mut Reader<'_>) -> Formatted<MeteredVec<T>> {
    let count = input.count()?;
    let mut items = MeteredVec::new(&input.meter);
    items.reserve(count)?;
    for _ in 0..count {
        items.push(T::load(input)?)?;
    }
    Ok(items)
}

impl<T: Stored + Clone> Stored for Shared<T> {
    fn save(&self, out: &mut Writer) -> Formatted<()> {
        save_items(self.items(), out)
    }

    fn load(input: &mut Reader<'_>) -> Formatted<Self> {
        Ok(Shared::new(&load_items(input)?, &input.meter)?)
    }
}

impl Stored for TokenList {
    fn save(&self, out: &mut Writer) -> Formatted<()> {
        save_items(self.tokens(), out)
    }

    fn load(input: &mut Reader<'_>) -> Formatted<Self> {
        Ok(TokenList::new(&load_items(input)?, &input.meter)?)
    }
}

impl Stored for List {
    fn save(&self, out: &mut Writer) -> Formatted<()> {
        save_items(self.nodes(), out)
    }

    fn load(input: &mut Reader<'_>) -> Formatted<Self> {
        let count = input.count()?;
        if count == 0 {
            return Ok(List::default());
        }
        let Some(levels) = input.levels.checked_sub(1) else {
            return Err(Halt::Limit(Limit::BoxNesting).into());
        };
        input.levels = levels;
        let mut nodes = Nodes::new(&input.meter);
        for _ in 0..count {
            nodes.push(Node::load(input)?)?;
        }
        input.levels += 1;
        Ok(List::of(nodes, &input.meter)?)
    }
}

impl Stored for Rc<Macro> {
    fn save(&self, out: &mut Writer) -> Formatted<()> {
        self.prefixes.save(out)?;
        self.replacement_start.save(out)?;
        save_items(&self.code, out)
    }

    fn load(input: &mut Reader<'_>) -> Formatted<Self> {
        let prefixes = Prefixes::load(input)?;
        let replacement_start = usize::load(input)?;
        let code = load_items(input)?;
        require(Macro::is_program(&code, replacement_start))?;
        let code = Macro::new(prefixes, replacement_start, code.into_vec(), &input.meter)?;
        Ok(Rc::new(code))
    }
}
