//! Mermaid `gitGraph` diagrams.

use super::chart::{Chart, Statements, plain_text, series_color, text_size, wrap};
use super::graph::Direction;
use super::svg::{Anchor, Paint, Stroke, Svg, TextPaint, bold_text_width};

const LANE_GAP: f64 = 64.0;
const DOT: f64 = 9.0;
const FONT: f64 = 11.0;
const LABEL_WIDTH: f64 = 120.0;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Normal,
    Reverse,
    Highlight,
    Merge,
    CherryPick,
}

struct Commit {
    id: String,
    /// Whether the source gives the identifier.
    named: bool,
    tags: Vec<String>,
    kind: Kind,
    branch: usize,
    /// The commit before this one on its branch, or the start of the branch.
    parent: Option<usize>,
    /// The last commit of a merged branch, or the source of a cherry-pick.
    second: Option<usize>,
}

struct Branch {
    name: String,
    order: Option<f64>,
    head: Option<usize>,
}

struct History {
    branches: Vec<Branch>,
    commits: Vec<Commit>,
}

/// The settings `id: "x"`, `tag: "x"`, `type: X`, `order: 1` of a command.
#[derive(Default)]
struct Settings {
    id: Option<String>,
    tags: Vec<String>,
    kind: Option<Kind>,
    order: Option<f64>,
}

pub(super) fn render_git_graph(chart: &Chart<'_>) -> crate::StrResult<String> {
    let statements = chart.statements()?;
    let word = statements.head.trim_end_matches(':').trim();
    let direction = if word.is_empty() {
        Direction::LeftRight
    } else {
        Direction::parse(word)
            .ok_or_else(|| weavon_ast::join_text!("unknown gitGraph direction '", word, "'"))?
    };
    let history = parse(chart, &statements)?;
    draw(chart, &statements, &history, direction)
}

fn parse(chart: &Chart<'_>, statements: &Statements<'_>) -> crate::StrResult<History> {
    let main = chart
        .source
        .config
        .text("gitGraph.mainBranchName")
        .unwrap_or("main");
    let mut history = History {
        branches: vec![Branch {
            name: main.to_owned(),
            order: chart
                .source
                .config
                .text("gitGraph.mainBranchOrder")
                .and_then(super::chart::number),
            head: None,
        }],
        commits: Vec::new(),
    };
    let mut current = 0;
    for &(line, text) in &statements.lines {
        chart.budget.step()?;
        let (command, rest) = text.split_once(char::is_whitespace).unwrap_or((text, ""));
        let result = (|| {
            weavon_ast::match_name! { command,
                "commit" => {
                    let settings = settings(rest, line)?;
                    let kind = settings.kind.unwrap_or(Kind::Normal);
                    history.commit(chart, settings, kind, current, None)
                },
                "branch" => {
                    let (name, rest) = branch_name(rest);
                    if history.branch(name).is_some() {
                        return Err(weavon_ast::join_text!("the branch '", name, "' exists").into());
                    }
                    if history.branches.len() >= chart.limits.max_nodes {
                        return Err("the diagram has too many branches (the node limit)".into());
                    }
                    let branch = Branch {
                        name: plain_text(name, line)?,
                        order: settings(rest, line)?.order,
                        head: history.branches[current].head,
                    };
                    current = history.branches.len();
                    history.branches.push(branch);
                    Ok(())
                },
                "checkout" | "switch" => {
                    current = history.known_branch(branch_name(rest).0)?;
                    Ok(())
                },
                "merge" => {
                    let (name, rest) = branch_name(rest);
                    let other = history.known_branch(name)?;
                    let head = history.branches[other].head;
                    if other == current || head.is_none() {
                        return Err(weavon_ast::join_text!(
                            "the branch '", name, "' cannot be merged here"
                        ).into());
                    }
                    let mut settings = settings(rest, line)?;
                    let kind = settings.kind.take().unwrap_or(Kind::Merge);
                    history.commit(chart, settings, kind, current, head)
                },
                "cherry-pick" => {
                    let mut settings = settings(rest, line)?;
                    let id = settings.id.take().unwrap_or_default();
                    let source = history
                        .commits
                        .iter()
                        .position(|commit| commit.named && commit.id == id)
                        .ok_or_else(|| weavon_ast::join_text!("there is no commit '", &id, "'"))?;
                    if settings.tags.is_empty() {
                        settings.tags.push(weavon_ast::join_text!("cherry-pick:", &id));
                    }
                    history.commit(chart, settings, Kind::CherryPick, current, Some(source))
                },
                _ => Err(weavon_ast::join_text!(
                    "the gitGraph command '", command, "' is not supported"
                ).into()),
            }
        })();
        result.map_err(|error: crate::StrErr| error.at_line(line))?;
    }
    if history.commits.is_empty() {
        return Err("the gitGraph has no commit".into());
    }
    Ok(history)
}

impl History {
    fn branch(&self, name: &str) -> Option<usize> {
        let name = name.trim_matches('"');
        self.branches.iter().position(|branch| branch.name == name)
    }

    fn known_branch(&self, name: &str) -> crate::StrResult<usize> {
        self.branch(name)
            .ok_or_else(|| weavon_ast::join_text!("there is no branch '", name, "'").into())
    }

    fn commit(
        &mut self,
        chart: &Chart<'_>,
        settings: Settings,
        kind: Kind,
        branch: usize,
        second: Option<usize>,
    ) -> crate::StrResult<()> {
        if self.commits.len() >= chart.limits.max_edges {
            return Err("the diagram has too many commits (the edge limit)".into());
        }
        let index = self.commits.len();
        self.commits.push(Commit {
            named: settings.id.is_some(),
            id: settings.id.unwrap_or_default(),
            tags: settings.tags,
            kind,
            branch,
            parent: self.branches[branch].head,
            second,
        });
        self.branches[branch].head = Some(index);
        Ok(())
    }

    /// The lane of each branch. A branch with an `order` goes after the
    /// branches without one, as in Mermaid, and the main branch is first.
    fn lanes(&self) -> Vec<usize> {
        let mut order: Vec<usize> = (0..self.branches.len()).collect();
        let key = |index: usize| self.branches[index].order;
        weavon_ast::SortCold::sort_cold_by(order.as_mut_slice(), |&a, &b| {
            let (first, second) = (key(a), key(b));
            let orders = first.unwrap_or(0.0).total_cmp(&second.unwrap_or(0.0));
            let marks = first.is_some().cmp(&second.is_some());
            marks.then(orders).then(a.cmp(&b))
        });
        let mut lanes = vec![0; order.len()];
        for (lane, branch) in order.into_iter().enumerate() {
            lanes[branch] = lane;
        }
        lanes
    }
}

/// Splits the name of a branch from the settings after it.
fn branch_name(rest: &str) -> (&str, &str) {
    let rest = rest.trim();
    if let Some((name, after)) = rest.strip_prefix('"').and_then(|rest| rest.split_once('"')) {
        return (name, after);
    }
    rest.split_once(char::is_whitespace).unwrap_or((rest, ""))
}

/// Reads settings such as `id: "x" tag: "y" type: REVERSE`.
fn settings(mut rest: &str, line: usize) -> crate::StrResult<Settings> {
    let mut out = Settings::default();
    loop {
        rest = rest.trim_start_matches([' ', '\t', ',']);
        if rest.is_empty() {
            return Ok(out);
        }
        // A text without a name is the message of the commit.
        let (name, after) = if rest.starts_with('"') {
            ("id", rest)
        } else {
            rest.split_once(':')
                .ok_or("a setting has no ':' after its name")?
        };
        let after = after.trim_start();
        let (value, next) = match after.strip_prefix('"') {
            Some(quoted) => quoted
                .split_once('"')
                .ok_or("a setting has no closing quote")?,
            None => after.split_once(char::is_whitespace).unwrap_or((after, "")),
        };
        rest = next;
        weavon_ast::match_name! { name.trim(),
            "id" | "msg" => {
                if !value.is_empty() {
                    out.id = Some(plain_text(value, line)?);
                }
            },
            "tag" => out.tags.push(plain_text(value, line)?),
            "type" => out.kind = weavon_ast::match_name! { value,
                "REVERSE" => Some(Kind::Reverse),
                "HIGHLIGHT" => Some(Kind::Highlight),
                _ => None,
            },
            "order" => out.order = super::chart::number(value),
            "parent" => {},
            _ => return Err("a setting is not 'id', 'tag', 'type' or 'order'".into()),
        }
    }
}

struct Frame {
    horizontal: bool,
    /// The place of each commit along the lanes.
    along: Vec<f64>,
    /// The place of each branch across the lanes.
    across: Vec<f64>,
}

impl Frame {
    fn point(&self, along: f64, branch: usize) -> (f64, f64) {
        self.place(along, self.across[branch])
    }

    fn place(&self, along: f64, across: f64) -> (f64, f64) {
        if self.horizontal {
            (along, across)
        } else {
            (across, along)
        }
    }

    /// The middle between the lane of `branch` and the next lane in the
    /// direction of `other`.
    fn beside(&self, branch: usize, other: usize) -> f64 {
        let (at, end) = (self.across[branch], self.across[other]);
        let next = self
            .across
            .iter()
            .copied()
            .filter(|&lane| (lane - at) * (end - at) > 0.0)
            .min_by(|a, b| (a - at).abs().total_cmp(&(b - at).abs()));
        f64::midpoint(at, next.unwrap_or(end))
    }
}

fn draw(
    chart: &Chart<'_>,
    statements: &Statements<'_>,
    history: &History,
    direction: Direction,
) -> crate::StrResult<String> {
    let theme = &chart.theme;
    let config = &chart.source.config;
    let horizontal = direction.horizontal();
    let show_labels = config.boolean("gitGraph.showCommitLabel") != Some(false);
    let show_branches = config.boolean("gitGraph.showBranches") != Some(false);
    let labels: Vec<Vec<String>> = history
        .commits
        .iter()
        .map(|commit| {
            if show_labels && commit.named {
                wrap(&commit.id, LABEL_WIDTH, FONT)
            } else {
                Vec::new()
            }
        })
        .collect();
    let lanes = history.lanes();
    let text_width = |index: usize| {
        let tags = history.commits[index].tags.iter();
        tags.map(|tag| text_size(std::slice::from_ref(tag), FONT).0 + 20.0)
            .fold(text_size(&labels[index], FONT).0, f64::max)
    };
    let mut along = Vec::with_capacity(history.commits.len());
    let mut place = 0.0;
    let mut half_before = 0.0;
    for (index, label) in labels.iter().enumerate() {
        chart.budget.step()?;
        let tags = history.commits[index].tags.len() as f64;
        let half = if horizontal {
            text_width(index) / 2.0
        } else {
            (text_size(label, FONT).1 + tags * 20.0) / 2.0
        };
        let step: f64 = half_before + half + 12.0;
        place += if index == 0 { 0.0 } else { step.max(48.0) };
        half_before = half;
        along.push(place);
    }
    let widest = (0..labels.len()).map(text_width).fold(0.0, f64::max);
    let names = history
        .branches
        .iter()
        .map(|branch| bold_text_width(&branch.name) * 12.0 / 14.0 + 16.0)
        .fold(0.0, f64::max);
    let tallest = labels.iter().map(Vec::len).max().unwrap_or(0) as f64;
    let tags = history.commits.iter().map(|commit| commit.tags.len());
    let gap = if horizontal {
        LANE_GAP + (tallest - 1.0).max(0.0) * 14.0 + tags.max().unwrap_or(0) as f64 * 18.0
    } else {
        (widest + 48.0).max(names + 16.0)
    };
    let end = place + 28.0;
    if matches!(direction, Direction::BottomTop | Direction::RightLeft) {
        for place in &mut along {
            *place = -*place;
        }
    }
    let sign = if along.iter().any(|place| *place < 0.0) {
        -1.0
    } else {
        1.0
    };
    let frame = Frame {
        horizontal,
        along,
        across: lanes.iter().map(|&lane| lane as f64 * gap).collect(),
    };

    let mut svg = chart.svg();
    for (index, branch) in history.branches.iter().enumerate() {
        if !show_branches {
            break;
        }
        chart.budget.step()?;
        let from = frame.point(-28.0 * sign, index);
        let to = frame.point(end * sign, index);
        svg.line_styled(from, to, theme.grid_axis, true);
        draw_branch_name(
            &mut svg,
            branch,
            from,
            horizontal,
            sign,
            series_color(theme, lanes[index]),
        );
    }
    draw_edges(chart, history, &frame, &lanes, &mut svg)?;
    for (index, commit) in history.commits.iter().enumerate() {
        chart.budget.step()?;
        let at = frame.point(frame.along[index], commit.branch);
        let color = series_color(theme, lanes[commit.branch]);
        draw_dot(&mut svg, commit.kind, at, color);
        draw_texts(&mut svg, commit, &labels[index], at, horizontal);
    }
    statements.finish(svg, "Git graph")
}

fn draw_branch_name(
    svg: &mut Svg,
    branch: &Branch,
    (x, y): (f64, f64),
    horizontal: bool,
    sign: f64,
    color: &'static str,
) {
    let width = bold_text_width(&branch.name) * 12.0 / 14.0 + 16.0;
    let (x, y) = if horizontal {
        (x - sign * width / 2.0, y)
    } else {
        (x, y - sign * 11.0)
    };
    let paint = super::chart::NO_BORDER;
    svg.rect_painted(
        x - width / 2.0,
        y - 11.0,
        width,
        22.0,
        6.0,
        color,
        paint,
        false,
    );
    let ink = super::chart::ink_on(color);
    svg.text_styled(x, y, &branch.name, Anchor::Middle, 12.0, ink, true, false);
}

fn draw_edges(
    chart: &Chart<'_>,
    history: &History,
    frame: &Frame,
    lanes: &[usize],
    svg: &mut Svg,
) -> crate::StrResult<()> {
    for (index, commit) in history.commits.iter().enumerate() {
        chart.budget.step()?;
        let at = frame.along[index];
        let end = frame.point(at, commit.branch);
        for (from, second) in [(commit.parent, false), (commit.second, true)] {
            let Some(from) = from else {
                continue;
            };
            let source = &history.commits[from];
            let start = frame.point(frame.along[from], source.branch);
            let mut points = vec![start];
            let later = history.commits.get(from + 1..index).unwrap_or_default();
            if second && later.iter().any(|other| other.branch == source.branch) {
                // The lane of the source has other commits, so the line goes
                // beside the lane of the target.
                let side = frame.beside(commit.branch, source.branch);
                points.push(frame.place(frame.along[from], side));
                points.push(frame.place(at, side));
            } else if source.branch != commit.branch {
                points.push(if second {
                    frame.point(at, source.branch)
                } else {
                    frame.point(frame.along[from], commit.branch)
                });
            }
            points.push(end);
            let lane = lanes[if second { source.branch } else { commit.branch }];
            let paint = Paint {
                stroke: Some(series_color(&chart.theme, lane)),
                stroke_width: Some("3"),
                ..Paint::default()
            };
            let stroke = if commit.kind == Kind::CherryPick && second {
                Stroke::Dashed
            } else {
                Stroke::Solid
            };
            svg.polyline_rounded(&points, paint, stroke, None, None);
        }
    }
    Ok(())
}

fn draw_dot(svg: &mut Svg, kind: Kind, (x, y): (f64, f64), color: &'static str) {
    let background = svg.theme().background;
    let halo = Paint {
        stroke: Some(background),
        stroke_width: Some("2"),
        ..Paint::default()
    };
    if kind == Kind::Highlight {
        svg.rect_painted(
            x - DOT,
            y - DOT,
            DOT * 2.0,
            DOT * 2.0,
            2.0,
            color,
            halo,
            false,
        );
        svg.rect_painted(x - 4.0, y - 4.0, 8.0, 8.0, 1.0, background, halo, false);
        return;
    }
    svg.ellipse_painted(x, y, DOT, DOT, color, halo);
    match kind {
        Kind::Normal | Kind::Highlight => {}
        Kind::Merge => svg.circle(x, y, 4.5, background, background),
        Kind::Reverse => {
            for up in [-4.0, 4.0] {
                svg.line_styled((x - 4.0, y - up), (x + 4.0, y + up), background, false);
            }
        }
        Kind::CherryPick => {
            for side in [-3.0, 3.0] {
                svg.circle(x + side, y + 2.0, 2.2, background, background);
                svg.line_styled((x + side, y + 1.0), (x, y - 5.0), background, false);
            }
        }
    }
}

/// Draws the label of a commit and its tags. They cover the lines behind
/// them, so each text stays clear.
fn draw_texts(
    svg: &mut Svg,
    commit: &Commit,
    label: &[String],
    (x, y): (f64, f64),
    horizontal: bool,
) {
    let theme = svg.theme();
    let (width, height) = text_size(label, FONT);
    let side = DOT + 8.0;
    if !label.is_empty() {
        let (x, y) = if horizontal {
            (x, y + side + height / 2.0)
        } else {
            (x + side + width / 2.0, y)
        };
        let (left, top) = (x - width / 2.0 - 3.0, y - height / 2.0);
        let paint = super::chart::NO_BORDER;
        svg.rect_painted(
            left,
            top,
            width + 6.0,
            height,
            2.0,
            theme.background,
            paint,
            false,
        );
        let paint = TextPaint {
            font_size: Some(FONT),
            ..TextPaint::default()
        };
        svg.text_painted(x, y, label, Anchor::Middle, paint);
    }
    for (index, tag) in commit.tags.iter().enumerate() {
        let width = text_size(std::slice::from_ref(tag), FONT).0 + 12.0;
        let row = index as f64 * 19.0;
        let (x, y) = if horizontal {
            (x, y - side - 9.0 - row)
        } else {
            (x + side + width / 2.0, y - height / 2.0 - 10.0 - row)
        };
        svg.rect_styled(
            x - width / 2.0,
            y - 8.5,
            width,
            17.0,
            3.0,
            theme.note_fill,
            theme.note_stroke,
            false,
        );
        svg.text_styled(x, y, tag, Anchor::Middle, FONT, theme.ink, false, false);
    }
}
