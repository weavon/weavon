//! Checks the commas in the text of a Texinfo link and image. The expected text
//! is the output of <!-- fact:pandoc_version -->Pandoc 3.15<!-- /fact -->.

use weavon_ast::{Attr, Inline, Target};
use weavon_core::{Context, Output, WriterOptions};

include!("../../weavon-native/tests/shared/table.rs");

type TestResult = Result<(), Box<dyn std::error::Error>>;

fn string(text: &str) -> Inline {
    Inline::Str(text.into())
}

fn code(text: &str) -> Inline {
    Inline::Code(Box::new((Attr::default(), text.into())))
}

fn image(items: Vec<Inline>, url: &str) -> Inline {
    Inline::image(Attr::default(), items, Target::new(url, ""))
}

#[test]
fn a_comma_in_the_text_of_a_link_or_an_image_is_a_command_like_pandoc() -> TestResult {
    let inner = image(vec![string("k,l"), code("m,n")], "v,w.png");
    let label = vec![string("g,h"), code("i,j"), inner];
    let alt = ast! { "a,b" Code "c,d" Emph["e,f"] };
    let link = Inline::Link(Box::new((Attr::default(), label, Target::new("x", ""))));
    let doc = doc! { Para[image(alt, "u.png") link "o,p"] };
    let writer = weavon_tail_writers::writer("texinfo").ok_or("Missing writer.")?;
    let Output::Text(output) =
        writer.write(&doc, &WriterOptions::default(), &mut Context::pure())?
    else {
        return Err("Expected text output.".into());
    };
    assert_eq!(
        output.trim_end(),
        "@node Top\n@top Top\n\n\
         @image{u,,,a@comma{}b@code{c@comma{}d}@emph{e@comma{}f},png}\
         @uref{x,g@comma{}h@code{i@comma{}j}\
         @image{v,w,,,k@comma{}l@code{m@comma{}n},png}}o,p"
    );
    Ok(())
}
