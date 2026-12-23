use super::Repository;

const CLAUSE: &str = "The buyer pays the price within 30 days of the delivery.";

fn commented(words: &str, id: u32, author: &str, text: &str) -> String {
    format!(
        "[{text}]{{.comment-start id=\"{id}\" author=\"{author}\" date=\"2026-01-10T09:00:00Z\"}}{words}[]{{.comment-end id=\"{id}\"}}"
    )
}

fn point(id: u32, text: &str) -> String {
    format!("[{text}]{{.comment-start id=\"{id}\"}}[]{{.comment-end id=\"{id}\"}}")
}

fn ids(xml: &str, tag: &str) -> Vec<String> {
    let mut ids: Vec<_> = xml
        .split(&format!("<w:{tag} "))
        .skip(1)
        .map(|rest| {
            let (_, id) = rest.split_once("w:id=\"").unwrap();
            id.split_once('"').unwrap().0.to_owned()
        })
        .collect();
    ids.sort();
    ids
}

fn dateless(words: &str, id: u32, text: &str) -> String {
    format!("[{text}]{{.comment-start id=\"{id}\"}}{words}[]{{.comment-end id=\"{id}\"}}")
}

impl Repository {
    fn text_with_whole_comments(&self) -> String {
        let document = self.document();
        let part = self.parts("word/comments.xml").pop().unwrap_or_default();
        let part = String::from_utf8(part).unwrap();
        let texts = ids(&part, "comment");
        let mut unique = texts.clone();
        unique.dedup();
        assert_eq!(texts, unique, "{part}");
        for tag in ["commentRangeStart", "commentRangeEnd", "commentReference"] {
            assert_eq!(ids(&document, tag), texts, "{tag}: {document}");
        }
        let format = "markdown+x_criticmarkup";
        self.ok(&[
            super::REPORT,
            "--track-changes=all",
            "-t",
            format,
            "--wrap=none",
        ])
    }

    fn sorted_commented_words(&self) -> Vec<String> {
        self.text_with_whole_comments();
        let document = self.document();
        let words = ids(&document, "commentRangeStart").into_iter().map(|id| {
            let range = |tag: &str| {
                let at = document.find(&format!("<w:{tag} w:id=\"{id}\""));
                at.unwrap()
            };
            let range = &document[range("commentRangeStart")..range("commentRangeEnd")];
            let texts = range.split("<w:t").skip(1);
            let texts = texts.filter_map(|text| text.split_once('>')?.1.split('<').next());
            texts.collect()
        });
        let mut words: Vec<_> = words.collect();
        words.sort();
        words
    }

    fn commit_with_state(&self, text: &str, done: u8) {
        let state = format!(
            r#"<w15:commentsEx xmlns:w15="http://schemas.microsoft.com/office/word/2012/wordml"><w15:commentEx w15:paraId="0A0B0C0D" w15:done="{done}"/></w15:commentsEx>"#
        );
        let additions = [
            (
                "[Content_Types].xml",
                "</Types>",
                r#"<Override PartName="/word/commentsExtended.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.commentsExtended+xml"/>"#,
            ),
            (
                "word/_rels/document.xml.rels",
                "</Relationships>",
                r#"<Relationship Id="rId901" Type="http://schemas.microsoft.com/office/2011/relationships/commentsExtended" Target="commentsExtended.xml"/>"#,
            ),
            (
                "word/comments.xml",
                "</w:comment>",
                r#"<w:p xmlns:w14="http://schemas.microsoft.com/office/word/2010/wordml" w14:paraId="0A0B0C0D"/>"#,
            ),
        ];
        let part = ("word/commentsExtended.xml", state.as_str());
        self.commit_with_parts(text, Some(part), &additions);
    }
}

fn assert_parts(text: &str, parts: &[&str]) {
    for part in parts {
        assert!(text.contains(part), "{part}: {text}");
    }
}

#[test]
fn a_comment_with_a_new_text_of_theirs_gets_the_new_text() {
    let repository = Repository::new("comment-edit");
    let base = format!(
        "Clause one {} text.\n\nClause two.\n",
        point(1, "old comment")
    );
    repository.commit(&base);
    let ours = base.replace("two.", "two edited by ours.");
    let theirs = base.replace("old comment", "URGENT DO NOT SIGN");
    let (code, stderr) = repository.merge(&ours, &theirs);
    assert_eq!(code, 0, "{stderr}");
    let text = repository.text_with_whole_comments();
    assert_parts(
        &text,
        &["{>>URGENT DO NOT SIGN<<}", "Clause two edited by ours."],
    );
    assert!(!text.contains("old comment"), "{text}");
}

#[test]
fn a_new_comment_of_theirs_keeps_its_text() {
    let repository = Repository::new("comment-new");
    let base = "Clause one text.\n\nClause two text.\n";
    repository.commit(base);
    let ours = base.replace("one text", "one edited");
    let comment = point(1, "theirs new comment");
    let theirs = base.replace("two ", &format!("two {comment} "));
    repository.merge(&ours, &theirs);
    let text = repository.text_with_whole_comments();
    assert_parts(&text, &["Clause one edited.", "{>>theirs new comment<<}"]);
}

#[test]
fn the_new_comments_of_both_branches_stay() {
    let repository = Repository::new("comment-both-new");
    let base = "Para one.\n\nPara two.\n";
    repository.commit(base);
    let ours = base.replace("one", &format!("one {}", point(1, "OURS COMMENT")));
    let theirs = base.replace("two", &format!("two {}", point(1, "THEIRS COMMENT")));
    repository.merge(&ours, &theirs);
    let text = repository.text_with_whole_comments();
    assert_parts(
        &text,
        &[
            "Para one {>>OURS COMMENT<<}",
            "Para two {>>THEIRS COMMENT<<}",
        ],
    );
}

#[test]
fn a_comment_of_theirs_goes_on_the_text_of_ours_with_its_format() {
    let repository = Repository::new("comment-in-place");
    let red =
        r#"`<w:r><w:rPr><w:color w:val="C00000"/></w:rPr><w:t>red words</w:t></w:r>`{=openxml}"#;
    let base = format!("{CLAUSE} Some {red} stay.\n");
    repository.commit(&base);
    let ours = base.replace("Some", &commented("Some", 0, "Olga", "Which ones?"));
    let ours = ours.replace("The buyer pays", "The buyer must pay");
    let theirs = base.replace("30 days", &commented("30 days", 0, "Theo", "Too short."));
    let (code, stderr) = repository.merge(&ours, &theirs);
    assert_eq!(code, 0, "{stderr}");
    let text = repository.text_with_whole_comments();
    let theirs = "{==30 days==}{>>Too short.<<}";
    assert_parts(&text, &["The buyer must pay", theirs, "Which ones?"]);
    assert_parts(&repository.document(), &[r#"<w:color w:val="C00000"/>"#]);
}

#[test]
fn a_comment_of_theirs_on_words_that_ours_changes_is_not_a_conflict() {
    let repository = Repository::new("comment-on-edit");
    repository.commit(CLAUSE);
    let ours = CLAUSE.replace("30 days", &commented("45 days", 0, "Olga", "Longer."));
    let theirs = CLAUSE.replace("30 days", &commented("30 days", 0, "Theo", "Too short."));
    let (code, stderr) = repository.merge(&ours, &theirs);
    assert!(!stderr.contains("conflict"), "{code} {stderr}");
    let text = repository.text_with_whole_comments();
    assert_parts(&text, &["Longer.", "Too short.", "45 days", "Olga", "Theo"]);
    assert!(!text.contains("30"), "{text}");
}

#[test]
fn a_comment_on_a_conflict_occurs_one_time() {
    let repository = Repository::new("comment-conflict");
    let base = CLAUSE.replace("30 days", &commented("30 days", 0, "Bea", "Check this."));
    repository.commit(&base);
    let (code, stderr) = repository.merge(
        &base.replace("30 days", "60 days"),
        &base.replace("30 days", "90 days"),
    );
    assert_eq!(code, 1, "{stderr}");
    assert!(stderr.contains("Ours \"60\", theirs \"90\"."), "{stderr}");
    let text = repository.text_with_whole_comments();
    assert_eq!(text.matches("Check this.").count(), 1, "{text}");
    for (changes, days) in [("reject", "60 days"), ("accept", "90 days")] {
        assert_parts(&repository.text(changes), &[days]);
    }
}

#[test]
fn a_comment_that_both_branches_change_keeps_both_texts() {
    let repository = Repository::new("comment-both-edit");
    let base = CLAUSE.replace("30 days", &commented("30 days", 0, "Bea", "Check this."));
    repository.commit(&base);
    let (code, stderr) = repository.merge(
        &base.replace("Check this.", "Ours says yes."),
        &base.replace("Check this.", "Theirs says no."),
    );
    assert_eq!(code, 1, "{stderr}");
    assert!(stderr.contains("Both sides changed a comment."), "{stderr}");
    let text = repository.text_with_whole_comments();
    assert_parts(&text, &["Ours says yes.", "Theirs says no."]);
}

/// Word numbers the comments of a file from 0 each time it saves the file.
#[test]
fn a_comment_with_a_new_number_is_the_same_comment() {
    let repository = Repository::new("comment-numbers");
    let old = |id| commented("delivery", id, "Bea", "Which one?");
    let base = CLAUSE.replace("delivery", &old(0));
    repository.commit(&base);
    let ours = CLAUSE.replace("buyer", &commented("buyer", 0, "Olga", "Who?"));
    let ours = ours.replace("delivery", &old(1));
    let theirs = base.replace("price", &commented("price", 1, "Theo", "How much?"));
    let (code, stderr) = repository.merge(&ours, &theirs);
    assert_eq!(code, 0, "{stderr}");
    let text = repository.text_with_whole_comments();
    for comment in ["Who?", "How much?", "Which one?"] {
        assert_eq!(text.matches(comment).count(), 1, "{comment}: {text}");
    }
}

#[test]
fn a_comment_that_theirs_deletes_is_not_in_the_file() {
    let repository = Repository::new("comment-delete");
    let base = CLAUSE.replace("30 days", &commented("30 days", 0, "Bea", "Check this."));
    let base = format!("{base}\n\nThe other clause.\n");
    repository.commit(&base);
    let (_, stderr) = repository.merge(
        &base.replace("other", "second"),
        &format!("{CLAUSE}\n\nThe other clause.\n"),
    );
    assert!(!stderr.contains("conflict"), "{stderr}");
    let text = repository.text_with_whole_comments();
    assert_parts(&text, &["The second clause.", "30 days"]);
    assert!(!text.contains("Check this."), "{text}");
}

#[test]
fn a_deleted_comment_does_not_take_the_place_of_a_new_one() {
    let repository = Repository::new("comment-delete-and-new");
    let commented_words = |by: &str, count: u32| {
        let word = |id| commented(&format!("word{id}"), id, by, &format!("{by} {id}."));
        (0..count).map(word).collect::<Vec<_>>().join(" ")
    };
    let words = |count: u32| {
        (0..count)
            .map(|id| format!("word{id} "))
            .collect::<String>()
    };
    let text = |first: &str, second: &str, third: &str| {
        format!("One {first}\n\nTwo {second}\n\nThree {third}\n")
    };
    let old = commented_words("Bea", 4);
    repository.commit(&text(&old, &words(8), &words(4)));
    let ours = commented_words("Olga", 8);
    let theirs = commented_words("Theo", 4).replace("id=\"", "id=\"1");
    let (_, stderr) = repository.merge(
        &text(&words(4), &ours, &words(4)),
        &text(&old, &words(8), &theirs),
    );
    assert!(!stderr.contains("Compare"), "{stderr}");
    let text = repository.text_with_whole_comments();
    for (by, count) in [("Bea", 0), ("Olga", 8), ("Theo", 4)] {
        assert_eq!(text.matches(&format!("{{>>{by} ")).count(), count, "{text}");
    }
}

#[test]
fn a_comment_that_one_branch_deletes_and_the_other_changes_stays() {
    let repository = Repository::new("comment-edit-delete");
    let base = CLAUSE.replace("30 days", &commented("30 days", 0, "Bea", "Check this."));
    repository.commit(&base);
    let ours = base.replace("Check this.", "Check this now.");
    let (_, stderr) = repository.merge(&ours, CLAUSE);
    assert_parts(&repository.text_with_whole_comments(), &["Check this now."]);
    assert!(!stderr.contains("no merge"), "{stderr}");
}

#[test]
fn a_comment_that_theirs_resolves_asks_for_a_comparison() {
    let repository = Repository::new("comment-resolve");
    let base = CLAUSE.replace("30 days", &commented("30 days", 0, "Bea", "Check this."));
    repository.commit_with_state(&base, 0);
    repository.git(&["checkout", "-q", "-b", "theirs"]);
    repository.commit_with_state(&base, 1);
    repository.git(&["checkout", "-q", "main"]);
    repository.commit_with_state(&base.replace("The buyer", "A buyer"), 0);
    let (code, stderr) = repository.merge_theirs();
    assert_eq!(code, 1, "{stderr}");
    assert!(
        stderr.contains("Compare the comments with the file of theirs."),
        "{stderr}"
    );
    assert_parts(
        &repository.text_with_whole_comments(),
        &["A buyer", "Check this."],
    );
}

#[test]
fn the_state_of_a_comment_that_theirs_deletes_is_not_in_the_file() {
    let repository = Repository::new("comment-delete-state");
    let base = CLAUSE.replace("30 days", &commented("30 days", 0, "Bea", "Check this."));
    repository.commit_with_state(&base, 1);
    repository.git(&["checkout", "-q", "-b", "theirs"]);
    repository.commit(CLAUSE);
    repository.git(&["checkout", "-q", "main"]);
    repository.commit_with_state(&format!("{base}\n\nA new clause.\n"), 1);
    let (_, stderr) = repository.merge_theirs();
    assert!(!stderr.contains("the comments"), "{stderr}");
    let text = repository.text_with_whole_comments();
    assert_parts(&text, &["30 days", "A new clause."]);
    let states = repository.parts("word/commentsExtended.xml").remove(0);
    let states = String::from_utf8(states).unwrap();
    assert!(!states.contains("0A0B0C0D"), "{states}");
}

/// Word can write a comment with a reference and with no start and no end.
#[test]
fn a_change_of_a_comment_with_no_words_asks_for_a_comparison() {
    let repository = Repository::new("comment-reference");
    let commit = |text: &str, comment: &str| {
        let comment = format!(
            r#"<w:comment w:id="7" w:author="Bea"><w:p><w:r><w:t>{comment}</w:t></w:r></w:p></w:comment>"#
        );
        let addition = ("word/comments.xml", "</w:comments>", comment.as_str());
        let reference = "`<w:r><w:commentReference w:id=\"7\"/></w:r>`{=openxml}";
        let text = format!("{text}{reference} {}\n", point(1, "A note."));
        repository.commit_with_parts(&text, None, &[addition]);
    };
    commit(CLAUSE, "Check this.");
    repository.git(&["checkout", "-q", "-b", "theirs"]);
    commit(CLAUSE, "Do not sign.");
    repository.git(&["checkout", "-q", "main"]);
    commit(&CLAUSE.replace("The buyer", "A buyer"), "Check this.");
    let (code, stderr) = repository.merge_theirs();
    assert_eq!(code, 1, "{stderr}");
    assert!(
        stderr.contains("Compare the comments with the file of theirs."),
        "{stderr}"
    );
}

#[test]
fn equal_new_comments_of_both_branches_stay_on_their_own_words() {
    for name in ["dated", "undated"] {
        let comment = |words: &str| match name {
            "dated" => commented(words, 0, "Alice", "TODO"),
            _ => dateless(words, 0, "TODO"),
        };
        for (at, (base, our_words, their_words)) in [
            ("The buyer pays 30 days.", "buyer", "pays"),
            ("alpha beta gamma.", "alpha beta", "beta"),
            ("alpha beta gamma.", "alpha beta gamma", "beta"),
            ("alpha beta gamma.", "alpha beta", "beta gamma"),
            ("alpha beta gamma.", "alpha", "gamma"),
            (
                "one two three four five six.",
                "two three four five",
                "three",
            ),
        ]
        .into_iter()
        .enumerate()
        {
            for (ours, theirs) in [(our_words, their_words), (their_words, our_words)] {
                let repository = Repository::new(&format!("comment-equal-{name}-{at}"));
                repository.commit(base);
                let side = |words: &str| base.replace(words, &comment(words));
                let (_, stderr) = repository.merge(&side(ours), &side(theirs));
                let mut expected = [ours, theirs];
                expected.sort();
                assert_eq!(repository.sorted_commented_words(), expected, "{stderr}");
            }
        }
    }
}

#[test]
fn equal_new_comments_on_equal_paragraphs_stay() {
    let repository = Repository::new("comment-equal-paragraphs");
    let text = |comments: [bool; 3]| {
        let clause = |has_comment| match has_comment {
            true => format!("The {} pays.\n\n", dateless("buyer", 0, "TODO")),
            false => "The buyer pays.\n\n".to_owned(),
        };
        comments.map(clause).concat()
    };
    repository.commit(&text([false; 3]));
    let (_, stderr) = repository.merge(&text([true, false, false]), &text([false, false, true]));
    let merged = repository.text_with_whole_comments();
    let (with, without) = ("The {==buyer==}{>>TODO<<} pays.", "The buyer pays.");
    let lines: Vec<_> = merged.lines().filter(|line| !line.is_empty()).collect();
    assert_eq!(lines, [with, without, with], "{stderr}");
}

#[test]
fn new_comments_that_are_equal_to_an_old_comment_stay() {
    let repository = Repository::new("comment-equal-old");
    let base = "alpha beta gamma delta.";
    let with = |words: &[&str]| {
        let mut text = base.to_owned();
        for (id, word) in (0..).zip(words) {
            text = text.replace(word, &dateless(word, id, "TODO"));
        }
        text
    };
    repository.commit(&with(&["delta"]));
    let (_, stderr) = repository.merge(&with(&["alpha", "delta"]), &with(&["beta", "delta"]));
    let words = repository.sorted_commented_words();
    assert_eq!(words, ["alpha", "beta", "delta"], "{stderr}");
}

#[test]
fn equal_old_comments_in_a_paragraph_that_both_branches_change_stay() {
    let repository = Repository::new("comment-equal-both-edit");
    let [buyer, days] = [(0, "buyer"), (1, "30 days")].map(|(id, at)| dateless(at, id, "TODO"));
    let base = CLAUSE.replace("buyer", &buyer).replace("30 days", &days);
    repository.commit(&base);
    let (_, stderr) = repository.merge(
        &base.replace("The ", "Each "),
        &base.replace("delivery", "order"),
    );
    let words = repository.sorted_commented_words();
    assert_eq!(words, ["30 days", "buyer"], "{stderr}");
}

#[test]
fn a_comment_that_both_branches_add_on_the_same_words_occurs_one_time() {
    let new = CLAUSE.replace("30 days", &commented("30 days", 0, "Bea", "Check this."));
    for (name, ours, theirs) in [
        (
            "after",
            new.replace("the delivery", "the sale"),
            new.clone(),
        ),
        ("before", new.clone(), new.replace("The buyer", "A buyer")),
        ("paragraph", format!("A title.\n\n{new}"), new.clone()),
    ] {
        let repository = Repository::new(&format!("comment-twin-{name}"));
        repository.commit(CLAUSE);
        let (_, stderr) = repository.merge(&ours, &theirs);
        assert_eq!(
            repository.sorted_commented_words(),
            ["30 days"],
            "{name}: {stderr}"
        );
    }
}

#[test]
fn a_new_text_in_a_comment_paragraph_with_a_style_is_in_the_file() {
    let repository = Repository::new("comment-styled-paragraph");
    let commit = |clause: &str, last: &str| {
        let paragraphs = format!(
            r#"<w:p><w:r><w:t>Plain line</w:t></w:r></w:p><w:p><w:pPr><w:pStyle w:val="CommentText"/></w:pPr><w:r><w:t>{last}</w:t></w:r></w:p>"#
        );
        let addition = ("word/comments.xml", "</w:comment>", paragraphs.as_str());
        let comment = commented("one", 0, "Bea", "First line");
        let text = format!("Clause {comment}.\n\nClause {clause}.\n");
        repository.commit_with_parts(&text, None, &[addition]);
    };
    commit("two", "Styled old");
    repository.git(&["checkout", "-q", "-b", "theirs"]);
    commit("two", "SECOND STYLED URGENT");
    repository.git(&["checkout", "-q", "main"]);
    commit("two of ours", "Styled old");
    let (_, stderr) = repository.merge_theirs();
    let text = repository.text_with_whole_comments();
    let parts = ["First line", "Plain line", "STYLED URGENT", "two of ours"];
    assert_parts(&text, &parts);
    assert!(!text.contains("Styled old"), "{stderr} {text}");
}

#[test]
fn an_equal_new_comment_does_not_take_the_place_of_a_deleted_one() {
    let todo = |words| commented(words, 0, "Alice", "TODO");
    let note = |words| commented(words, 1, "Alice", "NOTE");
    let [alpha, beta, gamma] = ["alpha", "beta", "gamma"].map(todo);
    let second = gamma.replace("id=\"0\"", "id=\"1\"");
    let base = format!("{alpha} beta gamma delta.");
    let moved = format!("alpha beta {gamma} delta.");
    let both = format!("{alpha} beta {second}.");
    let cases = [
        (
            "far-edit",
            base.clone(),
            format!("{alpha} BETA gamma delta."),
            moved.clone(),
            "alpha BETA {==gamma==}{>>TODO<<} delta.",
        ),
        (
            "edit",
            format!("{alpha} beta gamma."),
            format!("{alpha} BETA gamma."),
            format!("alpha beta {gamma}."),
            "alpha BETA {==gamma==}{>>TODO<<}.",
        ),
        (
            "other-comment",
            base.clone(),
            format!("{alpha} {} gamma delta.", note("beta")),
            moved.clone(),
            "alpha {==beta==}{>>NOTE<<} {==gamma==}{>>TODO<<} delta.",
        ),
        (
            "equal-comment",
            base.clone(),
            format!(
                "{alpha} {} gamma delta.",
                beta.replace("id=\"0\"", "id=\"1\"")
            ),
            moved.clone(),
            "alpha {==beta==}{>>TODO<<} {==gamma==}{>>TODO<<} delta.",
        ),
        (
            "cross-delete",
            both.clone(),
            format!("alpha beta {gamma}!"),
            format!("{alpha} beta gamma."),
            "alpha beta gamma!",
        ),
        (
            "paragraphs",
            format!("{alpha} one.\n\nSecond gamma two."),
            format!("{alpha} ONE.\n\nSecond gamma two."),
            format!("alpha one.\n\nSecond {gamma} two."),
            "alpha ONE.\n\nSecond {==gamma==}{>>TODO<<} two.",
        ),
        (
            "changed-text",
            format!("{alpha} one.\n\nSecond gamma two."),
            format!(
                "{} one.\n\nSecond gamma two.",
                alpha.replace("TODO", "DONE")
            ),
            format!("alpha one.\n\nSecond {gamma} two."),
            "{==alpha==}{>>DONE<<} one.\n\nSecond {==gamma==}{>>TODO<<} two.",
        ),
    ];
    for (name, base, ours, theirs, expected) in cases {
        for (side, ours, theirs) in [("ours", &ours, &theirs), ("theirs", &theirs, &ours)] {
            let repository = Repository::new(&format!("comment-delete-equal-{name}-{side}"));
            repository.commit(&base);
            let (_, stderr) = repository.merge(ours, theirs);
            assert!(!stderr.contains("conflict"), "{name} {side}: {stderr}");
            let text = repository.text_with_whole_comments();
            assert_eq!(text.trim_end(), expected, "{name} {side}: {stderr}");
        }
    }
}

#[test]
fn a_comment_keeps_its_change_when_the_text_around_it_changes() {
    let base = CLAUSE.replace(
        "the price",
        &commented("the price", 0, "Bea", "Check this."),
    );
    let ours = base.replace("Check this.", "Check this now.");
    let around = base.replace("The ", "Each ").replace("delivery", "order");
    let words = base.replace("the price", "a new fee");
    let paragraph = commented("Nothing is due", 0, "Bea", "Check this.") + ".";
    let cases = [
        (
            "around",
            around,
            "Each buyer pays {==the price==}{>>Check this now.<<} within 30 days of the order.",
        ),
        (
            "words",
            words,
            "The buyer pays {==a new fee==}{>>Check this now.<<} within 30 days of the delivery.",
        ),
        (
            "paragraph",
            paragraph,
            "{==Nothing is due==}{>>Check this now.<<}.",
        ),
    ];
    for (name, theirs, expected) in cases {
        let repository = Repository::new(&format!("comment-edit-{name}"));
        repository.commit(&base);
        let (_, stderr) = repository.merge(&ours, &theirs);
        let text = repository.text_with_whole_comments();
        assert_eq!(text.trim_end(), expected, "{name}: {stderr}");
    }
}

#[test]
fn a_comment_between_two_text_changes_makes_no_conflict() {
    let repository = Repository::new("comment-between-changes");
    let text = "red two sun one delta fish blue green black white";
    let note = |words, id| commented(words, id, "Alice", "NOTE");
    repository.commit(&text.replace("one delta", &note("one delta", 0)));
    let ours = text.replace("two sun", &format!("TWO {}", note("sun", 0)));
    let theirs = text
        .replace("one delta", &note(&format!("{} delta", note("one", 1)), 0))
        .replace("fish", "FISH");
    let (_, stderr) = repository.merge(&ours, &theirs);
    assert!(!stderr.contains("conflict"), "{stderr}");
    let text = repository.text_with_whole_comments();
    let expected =
        "red TWO {==sun==}{>>NOTE<<} {==one==}{>>NOTE<<} delta FISH blue green black white";
    assert_eq!(text.trim_end(), expected, "{stderr}");
}

#[test]
fn a_comment_on_two_paragraphs_keeps_the_changes_of_both_branches() {
    let repository = Repository::new("comment-two-paragraphs");
    let comment = commented("|", 0, "Bea", "Check this.");
    let (start, end) = comment.split_once('|').unwrap();
    let last = "The seller sends the goods by sea";
    let base = format!("{start}{CLAUSE}\n\n{last}{end} in May.");
    repository.commit(&base);
    let ours = base.replace("Check this.", "Check this now.");
    let theirs = base.replace("by sea", "by air");
    let (_, stderr) = repository.merge(&ours, &theirs);
    assert!(!stderr.contains("conflict"), "{stderr}");
    let text = repository.text_with_whole_comments();
    assert_eq!(text.matches("Check this").count(), 1, "{text}");
    assert!(text.contains("Check this now."), "{text}");
    assert!(text.contains("by air"), "{text}");
}

#[test]
fn a_comment_does_not_move_to_a_different_paragraph_with_the_same_text() {
    let alpha = |text: &str| format!("{} beta.", commented("alpha", 0, "Alice", text));
    let second = |text: &str| alpha(text).replace("id=\"0\"", "id=\"1\"");
    let plain = "alpha beta.";
    let join = |paragraphs: &[&str]| paragraphs.join("\n\n");
    let base = join(&[&alpha("TODO"), "Middle.", plain]);
    let ours = join(&[&alpha("EDIT"), "Middle.", plain]);
    let cases = [
        (
            "both-edit",
            join(&[&alpha("DONE"), "Middle.", &second("TODO"), plain]),
            vec!["EDIT DONE", "", "TODO", ""],
        ),
        (
            "delete-comment",
            join(&[plain, "Middle.", &alpha("TODO"), plain]),
            vec!["EDIT", "", "TODO", ""],
        ),
        (
            "delete-paragraph",
            join(&["Middle.", &alpha("TODO")]),
            vec!["EDIT", "", "TODO"],
        ),
        (
            "delete-and-add-paragraph",
            join(&["Middle.", plain, &alpha("TODO")]),
            vec!["EDIT", "", "", "TODO"],
        ),
    ];
    for (name, theirs, expected) in cases {
        for (side, ours, theirs) in [("ours", &ours, &theirs), ("theirs", &theirs, &ours)] {
            let repository = Repository::new(&format!("comment-equal-text-{name}-{side}"));
            repository.commit(&base);
            let (_, stderr) = repository.merge(ours, theirs);
            let text = repository.text_with_whole_comments();
            let lines = text.lines().filter(|line| !line.is_empty());
            let comments: Vec<_> = lines
                .map(|line| {
                    let words = ["EDIT", "DONE", "TODO"];
                    words.map(|word| line.contains(word).then_some(word))
                })
                .map(|found| found.into_iter().flatten().collect::<Vec<_>>().join(" "))
                .collect();
            assert_eq!(comments, expected, "{name} {side}: {text}\n{stderr}");
            let both = stderr.contains("Both sides changed a comment.");
            assert_eq!(both, name == "both-edit", "{name} {side}: {stderr}");
        }
    }
}

#[test]
fn a_comment_change_goes_to_the_paragraph_that_kept_the_comment() {
    let alpha = |text: &str| format!("{} beta.", commented("alpha", 0, "Alice", text));
    let plain = "alpha beta.";
    let join = |paragraphs: &[&str]| paragraphs.join("\n\n");
    for (name, base, ours, theirs, expected) in [
        (
            "copy-before",
            join(&[&alpha("TODO"), "Last."]),
            join(&[&alpha("EDIT"), "Last."]),
            join(&[plain, &alpha("TODO"), "Last."]),
            "alpha beta.\n\n{==alpha==}{>>EDIT<<} beta.\n\nLast.",
        ),
        (
            "delete-before",
            join(&["First.", plain, &alpha("TODO"), "Last."]),
            join(&["First.", plain, &alpha("EDIT"), "Last."]),
            join(&["First.", &alpha("TODO"), "Last."]),
            "First.\n\n{==alpha==}{>>EDIT<<} beta.\n\nLast.",
        ),
        (
            "move",
            join(&[&alpha("TODO"), "Middle one.", "Last two."]),
            join(&[&alpha("EDIT"), "Middle one.", "Last two."]),
            join(&["Middle one.", "Last two.", &alpha("TODO")]),
            "Middle one.\n\nLast two.\n\n{==alpha==}{>>EDIT<<} beta.",
        ),
    ] {
        let repository = Repository::new(&format!("comment-kept-{name}"));
        repository.commit(&base);
        let (_, stderr) = repository.merge(&ours, &theirs);
        let text = repository.text_with_whole_comments();
        assert_eq!(text.trim_end(), expected, "{name}: {stderr}");
    }
}
