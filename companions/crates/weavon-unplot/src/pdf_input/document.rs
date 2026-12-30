use super::{
    BudgetExceeded, Figure, InvalidPdf, Matrix, Result, State, UnsupportedPdf,
    font::Encoding,
    interpret,
    objects::{File, Object, Value},
};
use crate::{Rect, geometry::MAX_DEPTH};
use std::{collections::BTreeMap, rc::Rc};

pub(super) const LIMIT: usize = 16 * 1024 * 1024;

pub(super) struct Form {
    pub resources: usize,
    pub data: Rc<[u8]>,
    pub state: State,
}

#[derive(Default)]
pub(super) struct Reader<'a> {
    objects: BTreeMap<usize, Object<'a>>,
    cache: BTreeMap<usize, Rc<[u8]>>,
    fonts: BTreeMap<usize, Encoding>,
    remaining: usize,
    pub count: usize,
}
impl<'a> Reader<'a> {
    fn new(file: File<'a>) -> Self {
        Self {
            objects: file.objects,
            remaining: file.remaining,
            ..Self::default()
        }
    }
    fn object(&self, id: usize) -> Result<&Value> {
        Ok(&self.objects.get(&id).ok_or(InvalidPdf)?.value)
    }
    fn resolve<'b>(&'b self, v: &'b Value) -> Result<&'b Value> {
        if let Value::Ref(id) = v {
            self.object(*id)
        } else {
            Ok(v)
        }
    }
    fn inherited(&self, mut id: usize, key: &str) -> Result<Option<&Value>> {
        for _ in 0..MAX_DEPTH {
            let obj = self.object(id)?;
            if let Some(value) = obj.get(key) {
                return self.resolve(value).map(Some);
            }
            let Some(parent) = obj.get("/Parent") else {
                return Ok(None);
            };
            id = parent.reference()?;
        }
        Err(BudgetExceeded)
    }
    fn resource(&self, parent: usize, kind: &str, name: &str) -> Result<Option<&Value>> {
        let Some(resources) = self.inherited(parent, "/Resources")? else {
            return Ok(None);
        };
        let Some(group) = resources.get(kind) else {
            return Ok(None);
        };
        let group = self.resolve(group)?;
        Ok(Some(group.get(name).ok_or(UnsupportedPdf)?))
    }
    pub fn font(&mut self, parent: usize, name: &str) -> Result<Encoding> {
        let Some(font) = self.resource(parent, "/Font", name)? else {
            return Ok(Encoding::Direct);
        };
        let font = self.resolve(font).map_err(|_| UnsupportedPdf)?;
        let encoding = font
            .get("/Encoding")
            .map(|v| self.resolve(v))
            .transpose()?
            .and_then(Value::name);
        match font.get("/Subtype").and_then(Value::name) {
            Some("/Type0") if encoding == Some("/Identity-H") => {
                let id = font.get("/ToUnicode").ok_or(UnsupportedPdf)?.reference()?;
                if let Some(map) = self.fonts.get(&id) {
                    return Ok(map.clone());
                }
                let object = self.objects.get(&id).ok_or(UnsupportedPdf)?;
                if object.value.get("/UseCMap").is_some() {
                    return Err(UnsupportedPdf);
                }
                let data = object.stream(self.remaining)?;
                self.remaining -= data.len();
                let map = Encoding::cmap(&data).map_err(|reason| match reason {
                    BudgetExceeded => BudgetExceeded,
                    _ => UnsupportedPdf,
                })?;
                self.fonts.insert(id, map.clone());
                Ok(map)
            }
            Some("/Type1" | "/TrueType")
                if font.get("/ToUnicode").is_none() && font.get("/Differences").is_none() =>
            {
                match encoding {
                    Some("/WinAnsiEncoding") => Ok(Encoding::WinAnsi),
                    None if font.get("/Encoding").is_none() => Ok(Encoding::Direct),
                    _ => Err(UnsupportedPdf),
                }
            }
            _ => Err(UnsupportedPdf),
        }
    }
    pub fn graphics(&self, parent: usize, name: &str, state: &mut State) -> Result<()> {
        let resource = self
            .resource(parent, "/ExtGState", name)?
            .ok_or(UnsupportedPdf)?;
        let Value::Dict(fields) = self.resolve(resource)? else {
            return Err(UnsupportedPdf);
        };
        for (k, v) in fields {
            match k.as_str() {
                "/Type" if v.name() == Some("/ExtGState") => {}
                "/BM" if v.name() == Some("/Normal") => {}
                "/SMask" if v.name() == Some("/None") => {}
                "/ca" | "/CA" => {
                    let alpha = v.number()?;
                    if !(0.0..=1.).contains(&alpha) {
                        return Err(InvalidPdf);
                    }
                    if k == "/CA" {
                        state.stroke_visible = alpha > 0.
                    } else {
                        state.fill_visible = alpha > 0.
                    }
                }
                _ => return Err(UnsupportedPdf),
            }
        }
        Ok(())
    }
    fn read(&mut self, id: usize) -> Result<Rc<[u8]>> {
        let bytes = if let Some(data) = self.cache.get(&id) {
            data.clone()
        } else {
            let data: Rc<[u8]> = self
                .objects
                .get(&id)
                .ok_or(InvalidPdf)?
                .stream(self.remaining)?
                .into();
            self.cache.insert(id, data.clone());
            data
        };
        self.remaining = self
            .remaining
            .checked_sub(bytes.len())
            .ok_or(BudgetExceeded)?;
        Ok(bytes)
    }
    fn run(mut self, id: usize, data: &[u8], state: State) -> Result<Figure> {
        let mut fig = Figure::default();
        interpret(data, state, &mut fig, &mut self, Some(id), 0)?;
        fig.validate()?;
        Ok(fig)
    }
    fn form_state(&self, id: usize, placement: Option<&State>) -> Result<State> {
        let form = self.object(id)?;
        if form.get("/Subtype").and_then(Value::name) != Some("/Form") {
            return Err(UnsupportedPdf);
        }
        let mut state = placement.cloned().unwrap_or_default();
        if placement.is_some()
            && let Some(matrix) = form.get("/Matrix")
        {
            state.transform = state.transform.concat(self.resolve(matrix)?.numbers()?)?;
        }
        let [x, y, u, v] = self
            .resolve(form.get("/BBox").ok_or(UnsupportedPdf)?)?
            .numbers()?;
        let m = state.transform;
        if !(m.0[1] == 0. && m.0[2] == 0. || m.0[0] == 0. && m.0[3] == 0.) {
            return Err(UnsupportedPdf);
        }
        let bounds = Rect::from_points(m.point(x, y)?, m.point(u, v)?);
        if !bounds.valid() {
            return Err(InvalidPdf);
        }
        state.clip = Some(match state.clip {
            Some(old) => old.intersection(bounds).ok_or(UnsupportedPdf)?,
            None => bounds,
        });
        Ok(state)
    }
    pub fn child(&mut self, parent: usize, name: &str, state: &State) -> Result<Option<Form>> {
        let id = self
            .resource(parent, "/XObject", name)?
            .ok_or(UnsupportedPdf)?
            .reference()?;
        if self.object(id)?.get("/Subtype").and_then(Value::name) == Some("/Image") {
            return Ok(None);
        }
        let state = self.form_state(id, Some(state))?;
        let resources = if self.object(id)?.get("/Resources").is_none() {
            parent
        } else {
            id
        };
        Ok(Some(Form {
            resources,
            state,
            data: self.read(id)?,
        }))
    }
    fn angle(&self, id: usize) -> Result<f64> {
        Ok(self
            .inherited(id, "/Rotate")?
            .map(Value::number)
            .transpose()?
            .unwrap_or(0.)
            .rem_euclid(360.))
    }
    fn bounds(&self, id: usize) -> Result<[f64; 4]> {
        self.inherited(id, "/CropBox")?
            .or(self.inherited(id, "/MediaBox")?)
            .ok_or(UnsupportedPdf)?
            .numbers()
    }
    fn rotation(&self, id: usize) -> Result<Matrix> {
        let angle = self.angle(id)?;
        if angle == 0. {
            return Ok(Matrix::default());
        }
        let [x, y, u, v] = self.bounds(id)?;
        let matrix = match angle {
            90. => [0., -1., 1., 0., -y, u],
            180. => [-1., 0., 0., -1., u, v],
            270. => [0., 1., -1., 0., v, -x],
            _ => return Err(UnsupportedPdf),
        };
        Matrix::default().concat(matrix)
    }
    fn page_id(&self, root: Option<usize>) -> Result<usize> {
        if let Some(catalog) = root {
            let mut id = self
                .object(catalog)?
                .get("/Pages")
                .ok_or(InvalidPdf)?
                .reference()?;
            for _ in 0..MAX_DEPTH {
                let node = self.object(id)?;
                match node.get("/Type").and_then(Value::name) {
                    Some("/Page") => return Ok(id),
                    Some("/Pages") => {
                        let Value::Array(kids) =
                            self.resolve(node.get("/Kids").ok_or(InvalidPdf)?)?
                        else {
                            return Err(InvalidPdf);
                        };
                        let [kid] = kids.as_slice() else {
                            return Err(UnsupportedPdf);
                        };
                        id = kid.reference()?;
                    }
                    _ => return Err(InvalidPdf),
                }
            }
            return Err(BudgetExceeded);
        }
        let mut pages = self
            .objects
            .iter()
            .filter(|(_, o)| o.value.get("/Type").and_then(Value::name) == Some("/Page"));
        let (&id, _) = pages.next().ok_or(UnsupportedPdf)?;
        if pages.next().is_some() {
            return Err(UnsupportedPdf);
        }
        Ok(id)
    }
}

pub(super) fn form(bytes: &[u8], id: u32) -> Result<Figure> {
    let mut reader = Reader::new(File::load(bytes)?);
    let id = id as usize;
    let state = reader.form_state(id, None)?;
    let data = reader.read(id)?;
    reader.run(id, &data, state)
}
pub(super) fn page(bytes: &[u8], size: Option<&mut (f64, f64)>) -> Result<Figure> {
    let file = File::load(bytes)?;
    let root = file.root;
    let mut reader = Reader::new(file);
    let id = reader.page_id(root)?;
    if let Some(size) = size {
        let [x, y, u, v] = reader.bounds(id)?;
        let (width, height) = (u - x, v - y);
        if width <= 0. || height <= 0. {
            return Err(InvalidPdf);
        }
        *size = if reader.angle(id)?.rem_euclid(180.) == 0. {
            (width, height)
        } else {
            (height, width)
        };
    }
    let state = State {
        transform: reader.rotation(id)?,
        ..State::default()
    };
    let streams = match reader.object(id)?.get("/Contents").ok_or(InvalidPdf)? {
        Value::Array(a) => a.iter().map(Value::reference).collect::<Result<Vec<_>>>()?,
        value => vec![value.reference()?],
    };
    if streams.is_empty() {
        return Err(InvalidPdf);
    }
    if streams.len() > 512 {
        return Err(BudgetExceeded);
    }
    let mut data = Vec::new();
    for stream in streams {
        reader.remaining = reader.remaining.checked_sub(1).ok_or(BudgetExceeded)?;
        data.extend_from_slice(&reader.read(stream)?);
        data.push(b'\n');
    }
    reader.run(id, &data, state)
}
