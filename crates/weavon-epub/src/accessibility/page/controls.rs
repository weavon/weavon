use std::collections::HashSet;

use weavon_archive::xml::XmlElement;

use super::{Open, Rule, Walk, filled, quoted};

#[derive(Default)]
pub(super) struct Controls<'a> {
    without_label: Vec<&'a XmlElement>,
    ids_with_label: HashSet<&'a str>,
    media: Vec<&'a XmlElement>,
    links: usize,
    open_figures: usize,
}

pub(super) struct Start {
    without_label: usize,
    media: usize,
    links: usize,
}

impl Controls<'_> {
    pub(super) fn start(&mut self, element: &XmlElement, hidden: bool) -> Start {
        let start = Start {
            without_label: self.without_label.len(),
            media: self.media.len(),
            links: self.links,
        };
        if !hidden {
            let name = element.name.local.as_str();
            let is_link = name == "a" && element.attr_unqualified("href").is_some();
            self.links += usize::from(is_link);
            self.open_figures += usize::from(name == "figure");
        }
        start
    }
}

pub(super) fn has_type(input: &XmlElement, kind: &str) -> bool {
    input
        .attr_unqualified("type")
        .is_some_and(|other| other.eq_ignore_ascii_case(kind))
}

fn has_captions(media: &XmlElement) -> bool {
    media.children_local("track").any(|track| {
        let kind = track.attr_unqualified("kind").unwrap_or("subtitles");
        let is_text = ["captions", "subtitles"]
            .iter()
            .any(|text| kind.eq_ignore_ascii_case(text));
        is_text && filled(track, "src").is_some()
    })
}

impl<'a> Walk<'a> {
    pub(super) fn control(&mut self, open: &Open<'a>, name: &str) {
        let element = open.element;
        let start = &open.controls;
        match name {
            // `Walk::image` puts the name of an image button in the text.
            "input" if has_type(element, "image") => {}
            "input" | "select" | "textarea" => {
                // The words in a control are its value and not its label.
                self.text.truncate(open.text_start);
                let needs_no_label = name == "input"
                    && ["hidden", "submit", "reset", "button"]
                        .iter()
                        .any(|kind| has_type(element, kind));
                if !needs_no_label
                    && self.label(element).is_none()
                    && filled(element, "title").is_none()
                {
                    self.controls.without_label.push(element);
                }
            }
            "label" => {
                let has_text =
                    !self.since(open.text_start).is_empty() || self.label(element).is_some();
                if has_text {
                    self.controls.without_label.truncate(start.without_label);
                    self.controls.ids_with_label.extend(filled(element, "for"));
                }
            }
            "audio" | "video" => {
                let is_silent = name == "video"
                    && element.attr_unqualified("muted").is_some()
                    && element.attr_unqualified("controls").is_none();
                let has_link = self.controls.links > start.links;
                if !is_silent
                    && !has_link
                    && !has_captions(element)
                    && !self.has_description(element)
                {
                    self.controls.media.push(element);
                }
            }
            "figure" => {
                self.controls.open_figures -= 1;
                self.end_of_media_group(start);
            }
            "dd" | "div" | "li" | "p" | "td" => self.end_of_media_group(start),
            _ => {}
        }
    }

    fn has_description(&self, element: &XmlElement) -> bool {
        ["aria-describedby", "aria-details"]
            .into_iter()
            .filter_map(|name| element.attr_unqualified(name))
            .flat_map(str::split_whitespace)
            .filter_map(|id| self.labels.get(id))
            .any(|text| !text.trim().is_empty())
    }

    /// A link next to the media can be the link to its transcript. A `figure`
    /// is one group, with each element in it.
    fn end_of_media_group(&mut self, start: &Start) {
        if self.controls.open_figures > 0 {
            return;
        }
        if self.controls.links > start.links {
            self.controls.media.truncate(start.media);
        }
        self.report_media(start.media);
    }

    fn report_media(&mut self, first: usize) {
        for media in self.controls.media.split_off(first) {
            let source = quoted(filled(media, "src").unwrap_or_default());
            if media.name.local.as_str() == "video" {
                self.add(Rule::VideoCaptions, || {
                    weavon_data::concat3(
                        "The video ",
                        &source,
                        " has no captions and no link to a transcript.",
                    )
                });
            } else {
                self.add(Rule::AudioTranscript, || {
                    weavon_data::concat3("The audio ", &source, " has no link to a transcript.")
                });
            }
        }
    }

    pub(super) fn report_controls(&mut self) {
        self.report_media(0);
        for control in std::mem::take(&mut self.controls.without_label) {
            let id = filled(control, "id");
            if id.is_some_and(|id| self.controls.ids_with_label.contains(id)) {
                continue;
            }
            self.add(Rule::FormLabel, || {
                weavon_data::concat_slices(&[
                    "The `",
                    control.name.local.as_str(),
                    "` ",
                    &quoted(id.or_else(|| filled(control, "name")).unwrap_or_default()),
                    " has no label.",
                ])
            });
        }
    }
}
