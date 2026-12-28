use std::time::{Duration, Instant};

use super::*;

const FORM_LABEL: &str = "epub-a11y-form-label";
const VIDEO_CAPTIONS: &str = "epub-a11y-video-captions";
const AUDIO_TRANSCRIPT: &str = "epub-a11y-audio-transcript";

fn ids(html: &str) -> Vec<&'static str> {
    epub3().page(html).ids()
}

/// Ace 1.4.6 also finds each of these controls, but it accepts a `placeholder`
/// as a label.
#[test]
fn epub_a11y_finds_form_controls_without_a_label() {
    for html in [
        "<p><input/></p>",
        "<p><input type=\"text\"/> Name</p>",
        "<p><input type=\"checkbox\"/> Done</p>",
        "<p><input type=\"radio\"/></p>",
        "<p><input type=\"file\" disabled=\"disabled\"/></p>",
        "<p><select><option>One</option></select></p>",
        "<p><textarea rows=\"2\" cols=\"9\">Words</textarea></p>",
        "<p><label for=\"i\"> </label><input id=\"i\"/></p>",
        "<p><label for=\"i\" hidden=\"hidden\">Name</label><input id=\"i\"/></p>",
        "<p><label for=\"i\" aria-hidden=\"true\">Name</label><input id=\"i\"/></p>",
        "<p><label for=\"j\">Name</label><input id=\"i\"/></p>",
        "<p><label for=\"\">Name</label><input id=\"\"/></p>",
        "<p><label><input/></label></p>",
        "<p><label><select><option>One</option></select></label></p>",
        "<p><label><textarea>Words</textarea></label></p>",
        "<p><label>Name</label> <input/></p>",
        "<p><input aria-label=\" \"/></p>",
        "<p><input aria-labelledby=\"gone\"/></p>",
        "<p><input title=\"\"/></p>",
        "<p><input placeholder=\"Name\"/></p>",
    ] {
        assert_eq!(ids(html), [FORM_LABEL], "{html}");
    }
}

#[test]
fn epub_a11y_accepts_form_controls_with_a_label() {
    for html in [
        "<p><label for=\"i\">Name</label><input id=\"i\"/></p>",
        "<p><input id=\"i\"/><label for=\"i\">Name</label></p>",
        "<p><label for=\"i\"><img src=\"a.png\" alt=\"Name\"/></label><input id=\"i\"/></p>",
        "<p><label for=\"i\" aria-label=\"Name\"/><input id=\"i\"/></p>",
        "<p><label>Name <input/></label></p>",
        "<p><label><input type=\"checkbox\"/>Done</label></p>",
        "<p><label>Size <select><option>One</option></select></label></p>",
        "<p><label for=\"j\">Name <input/></label><input id=\"j\"/></p>",
        "<p><input aria-label=\"Name\"/></p>",
        "<p><b id=\"b\">Name</b><textarea aria-labelledby=\"b\"/></p>",
        "<p><select title=\"Size\"><option>One</option></select></p>",
        "<p><input type=\"hidden\"/><input type=\"submit\"/><input type=\"reset\"/></p>",
        "<p><input type=\"button\"/><input type=\"SUBMIT\"/></p>",
        "<p><input type=\"image\" src=\"a.png\" alt=\"Go\"/></p>",
        "<div hidden=\"hidden\"><input/></div>",
    ] {
        assert_eq!(ids(html), [""; 0], "{html}");
    }
}

#[test]
fn epub_a11y_reads_the_name_of_an_image_button() {
    let button = "<input type=\"image\" src=\"go.png\" alt=\"Search\"/>";
    for html in [
        format!("<p><a href=\"x.xhtml\">{button}</a></p>"),
        format!("<h2>{button}</h2>"),
        format!("<h2>{}</h2>", button.replace("image", "IMAGE")),
    ] {
        assert_eq!(ids(&html), [""; 0], "{html}");
    }
    let text = button.replace("image", "text");
    let link = format!("<p><a href=\"x.xhtml\">{text}</a></p>");
    assert_eq!(ids(&link), ["epub-a11y-link-text", FORM_LABEL]);
    let generic = link.replace(&text, &button.replace("Search", "here"));
    assert_eq!(ids(&generic), ["epub-a11y-generic-link-text"]);
}

#[test]
fn epub_a11y_names_the_form_control_without_a_label() {
    let page = "<p><label for=\"b\">B</label><input id=\"a\"/><input id=\"b\"/>\
                <label>C <input name=\"c\"/></label><select name=\"d\"/><textarea/></p>";
    assert_eq!(
        epub3().page(page).messages(),
        [
            "The `input` \"a\" has no label.",
            "The `select` \"d\" has no label.",
            "The `textarea` \"\" has no label.",
        ]
    );
}

#[test]
fn epub_a11y_finds_videos_without_captions() {
    for html in [
        "<p><video src=\"v.mp4\" controls=\"controls\"/></p>",
        "<video src=\"v.mp4\"><track kind=\"metadata\" src=\"v.vtt\"/></video>",
        "<video src=\"v.mp4\"><track kind=\"captions\"/></video>",
        "<video src=\"v.mp4\"><p>Your program shows no video.</p></video>",
        "<video src=\"v.mp4\" muted=\"muted\" controls=\"controls\"/>",
        "<section><video src=\"v.mp4\"/><p><a href=\"#x\">The next part</a></p></section>",
        "<video src=\"v.mp4\" aria-describedby=\"gone\"/>",
    ] {
        assert_eq!(ids(html), [VIDEO_CAPTIONS], "{html}");
    }
    for html in [
        "<video src=\"v.mp4\"><track kind=\"captions\" src=\"v.vtt\"/></video>",
        "<video src=\"v.mp4\"><track kind=\"Subtitles\" src=\"v.vtt\"/></video>",
        "<video src=\"v.mp4\"><source src=\"v.mp4\"/><track src=\"v.vtt\"/></video>",
        "<video src=\"v.mp4\"><p><a href=\"t.xhtml\">Transcript</a></p></video>",
        "<p id=\"t\">Ann says hello.</p><video src=\"v.mp4\" aria-describedby=\"t\"/>",
        "<figure><video src=\"v.mp4\"/><figcaption><a href=\"t.xhtml\">Transcript</a></figcaption></figure>",
        "<p><video src=\"v.mp4\"/> <a href=\"t.xhtml\">Transcript</a></p>",
        "<video src=\"v.mp4\" muted=\"muted\" autoplay=\"autoplay\"/>",
        "<div hidden=\"hidden\"><video src=\"v.mp4\"/></div>",
    ] {
        assert_eq!(ids(html), [""; 0], "{html}");
    }
}

#[test]
fn epub_a11y_finds_audio_without_a_transcript() {
    for html in [
        "<p><audio src=\"a.mp3\" controls=\"controls\"/></p>",
        "<audio src=\"a.mp3\">Your program plays no audio.</audio>",
        "<div><p><a href=\"#x\">Before</a></p><p><audio src=\"a.mp3\"/></p></div>",
    ] {
        assert_eq!(ids(html), [AUDIO_TRANSCRIPT], "{html}");
    }
    for html in [
        "<audio src=\"a.mp3\"><track kind=\"captions\" src=\"a.vtt\"/></audio>",
        "<audio src=\"a.mp3\"><a href=\"t.xhtml\">Transcript</a></audio>",
        "<figure><figcaption>Song. <a href=\"t.xhtml\">Words</a></figcaption><div><audio src=\"a.mp3\"/></div></figure>",
        "<div id=\"t\">La la.</div><audio src=\"a.mp3\" aria-details=\"t\"/>",
    ] {
        assert_eq!(ids(html), [""; 0], "{html}");
    }
    let page = "<figure><video src=\"v.mp4\"/><audio><source src=\"a.mp3\"/></audio></figure>";
    assert_eq!(
        epub3().page(page).messages(),
        [
            "The video \"v.mp4\" has no captions and no link to a transcript.",
            "The audio \"\" has no link to a transcript.",
        ]
    );
}

#[test]
fn epub_a11y_control_check_has_bounds() {
    let nested =
        |open: &str, content: String, close: &str| open.repeat(40) + &content + &close.repeat(40);
    for html in [
        nested(
            "<div><label for=\"i\">",
            "<input/>".repeat(100_000),
            "</label></div>",
        ),
        nested("<figure>", "<p><audio/></p>".repeat(50_000), "</figure>"),
        nested("<div>", "<video/><a href=\"#x\"/>".repeat(50_000), "</div>"),
        format!(
            "<p id=\"i\">x</p><p>{}</p>",
            format!("<input aria-labelledby=\"{}\"/>", "i ".repeat(50_000)).repeat(4)
        ),
    ] {
        let book = epub3().page(&html).zip();
        let mut context = Context::pure();
        context.set_deadline(Some(Instant::now() + Duration::from_secs(20)));
        let findings = check(&book, &mut context).unwrap();
        assert!(findings.len() <= 1000, "{:.40}", html);
    }
}
