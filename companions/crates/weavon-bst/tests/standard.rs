use weavon_bst::*;

fn render(style: StandardStyle, cites: &str, bib: &str) -> Result<Output> {
    let mut f = Fuel::new(16 << 20, 32 << 20, 128);
    let a = parse_aux(&format!("\\citation{{{cites}}}"), &mut f)?;
    style.render(&a, bib, &mut f)
}

fn golden(style: StandardStyle, want: &str) -> Result<()> {
    let out = render(style, "*", include_str!("rich.bib"))?;
    assert_eq!(out.entries, 14);
    assert_eq!(&*out.warnings, &[] as &[String]);
    assert_eq!(out.bbl, want);
    Ok(())
}

#[test]
fn plain() -> Result<()> {
    golden(StandardStyle::Plain, include_str!("plain.bbl"))
}
#[test]
fn unsrt() -> Result<()> {
    golden(StandardStyle::Unsrt, include_str!("unsrt.bbl"))
}
#[test]
fn alpha() -> Result<()> {
    golden(StandardStyle::Alpha, include_str!("alpha.bbl"))
}
#[test]
fn abbrv() -> Result<()> {
    golden(StandardStyle::Abbrv, include_str!("abbrv.bbl"))
}

#[test]
fn single_author_and_widest_label() -> Result<()> {
    let b = render(
        StandardStyle::Alpha,
        "*",
        r"@misc{k,author={Donald E. Knuth},year=1984}
        @misc{i,author={Iii Ivy and Iii Iii and Iii Inn},year=1984}
        @misc{w,author={Alan WWW},year=1984}",
    )?
    .bbl;
    assert!(b.starts_with("\\begin{thebibliography}{WWW84}\n"), "{b}");
    assert!(b.contains(r"\bibitem[Knu84]{k}"));
    assert!(!b.contains("etalchar"));
    Ok(())
}

#[test]
fn citation_order_and_unknown_type_fallback() -> Result<()> {
    let bib = "@online{a,title={A WEB Page}} @misc{b,title={B}} @misc{c,title={C}}";
    let b = render(StandardStyle::Unsrt, "c,b,c,*", bib)?.bbl;
    assert_eq!(
        b,
        "\\begin{thebibliography}{1}\n\n\\bibitem{c}\nC.\n\n\\bibitem{b}\nB.\n\n\\bibitem{a}\nA web page.\n\n\\end{thebibliography}\n"
    );
    Ok(())
}

#[test]
fn active_crossref_becomes_a_citation() -> Result<()> {
    let bib = r"@inproceedings{a,title={One},crossref={p}}
      @inproceedings{b,title={Two},crossref={p}}
      @proceedings{p,title={Workshop},editor={Jan Bell},year=2023}";
    let b = render(StandardStyle::Unsrt, "b,a", bib)?.bbl;
    assert_eq!(b.matches(r"In Bell \cite{p}.").count(), 2);
    assert_eq!(b.matches(r"\bibitem{p}").count(), 1);
    Ok(())
}

#[test]
fn resolve_in_memory_databases_in_declared_order() -> Result<()> {
    let mut f = Fuel::new(4 << 20, 4 << 20, 128);
    let a = parse_aux_with(
        r"\bibstyle{unsrt}\bibdata{first,second}\@input{chapter.aux}",
        &[("chapter.aux", r"\citation{*}")],
        &mut f,
    )?;
    let files = [
        ("second.bib", r"@misc{y,title=word}"),
        ("first", r"@string{word={Notes}} @misc{x,title={Start}}"),
    ];
    assert_eq!(
        a.render(&files, &mut f)?.bbl,
        "\\begin{thebibliography}{1}\n\n\\bibitem{x}\nStart.\n\n\\bibitem{y}\nNotes.\n\n\\end{thebibliography}\n"
    );
    assert_eq!(
        a.render(&files[0..1], &mut f).err(),
        Some(Error::MissingDatabase)
    );
    Ok(())
}

#[test]
fn sparse_misc_joins_the_date_to_the_title() -> Result<()> {
    let b = render(
        StandardStyle::Plain,
        "*",
        r"@misc{m,author={Donald E. Knuth},title={Personal Notes},year=1984}",
    )?
    .bbl;
    assert_eq!(
        b,
        "\\begin{thebibliography}{1}\n\n\\bibitem{m}\nDonald~E. Knuth.\n\\newblock Personal notes, 1984.\n\n\\end{thebibliography}\n"
    );
    Ok(())
}

#[test]
fn alpha_labels_stay_unique_across_centuries() -> Result<()> {
    let b = render(
        StandardStyle::Alpha,
        "*",
        r"@misc{one,author={Ann Long},year=1900}
         @misc{two,author={Ann Long},year=1950}
         @misc{three,author={Ann Long},year=2000}",
    )?
    .bbl;
    assert!(
        b.contains(r"\bibitem[Lon00a]{one}") && b.contains(r"\bibitem[Lon00b]{three}"),
        "{b}"
    );
    Ok(())
}

#[test]
fn page_lists_keep_internal_spaces_in_every_style() -> Result<()> {
    let bib = r"@article{a, title={A}, journal={J}, volume=1, pages={10, 20}, year=2024}
        @article{b, title={B}, journal={J}, volume=2, pages={10 - 20}, year=2024}
        @article{c, title={C}, journal={J}, volume=3, pages={5, 12--15}, year=2024}";
    for style in [
        StandardStyle::Plain,
        StandardStyle::Unsrt,
        StandardStyle::Alpha,
        StandardStyle::Abbrv,
    ] {
        let out = render(style, "*", bib)?;
        for pages in ["1:10, 20", "2:10 -- 20", "3:5, 12--15"] {
            assert!(out.bbl.contains(pages), "{style:?}: {}", out.bbl);
        }
    }
    Ok(())
}
