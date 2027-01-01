//! A resource that no content stream uses does not break a rule.

use crate::gather::{Put as _, one};
use std::hash::Hash;
use std::rc::Rc;

use super::color::{Colors, Violation};
use super::font::Font;
use super::intent::{Process, Target};
use super::{Check, PdfXRuleId, Place, dict_of, follow, list_of, show, sweep, value_of};
use crate::content::{self, Item};
use crate::error::{Result, skip_damage};
use crate::limits::FormWork;
use crate::map::{CosMap, CosSet};
use crate::object::{Dict, Indirect, Name, ObjRef, Object};
use crate::page_edit::join_content;

const INVISIBLE_TEXT: i64 = 3;

/// Gives each key one number. Number 0 is the default value, which breaks no
/// rule.
struct Numbered<K, V> {
    values: Vec<Rc<V>>,
    numbers: CosMap<K, usize>,
}

impl<K: Eq + Hash, V: Default> Numbered<K, V> {
    fn new() -> Self {
        Numbered {
            values: vec![Rc::default()],
            numbers: CosMap::new(),
        }
    }

    fn insert(&mut self, key: K, value: Rc<V>) -> usize {
        let number = self.values.len();
        self.values.put(value);
        self.numbers.insert(key, number);
        number
    }

    fn get(&self, number: usize) -> Rc<V> {
        Rc::clone(&self.values[number])
    }
}

impl Numbered<Rc<Paint>, Paint> {
    fn number(&mut self, paint: Paint) -> usize {
        if let Some(&number) = self.numbers.get(&paint) {
            return number;
        }
        let paint = Rc::new(paint);
        self.insert(Rc::clone(&paint), paint)
    }
}

#[derive(Default, PartialEq, Eq, Hash)]
struct Paint {
    violations: Vec<Violation>,
    tile: Option<Tile>,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct Tile {
    pattern: ObjRef,
    paint: usize,
}

#[derive(PartialEq, Eq, Hash)]
enum FontKey {
    Object(ObjRef),
    Direct(Owner, &'static [u8], Name),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
struct State {
    fill: usize,
    /// Stays when `scn` selects a pattern. An uncolored pattern paints with it.
    fill_space: usize,
    stroke: usize,
    stroke_space: usize,
    font: usize,
    text_mode: i64,
}

#[derive(Clone, Copy)]
enum Side {
    Fill,
    Stroke,
}

impl State {
    fn painting(color: usize) -> State {
        State {
            fill: color,
            fill_space: color,
            stroke: color,
            stroke_space: color,
            font: 0,
            text_mode: 0,
        }
    }

    fn set_space(&mut self, side: Side, paint: usize) {
        match side {
            Side::Fill => self.fill_space = paint,
            Side::Stroke => self.stroke_space = paint,
        }
        self.set_paint(side, paint);
    }

    fn set_paint(&mut self, side: Side, paint: usize) {
        match side {
            Side::Fill => self.fill = paint,
            Side::Stroke => self.stroke = paint,
        }
    }

    fn space(self, side: Side) -> usize {
        match side {
            Side::Fill => self.fill_space,
            Side::Stroke => self.stroke_space,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Owner {
    /// The content has no `/Resources`.
    Nothing,
    Page(usize),
    Object(ObjRef),
    Type3(usize),
}

struct Resources {
    owner: Owner,
    dict: Dict,
}

struct Scope {
    resources: Rc<Resources>,
    spaces: Dict,
    devices: [usize; 3],
    named_spaces: CosMap<Name, usize>,
    patterns: CosMap<(Name, usize), usize>,
    fonts: CosMap<Name, usize>,
    graphics_states: CosMap<Name, Option<usize>>,
    drawn: CosSet<(Name, State)>,
    painted: CosSet<usize>,
    texts: CosSet<State>,
}

impl Scope {
    fn device(&self, process: Process) -> usize {
        self.devices[process as usize]
    }
}

struct Job {
    object: ObjRef,
    state: State,
    fallback: Rc<Resources>,
}

pub(super) struct Walker<'c, 'a, 's> {
    pub(super) check: &'c mut Check<'a, 's>,
    colors: Colors<'a, 's>,
    paints: Numbered<Rc<Paint>, Paint>,
    fonts: Numbered<FontKey, Font>,
    jobs: Vec<Job>,
    seen: CosSet<ObjRef>,
    done: CosSet<(ObjRef, State, usize, Owner)>,
    work: FormWork,
    targets: usize,
    page: usize,
}

impl<'c, 'a, 's> Walker<'c, 'a, 's> {
    #[inline(never)]
    pub(super) fn new(check: &'c mut Check<'a, 's>) -> Self {
        let colors = Colors::new(check.doc, check.profile);
        Walker {
            check,
            colors,
            paints: Numbered::new(),
            fonts: Numbered::new(),
            jobs: Vec::new(),
            seen: CosSet::new(),
            done: CosSet::new(),
            work: FormWork::default(),
            targets: 0,
            page: 0,
        }
    }

    pub(super) fn start_page(&mut self, number: usize, target: &Rc<Target>) {
        self.page = number;
        if !Rc::ptr_eq(&self.colors.target, target) {
            self.colors.target = Rc::clone(target);
            self.targets += 1;
        }
    }

    #[inline(never)]
    fn report(&mut self, rule: PdfXRuleId, object: Option<ObjRef>, message: impl Into<String>) {
        self.report_inner(rule, object, message.into());
    }

    #[inline(never)]
    fn report_inner(&mut self, rule: PdfXRuleId, object: Option<ObjRef>, message: String) {
        let place = Place::page(self.page, object);
        self.check.report(rule, place, message);
    }

    fn report_all(&mut self, violations: &[Violation]) {
        for violation in violations {
            self.report(violation.rule, violation.object, violation.message.clone());
        }
    }

    #[inline(never)]
    pub(super) fn page(&mut self, dict: &Dict, resources: Option<&Object>) -> Result<()> {
        let doc = self.check.doc;
        let resources = match follow(doc, resources)? {
            Some((_, Indirect::Object(Object::Dict(resources)))) => resources,
            _ => Dict::new(),
        };
        let resources = Rc::new(Resources {
            owner: Owner::Page(self.page),
            dict: resources,
        });
        let mut data = Vec::new();
        let contents = match follow(doc, dict.get(b"Contents"))? {
            Some((_, Indirect::Object(Object::Array(items)))) => items,
            Some((_, Indirect::Stream(_))) => dict.get(b"Contents").cloned().into_iter().collect(),
            _ => Vec::new(),
        };
        for item in &contents {
            let part = match follow(doc, Some(item))? {
                Some((_, Indirect::Stream(part))) => skip_damage(doc.stream_data(&part))?,
                _ => None,
            };
            match part {
                Some(part) => join_content(&mut data, &part, doc.limits())?,
                None => self.report(
                    PdfXRuleId::Unreadable,
                    item.as_reference(),
                    cold!("a content stream of the page is damaged"),
                ),
            }
        }
        self.group(dict, None, &resources.dict)?;
        let state = self.first_state(&resources.dict)?;
        self.run(&data, None, resources, state)?;
        self.finish()
    }

    pub(super) fn form(&mut self, object: ObjRef) -> Result<()> {
        let resources = Rc::new(Resources {
            owner: Owner::Nothing,
            dict: Dict::new(),
        });
        self.start_form(object, &resources)?;
        self.finish()
    }

    fn start_form(&mut self, object: ObjRef, fallback: &Rc<Resources>) -> Result<()> {
        let state = self.first_state(&fallback.dict)?;
        self.jobs.push(Job {
            object,
            state,
            fallback: Rc::clone(fallback),
        });
        Ok(())
    }

    fn finish(&mut self) -> Result<()> {
        while let Some(job) = self.jobs.pop() {
            self.stream(&job)?;
        }
        Ok(())
    }

    #[inline(never)]
    fn stream(&mut self, job: &Job) -> Result<()> {
        let doc = self.check.doc;
        let Some(Indirect::Stream(stream)) = skip_damage(doc.load_object(job.object))? else {
            return Ok(());
        };
        let resources = match dict_of(doc, &stream.dict, b"Resources")? {
            Some(dict) => Rc::new(Resources {
                owner: Owner::Object(job.object),
                dict,
            }),
            None => Rc::clone(&job.fallback),
        };
        let run = (job.object, job.state, self.targets, resources.owner);
        if !self.done.insert(run) {
            return Ok(());
        }
        self.group(&stream.dict, Some(job.object), &resources.dict)?;
        match skip_damage(doc.stream_data(&stream))? {
            Some(data) => self.run(&data, Some(job.object), resources, job.state),
            None => {
                let message = cold!("a content stream is damaged");
                self.report(PdfXRuleId::Unreadable, Some(job.object), message);
                Ok(())
            }
        }
    }

    fn group(&mut self, dict: &Dict, object: Option<ObjRef>, resources: &Dict) -> Result<()> {
        let doc = self.check.doc;
        let Some(group) = dict_of(doc, dict, b"Group")? else {
            return Ok(());
        };
        if !group.has_name(b"S", b"Transparency") {
            return Ok(());
        }
        if self.check.profile.is_opaque() {
            self.report(
                PdfXRuleId::Transparency,
                object,
                cold!("the content is a transparency group"),
            );
        } else if let Some(space) = group.get(b"CS") {
            let spaces = self.colors.spaces_of(resources)?;
            let violations = self.colors.check(space, &spaces)?;
            self.report_all(&violations);
        }
        Ok(())
    }

    fn device_paint(&mut self, process: Process, spaces: &Dict) -> Result<usize> {
        let violations = self.colors.device(process, spaces)?;
        Ok(self.paints.number(Paint {
            violations,
            tile: None,
        }))
    }

    /// Content starts in black `DeviceGray`.
    fn first_state(&mut self, resources: &Dict) -> Result<State> {
        let spaces = self.colors.spaces_of(resources)?;
        Ok(State::painting(self.device_paint(Process::Gray, &spaces)?))
    }

    fn run(
        &mut self,
        data: &[u8],
        object: Option<ObjRef>,
        resources: Rc<Resources>,
        mut state: State,
    ) -> Result<()> {
        let limits = self.check.doc.limits();
        let Some(items) = skip_damage(content::parse(data, limits))? else {
            let message = cold!("a content stream does not follow the PDF syntax");
            self.report(PdfXRuleId::Unreadable, object, message);
            return Ok(());
        };
        if object.is_some_and(|object| !self.seen.insert(object)) {
            limits.run_forms(&mut self.work, items.len() as u64, 0)?;
        }
        let spaces = self.colors.spaces_of(&resources.dict)?;
        let mut scope = Scope {
            devices: [
                self.device_paint(Process::Gray, &spaces)?,
                self.device_paint(Process::Rgb, &spaces)?,
                self.device_paint(Process::Cmyk, &spaces)?,
            ],
            resources,
            spaces,
            named_spaces: CosMap::new(),
            patterns: CosMap::new(),
            fonts: CosMap::new(),
            graphics_states: CosMap::new(),
            drawn: CosSet::new(),
            painted: CosSet::new(),
            texts: CosSet::new(),
        };
        let mut saved = Vec::new();
        for item in &items {
            limits.check()?;
            match item {
                Item::Op { operands, operator } => match operator.as_slice() {
                    b"q" => saved.push(state),
                    b"Q" => state = saved.pop().unwrap_or(state),
                    operator => self.operator(operator, operands, &mut state, &mut scope)?,
                },
                Item::Image { dict, .. } => self.inline_image(dict, state, &mut scope)?,
            }
        }
        Ok(())
    }

    fn operator(
        &mut self,
        operator: &[u8],
        operands: &[Object],
        state: &mut State,
        scope: &mut Scope,
    ) -> Result<()> {
        let name = operands.last().and_then(Object::as_name);
        match (operator, name) {
            (b"g", _) => state.set_space(Side::Fill, scope.device(Process::Gray)),
            (b"rg", _) => state.set_space(Side::Fill, scope.device(Process::Rgb)),
            (b"k", _) => state.set_space(Side::Fill, scope.device(Process::Cmyk)),
            (b"G", _) => state.set_space(Side::Stroke, scope.device(Process::Gray)),
            (b"RG", _) => state.set_space(Side::Stroke, scope.device(Process::Rgb)),
            (b"K", _) => state.set_space(Side::Stroke, scope.device(Process::Cmyk)),
            (b"cs", Some(name)) => {
                let paint = self.named_space(name, scope)?;
                state.set_space(Side::Fill, paint);
            }
            (b"CS", Some(name)) => {
                let paint = self.named_space(name, scope)?;
                state.set_space(Side::Stroke, paint);
            }
            (b"scn", Some(name)) => {
                let paint = self.pattern(name, state.space(Side::Fill), scope)?;
                state.set_paint(Side::Fill, paint);
            }
            (b"SCN", Some(name)) => {
                let paint = self.pattern(name, state.space(Side::Stroke), scope)?;
                state.set_paint(Side::Stroke, paint);
            }
            (b"f" | b"F" | b"f*", _) => self.paint(state.fill, scope),
            (b"S" | b"s", _) => self.paint(state.stroke, scope),
            (b"B" | b"B*" | b"b" | b"b*", _) => {
                self.paint(state.fill, scope);
                self.paint(state.stroke, scope);
            }
            (b"sh", Some(name)) => {
                if scope.drawn.insert((name.clone(), *state)) {
                    let shading = self.resource(scope, b"Shading", name)?;
                    let violations = self.shading(shading.as_ref(), &scope.spaces)?;
                    self.report_all(&violations);
                }
            }
            (b"gs", Some(name)) => {
                if let Some(font) = self.graphics_state(name, scope)? {
                    state.font = font;
                }
            }
            (b"Do", Some(name)) => {
                if scope.drawn.insert((name.clone(), *state)) {
                    self.xobject(name, *state, scope)?;
                }
            }
            (b"Tf", _) => {
                if let Some(name) = operands.first().and_then(Object::as_name) {
                    state.font = self.named_font(name, scope)?;
                }
            }
            (b"Tr", _) => {
                let mode = operands.last().and_then(Object::as_int);
                state.text_mode = mode.filter(|mode| (0..=7).contains(mode)).unwrap_or(0);
            }
            (b"Tj" | b"TJ" | b"'" | b"\"", _) => {
                if operands.last().is_some_and(has_glyphs) && scope.texts.insert(*state) {
                    self.text(*state, scope)?;
                }
            }
            (b"PS", _) => {
                let message = cold!("the content has the operator PS");
                self.report(PdfXRuleId::PostScript, None, message);
            }
            _ => {}
        }
        Ok(())
    }

    fn resource(&self, scope: &Scope, kind: &[u8], name: &Name) -> Result<Option<Object>> {
        let entries = dict_of(self.check.doc, &scope.resources.dict, kind)?;
        Ok(entries.and_then(|entries| entries.get(name.as_bytes()).cloned()))
    }

    fn paint(&mut self, number: usize, scope: &mut Scope) {
        if number == 0 || !scope.painted.insert(number) {
            return;
        }
        let paint = self.paints.get(number);
        self.report_all(&paint.violations);
        if let Some(tile) = paint.tile {
            self.jobs.push(Job {
                object: tile.pattern,
                state: State::painting(tile.paint),
                fallback: Rc::clone(&scope.resources),
            });
        }
    }

    fn named_space(&mut self, name: &Name, scope: &mut Scope) -> Result<usize> {
        if let Some(&paint) = scope.named_spaces.get(name) {
            return Ok(paint);
        }
        let device = Process::of_space(name.as_bytes()).is_some() || name.as_bytes() == b"Pattern";
        let space = match scope.spaces.get(name.as_bytes()) {
            Some(space) if !device => space.clone(),
            _ => Object::Name(name.clone()),
        };
        let violations = self.colors.check(&space, &scope.spaces)?;
        let paint = self.paints.number(Paint {
            violations,
            tile: None,
        });
        scope.named_spaces.insert(name.clone(), paint);
        Ok(paint)
    }

    fn pattern(&mut self, name: &Name, space: usize, scope: &mut Scope) -> Result<usize> {
        let key = (name.clone(), space);
        if let Some(&paint) = scope.patterns.get(&key) {
            return Ok(paint);
        }
        let doc = self.check.doc;
        let mut violations = self.paints.get(space).violations.clone();
        let mut tile = None;
        match follow(doc, self.resource(scope, b"Pattern", name)?.as_ref())? {
            Some((Some(object), Indirect::Stream(pattern))) => {
                let is_uncolored = pattern.dict.get_int(b"PaintType") == Some(2);
                tile = Some(Tile {
                    pattern: object,
                    paint: if is_uncolored {
                        space
                    } else {
                        scope.device(Process::Gray)
                    },
                });
            }
            Some((_, Indirect::Object(Object::Dict(pattern)))) => {
                violations.extend(self.shading(pattern.get(b"Shading"), &scope.spaces)?);
                if let Some(state) = dict_of(doc, &pattern, b"ExtGState")? {
                    self.state_rules(&state, pattern.get_ref(b"ExtGState"), &scope.resources)?;
                }
            }
            _ => {}
        }
        let paint = self.paints.number(Paint { violations, tile });
        scope.patterns.insert(key, paint);
        Ok(paint)
    }

    fn shading(&mut self, shading: Option<&Object>, spaces: &Dict) -> Result<Vec<Violation>> {
        let found = follow(self.check.doc, shading)?;
        match found
            .as_ref()
            .and_then(|(_, shading)| shading.dict())
            .and_then(|dict| dict.get(b"ColorSpace"))
        {
            Some(space) => self.colors.check(space, spaces),
            None => Ok(Vec::new()),
        }
    }

    fn named_font(&mut self, name: &Name, scope: &mut Scope) -> Result<usize> {
        if let Some(&font) = scope.fonts.get(name) {
            return Ok(font);
        }
        let value = self.resource(scope, b"Font", name)?;
        let font = self.font(value.as_ref(), b"Font", name, scope)?;
        scope.fonts.insert(name.clone(), font);
        Ok(font)
    }

    fn font(
        &mut self,
        value: Option<&Object>,
        kind: &'static [u8],
        name: &Name,
        scope: &Scope,
    ) -> Result<usize> {
        let key = match value.and_then(Object::as_reference) {
            Some(object) => FontKey::Object(object),
            None => FontKey::Direct(scope.resources.owner, kind, name.clone()),
        };
        if let Some(&font) = self.fonts.numbers.get(&key) {
            return Ok(font);
        }
        let font = Font::read(self.check, value)?;
        Ok(self.fonts.insert(key, Rc::new(font)))
    }

    fn text(&mut self, state: State, scope: &mut Scope) -> Result<()> {
        if state.text_mode == INVISIBLE_TEXT && !self.check.profile.is_opaque() {
            return Ok(());
        }
        let font = self.fonts.get(state.font);
        self.report_all(&font.violations);
        if let Some(type3) = &font.type3 {
            let fallback = match &type3.resources {
                Some(dict) => Rc::new(Resources {
                    owner: Owner::Type3(state.font),
                    dict: dict.clone(),
                }),
                None => Rc::clone(&scope.resources),
            };
            self.jobs.put_all(type3.glyphs.iter().map(|&object| Job {
                object,
                state,
                fallback: Rc::clone(&fallback),
            }));
        }
        match state.text_mode {
            0 | 4 => self.paint(state.fill, scope),
            1 | 5 => self.paint(state.stroke, scope),
            2 | 6 => {
                self.paint(state.fill, scope);
                self.paint(state.stroke, scope);
            }
            _ => {}
        }
        Ok(())
    }

    fn graphics_state(&mut self, name: &Name, scope: &mut Scope) -> Result<Option<usize>> {
        if let Some(&font) = scope.graphics_states.get(name) {
            return Ok(font);
        }
        let doc = self.check.doc;
        let value = self.resource(scope, b"ExtGState", name)?;
        let mut font = None;
        if let Some((object, Indirect::Object(Object::Dict(state)))) = follow(doc, value.as_ref())?
        {
            self.state_rules(&state, object, &scope.resources)?;
            if let Some(value) = list_of(doc, &state, b"Font")?.first() {
                font = Some(self.font(Some(value), b"ExtGState", name, scope)?);
            }
        }
        scope.graphics_states.insert(name.clone(), font);
        Ok(font)
    }

    fn state_rules(
        &mut self,
        state: &Dict,
        object: Option<ObjRef>,
        resources: &Rc<Resources>,
    ) -> Result<()> {
        let doc = self.check.doc;
        let mask = value_of(doc, state, b"SMask")?;
        if self.check.profile.is_opaque() {
            for key in [b"CA".as_slice(), b"ca"] {
                let alpha = value_of(doc, state, key)?.and_then(|alpha| alpha.as_number());
                if alpha.is_some_and(|alpha| alpha != 1.0) {
                    let message = say!("the graphics state sets {} below 1", show(key));
                    self.report(PdfXRuleId::Transparency, object, message);
                }
            }
            if matches!(mask, Some(Object::Dict(_))) {
                let message = cold!("the graphics state sets a soft mask");
                self.report(PdfXRuleId::Transparency, object, message);
            }
            let modes = match value_of(doc, state, b"BM")? {
                Some(Object::Array(modes)) => modes,
                Some(mode) => one(mode),
                None => Vec::new(),
            };
            for mode in modes.iter().filter_map(Object::as_name) {
                if !matches!(mode.as_bytes(), b"Normal" | b"Compatible") {
                    let message = say!("the blend mode is {}", show(mode.as_bytes()));
                    self.report(PdfXRuleId::Transparency, object, message);
                }
            }
        } else if let Some(Object::Dict(mask)) = mask
            && let Some(form) = mask.get_ref(b"G")
        {
            self.start_form(form, resources)?;
        }
        // `/TR2` has priority over `/TR` (ISO 32000-1, Table 58).
        let key = if state.get(b"TR2").is_some() {
            b"TR2".as_slice()
        } else {
            b"TR"
        };
        let is_function = match follow(doc, state.get(key))? {
            Some((_, Indirect::Object(Object::Name(name)))) => {
                !matches!(name.as_bytes(), b"Identity" | b"Default")
            }
            found => found.is_some(),
        };
        if is_function {
            let message = say!(
                "the graphics state sets a transfer function in {}",
                show(key)
            );
            self.report(PdfXRuleId::TransferFunction, object, message);
        }
        if state.get(b"HTP").is_some() {
            let message = cold!("the graphics state sets a halftone phase");
            self.report(PdfXRuleId::Halftone, object, message);
        }
        if let Some((_, halftone)) = follow(doc, state.get(b"HT"))? {
            self.halftone(&halftone, object)?;
        }
        Ok(())
    }

    fn halftone(&mut self, halftone: &Indirect, object: Option<ObjRef>) -> Result<()> {
        let doc = self.check.doc;
        let Some(dict) = halftone.dict() else {
            return Ok(());
        };
        let mut screens = one(dict.clone());
        if dict.get_int(b"HalftoneType") == Some(5) {
            for (key, value) in dict.iter() {
                if key.as_bytes() != b"HalftoneType"
                    && let Some((_, found)) = follow(doc, Some(value))?
                {
                    screens.put_all(found.dict().cloned());
                }
            }
        }
        for screen in &screens {
            if screen.get(b"HalftoneName").is_some() {
                let message = cold!("a halftone has a /HalftoneName");
                self.report(PdfXRuleId::Halftone, object, message);
            }
            if let Some(kind @ (6 | 10 | 16)) = screen.get_int(b"HalftoneType") {
                let message = say!("the halftone type {} is a threshold array", kind);
                self.report(PdfXRuleId::Halftone, object, message);
            }
        }
        Ok(())
    }

    #[inline(never)]
    fn xobject(&mut self, name: &Name, state: State, scope: &mut Scope) -> Result<()> {
        let value = self.resource(scope, b"XObject", name)?;
        let Some((Some(object), Indirect::Stream(found))) = follow(self.check.doc, value.as_ref())?
        else {
            let message = say!("the XObject {} is missing", show(name.as_bytes()));
            self.report(PdfXRuleId::Unreadable, None, message);
            return Ok(());
        };
        if found.dict.has_name(b"Subtype", b"Image") {
            let space = found.dict.get(b"ColorSpace").cloned();
            return self.image(&found.dict, space, Some(object), state, scope);
        }
        if found.dict.has_name(b"Subtype", b"Form") {
            self.jobs.push(Job {
                object,
                state,
                fallback: Rc::clone(&scope.resources),
            });
        }
        Ok(())
    }

    fn inline_image(&mut self, dict: &Dict, state: State, scope: &mut Scope) -> Result<()> {
        let entry = |short: &[u8], long: &[u8]| dict.get(short).or_else(|| dict.get(long));
        let filters = match entry(b"F", b"Filter") {
            Some(Object::Array(items)) => items.as_slice(),
            Some(filter) => std::slice::from_ref(filter),
            None => &[],
        };
        for filter in filters.iter().filter_map(Object::as_name) {
            let place = Place::page(self.page, None);
            sweep::filter(self.check, filter.as_bytes(), place);
        }
        let space = match entry(b"CS", b"ColorSpace") {
            Some(Object::Name(name)) if Process::of_space(name.as_bytes()).is_none() => {
                scope.spaces.get(name.as_bytes()).cloned()
            }
            space => space.cloned(),
        };
        let mut long = dict.clone();
        if let Some(mask) = entry(b"IM", b"ImageMask") {
            long.set("ImageMask", mask.clone());
        }
        self.image(&long, space, None, state, scope)
    }

    fn image(
        &mut self,
        dict: &Dict,
        space: Option<Object>,
        object: Option<ObjRef>,
        state: State,
        scope: &mut Scope,
    ) -> Result<()> {
        let doc = self.check.doc;
        if value_of(doc, dict, b"ImageMask")? == Some(Object::Bool(true)) {
            self.paint(state.fill, scope);
            return Ok(());
        }
        if self.check.profile.is_opaque() {
            let mask = follow(doc, dict.get(b"SMask"))?;
            let in_data = value_of(doc, dict, b"SMaskInData")?.and_then(|flag| flag.as_int());
            if matches!(mask, Some((_, Indirect::Stream(_)))) || in_data.unwrap_or(0) != 0 {
                let message = cold!("the image has a soft mask");
                self.report(PdfXRuleId::Transparency, object, message);
            }
        }
        if let Some(space) = space {
            let violations = self.colors.check(&space, &scope.spaces)?;
            for violation in violations {
                let object = violation.object.or(object);
                self.report(violation.rule, object, violation.message);
            }
        }
        Ok(())
    }
}

fn has_glyphs(shown: &Object) -> bool {
    match shown {
        Object::String(text) => !text.bytes.is_empty(),
        Object::Array(items) => items
            .iter()
            .filter_map(Object::as_string)
            .any(|text| !text.bytes.is_empty()),
        _ => false,
    }
}
