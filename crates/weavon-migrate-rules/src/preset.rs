use crate::{
    doctor::{self, Context, Guards, inputs::defaults_options},
    rules::{Disposition, Id, Rewrite},
    *,
};
use alloc::borrow::Cow;
use weavon_base::BoundedVec;

/// Source output conventions to preserve.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LegacyPreset {
    /// Preserve the 2.19 defaults.
    V2_19,
    /// Preserve the 3.1 defaults.
    V3_1,
}

/// Mode required by the selected preset.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CompatMode {
    /// Use the Pandoc option parser and defaults.
    Pandoc,
}

/// A fallback used only in the absence of an explicit math method.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HtmlMathMethod {
    /// Plain HTML without an external math library.
    PlainMath,
}

/// Wire version for external JSON filters.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FilterApiVersion {
    /// Pandoc JSON API 1.22.2.1.
    V1_22,
    /// Pandoc JSON API 1.24.
    V1_24,
}

impl FilterApiVersion {
    /// Numbers for the pandoc-api-version array.
    pub const fn components(self) -> &'static [u32] {
        match self {
            Self::V1_22 => &[1, 22, 2, 1],
            Self::V1_24 => &[1, 24],
        }
    }
}

/// The executable version reported to external filters.
pub const PANDOC_VERSION: &str = "3.15";

/// A selected preset and the guarded changes to one conversion.
#[derive(Debug, PartialEq, Eq)]
pub struct Plan<'a> {
    /// Version chosen by the caller.
    pub preset: LegacyPreset,
    /// Effective compatibility mode.
    pub mode: CompatMode,
    /// External JSON protocol.
    pub filter_api: FilterApiVersion,
    /// Version to advertise to the filter process.
    pub pandoc_version: &'static str,
    /// Fallback for implicit HTML math.
    pub math_default: Option<HtmlMathMethod>,
    /// Rewritten arguments in their original order, without the selector.
    pub argv: BoundedVec<String>,
    /// Findings for the original arguments.
    pub diagnostics: Report<'static>,
    /// Findings for the optional defaults input.
    pub defaults: Option<Report<'a>>,
}

/// Plan a job with at most one defaults file. No selector returns no plan.
pub fn resolve<'a>(
    args: &[&str],
    defaults: Option<(&'a str, &str)>,
    fuel: &mut Fuel,
) -> Result<Option<Plan<'a>>> {
    Defaults::default().resolve(args, defaults, fuel, &|_| false)
}

#[inline(never)]
fn push_str(out: &mut BoundedVec<String>, s: &str, fuel: &mut Fuel) -> Result<()> {
    out.push(join(&[s], fuel)?, fuel)?;
    Ok(())
}

/// All guards for a job, including defaults files in application order.
#[derive(Clone, Copy, Default)]
pub struct Defaults(Guards);

impl Defaults {
    /// Record an option from a parsed defaults file before planning.
    pub fn observe(&mut self, key: &str, value: Option<&str>) {
        self.0.observe(&option(key, value));
    }

    /// Return a replacement for a defaults value only when the whole job permits it.
    pub fn rewrite(&self, key: &str, value: &str, fuel: &mut Fuel) -> Result<Option<String>> {
        let o = option(key, Some(value));
        if self.0.unknown || o.dynamic {
            return Ok(None);
        }
        for rule in &rules::RULES {
            if let Some(Disposition::ProvedRewrite(edit)) = rule.variant(o.key).map(|v| v.action) {
                return doctor::replacement(edit, &o, self.0, doctor::Target::Yaml, fuel);
            }
        }
        Ok(None)
    }

    /// Plan with all observed defaults and the host parser's option arities.
    #[inline(never)]
    pub fn resolve<'a>(
        &mut self,
        args: &[&str],
        defaults: Option<(&'a str, &str)>,
        fuel: &mut Fuel,
        required: &dyn Fn(&str) -> bool,
    ) -> Result<Option<Plan<'a>>> {
        let opts = doctor::parse_with(args, fuel, required)?;
        let mut selected = None;
        for o in opts.iter().filter(|o| o.key == "legacy-preset") {
            let p = match o.value.as_deref() {
                Some("2.19") => LegacyPreset::V2_19,
                Some("3.1") => LegacyPreset::V3_1,
                _ => return Err(Error::Usage(UsageError::InvalidPreset)),
            };
            if selected.replace(p).is_some_and(|old| old != p) {
                return Err(Error::Usage(UsageError::ConflictingPresets));
            }
        }
        let Some(preset) = selected else {
            return Ok(None);
        };
        let (filter_api, pin) = match preset {
            LegacyPreset::V2_19 => (FilterApiVersion::V1_22, "2.19"),
            LegacyPreset::V3_1 => (FilterApiVersion::V1_24, "3.1"),
        };
        let source = Source::parse(pin)?;
        let ctx = Context {
            source,
            ..Context::default()
        };
        let mut guards = self.0;
        for o in opts.iter() {
            if o.key == "compat" {
                const NATIVE_MODE: &str = "native";
                match o.value.as_deref() {
                    Some(NATIVE_MODE | "weavon") => {
                        return Err(Error::Usage(UsageError::NativeConflict));
                    }
                    Some("pandoc" | "pandoc-3.13" | "pandoc-3.14" | "pandoc-3.15") => {}
                    _ => return Err(Error::Usage(UsageError::InvalidCompat)),
                }
            }
            guards.observe(o);
        }
        let defaults = if let Some((file, text)) = defaults {
            check_size(text.len(), fuel)?;
            let mut report = Report::new(file, source, fuel)?;
            let (keys, _) = defaults_options(text, &mut report, fuel)?;
            for o in keys.iter() {
                guards.observe(o);
            }
            doctor::inspect_with(
                &keys,
                ctx,
                doctor::Target::Yaml,
                false,
                guards,
                &mut report,
                fuel,
            )?;
            Some(report.finish(fuel)?)
        } else {
            None
        };
        self.0 = guards;
        let mut diagnostics = Report::new("argv", source, fuel)?;
        doctor::inspect_with(
            &opts,
            ctx,
            doctor::Target::Argv,
            false,
            guards,
            &mut diagnostics,
            fuel,
        )?;
        let diagnostics = diagnostics.finish(fuel)?;
        let mut findings = diagnostics.findings.iter().peekable();
        let mut argv = BoundedVec::new();
        let mut next = 0;
        for o in opts.iter() {
            let index = o.at.1 - 1;
            while findings.peek().is_some_and(|f| f.column < index + 1) {
                findings.next();
            }
            let mut edit = None;
            while let Some(f) = findings.next_if(|f| f.column == index + 1) {
                if let Some(s) = &f.replacement
                    && let Some(Disposition::ProvedRewrite(plan)) =
                        f.rule.rule().variant(o.key).map(|v| v.action)
                {
                    edit = Some((plan, s.as_str()));
                }
            }
            if o.key != "legacy-preset" && edit.is_none() {
                continue;
            }
            for s in &args[next..index] {
                push_str(&mut argv, s, fuel)?;
            }
            next = index + o.width;
            if let Some((rule, s)) = edit {
                if rule == Rewrite::Embed {
                    for token in s.split_ascii_whitespace() {
                        push_str(&mut argv, token, fuel)?;
                    }
                } else if !s.is_empty() {
                    push_str(&mut argv, s, fuel)?;
                }
            }
        }
        for s in &args[next..] {
            push_str(&mut argv, s, fuel)?;
        }
        Ok(Some(Plan {
            preset,
            mode: CompatMode::Pandoc,
            filter_api,
            pandoc_version: PANDOC_VERSION,
            math_default: match Id::M27.rule().variant("to").map(|v| v.action) {
                Some(Disposition::PresetDefault(method)) if guards.math() == 0 => Some(method),
                _ => None,
            },
            argv,
            diagnostics,
            defaults,
        }))
    }
}

fn option<'a>(key: &'a str, value: Option<&'a str>) -> doctor::Opt<'a> {
    doctor::Opt {
        key: doctor::key_alias(key),
        value: value.map(Cow::Borrowed),
        at: (1, 1),
        width: 1,
        dynamic: value.is_some_and(|v| v.contains(['$', '\x60'])),
        bundled: false,
    }
}
