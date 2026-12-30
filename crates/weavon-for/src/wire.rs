pub(crate) const fn nth_nul_str(table: &'static str, mut idx: usize) -> &'static str {
    let bytes = table.as_bytes();
    let mut start = 0;
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == 0 {
            if idx == 0 {
                let Ok(s) = std::str::from_utf8(bytes.split_at(i).0.split_at(start).1) else {
                    unreachable!()
                };
                return s;
            }
            idx -= 1;
            start = i + 1;
        }
        i += 1;
    }
    ""
}

macro_rules! wire_enum {
    ($(#[$meta:meta])* $name:ident { $($(#[$variant_meta:meta])* $variant:ident => $wire:literal,)+ }) => {
        $(#[$meta])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
        pub enum $name {
            $($(#[$variant_meta])* $variant,)+
        }

        impl $name {
            /// Each value, in declaration order.
            pub const ALL: &'static [Self] = &[$(Self::$variant,)+];

            const WIRE_NAMES: &'static str = concat!($($wire, "\0",)+);

            /// The name in packs and in reports.
            #[must_use]
            pub const fn as_str(self) -> &'static str {
                $crate::wire::nth_nul_str(Self::WIRE_NAMES, self as usize)
            }

            /// The value that has this name in packs and in reports.
            #[must_use]
            pub fn parse(name: &str) -> Option<Self> {
                Self::ALL.iter().copied().find(|v| v.as_str() == name)
            }
        }

        impl std::fmt::Display for $name {
            fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str(self.as_str())
            }
        }
    };
}

pub(crate) use wire_enum;
