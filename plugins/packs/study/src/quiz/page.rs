use weavon_ast::{
    Alignment, Attr, Block, ColWidth, Inline, ListAttributes, ListNumberDelim, ListNumberStyle,
    Meta,
};
use weavon_plugin_kit::doc::{DocumentWriter, meta_text, push_words, table, text_cell, words};
use weavon_plugin_sdk::{Failure, Output};

use super::markdown::Markdown;
use super::{Points, Question, Quiz, letter};

const NAME_WIDTH: f64 = 0.25;

pub(super) fn write(quiz: &Quiz, output: &mut Output) -> Result<(), Failure> {
    let mut meta = Meta::default();
    if let Some(title) = quiz.title.as_deref().and_then(meta_text) {
        meta.insert("title", title);
    }
    let mut doc = DocumentWriter::start(output, &meta)?;
    let mut markdown = Markdown::new()?;
    if !quiz.student.is_empty() {
        doc.block(&student_table(&quiz.student))?;
    }
    if let Some(instructions) = &quiz.instructions {
        for block in markdown.blocks(instructions)? {
            doc.block(&block)?;
        }
    }
    write_questions(quiz, &mut markdown, &mut doc)?;
    let sheet = vec![heading("Answer sheet"), answer_sheet(quiz)];
    doc.block(&page("answer-sheet", sheet))?;
    if quiz.shows_key && quiz.questions().any(|question| question.answer.is_some()) {
        let mut key = vec![heading("Answer key"), answer_key(quiz, &mut markdown)?];
        key.push(Block::Para(words(&format!(
            "Total points {}",
            quiz.total()
        ))));
        doc.block(&page("answer-key", key))?;
    }
    doc.finish()
}

fn heading(text: &str) -> Block {
    Block::header(1, Attr::default(), words(text))
}

fn page(id: &str, blocks: Vec<Block>) -> Block {
    let style = ("style".into(), "break-before: page".into());
    Block::div(Attr::new(id, vec![id.into()], vec![style]), blocks)
}

fn student_table(fields: &[String]) -> Block {
    let rows = fields
        .iter()
        .map(|field| vec![text_cell(field), Vec::new()]);
    let mut block = table(Vec::new(), rows.collect());
    if let Block::Table(table) = &mut block {
        let widths = [NAME_WIDTH, 1.0 - NAME_WIDTH];
        for (column, width) in table.col_specs.iter_mut().zip(widths) {
            column.width = ColWidth::ColWidth(width);
        }
    }
    with_row_heads(block)
}

fn write_questions(
    quiz: &Quiz,
    markdown: &mut Markdown,
    doc: &mut DocumentWriter<'_>,
) -> Result<(), Failure> {
    let has_text = |question: &Question| {
        question.text.is_some() || question.choices.iter().any(|choice| !choice.is_empty())
    };
    if !quiz.questions().any(has_text) {
        return Ok(());
    }
    let shows_points = quiz
        .questions()
        .any(|question| question.points != Points::ONE);
    let mut number = 1;
    for section in &quiz.sections {
        if let Some(title) = &section.title {
            doc.block(&heading(title))?;
        }
        let items = section
            .questions
            .iter()
            .map(|question| item(question, shows_points, markdown))
            .collect::<Result<Vec<_>, _>>()?;
        let style = (number, ListNumberStyle::Decimal);
        number += items.len() as i64;
        if !items.is_empty() {
            doc.block(&list(style, items))?;
        }
    }
    Ok(())
}

fn list((start, style): (i64, ListNumberStyle), items: Vec<Vec<Block>>) -> Block {
    let attributes = ListAttributes {
        start,
        style,
        delim: ListNumberDelim::Period,
    };
    Block::ordered_list(attributes, items)
}

fn item(
    question: &Question,
    shows_points: bool,
    markdown: &mut Markdown,
) -> Result<Vec<Block>, Failure> {
    let text = question.text.as_deref();
    let mut blocks = text.map_or(Ok(Vec::new()), |text| markdown.blocks(text))?;
    if shows_points && question.answer.is_some() {
        let unit = if question.points == Points::ONE {
            "point"
        } else {
            "points"
        };
        let points = format!("({} {unit})", question.points);
        match blocks.last_mut() {
            Some(Block::Para(inlines)) => {
                inlines.push(Inline::Space);
                push_words(inlines, &points);
            }
            _ => blocks.push(Block::Para(words(&points))),
        }
    }
    if question.choices.iter().any(|choice| !choice.is_empty()) {
        let choices = question.choices.iter();
        let choices = choices.map(|choice| Ok(vec![Block::Plain(markdown.line(choice)?)]));
        let choices = choices.collect::<Result<_, Failure>>()?;
        blocks.push(list((1, ListNumberStyle::UpperAlpha), choices));
    }
    Ok(blocks)
}

fn bubble(index: usize) -> Vec<Block> {
    let bubble = char::from_u32('Ⓐ' as u32 + index as u32).unwrap_or_default();
    text_cell(bubble.encode_utf8(&mut [0; 4]))
}

fn answer_sheet(quiz: &Quiz) -> Block {
    let columns = quiz.questions().map(|question| question.choices.len());
    let letters = (0..columns.max().unwrap_or(0)).filter_map(letter);
    let mut head = vec![text_cell("Question")];
    head.extend(letters.map(|letter| text_cell(letter.encode_utf8(&mut [0; 4]))));
    let rows = quiz.questions().zip(1..).map(|(question, number)| {
        let mut row = vec![number_cell(number)];
        row.extend((0..question.choices.len()).map(bubble));
        row
    });
    let mut block = table(head, rows.collect());
    if let Block::Table(table) = &mut block {
        for column in &mut table.col_specs {
            column.align = Alignment::AlignCenter;
        }
    }
    with_row_heads(block)
}

fn number_cell(number: usize) -> Vec<Block> {
    text_cell(&number.to_string())
}

/// Makes the first cell of each row a header, which a screen reader says
/// before the other cells.
fn with_row_heads(mut block: Block) -> Block {
    if let Block::Table(table) = &mut block {
        for body in &mut table.bodies {
            body.row_head_columns = 1;
        }
    }
    block
}

fn answer_key(quiz: &Quiz, markdown: &mut Markdown) -> Result<Block, Failure> {
    let has_explanation = quiz
        .questions()
        .any(|question| question.explanation.is_some());
    let mut head = vec!["Question", "Answer", "Points"];
    if has_explanation {
        head.push("Explanation");
    }
    let row = |(question, number): (&Question, usize)| {
        let (answer, points) = match question.answer {
            Some(answer) => (answer.to_string(), question.points.to_string()),
            None => ("not scored".into(), String::new()),
        };
        let mut row = vec![number_cell(number), text_cell(&answer), text_cell(&points)];
        if let Some(explanation) = &question.explanation {
            let mut blocks = markdown.blocks(explanation)?;
            if let [Block::Para(inlines)] = blocks.as_mut_slice() {
                blocks = vec![Block::Plain(std::mem::take(inlines))];
            }
            row.push(blocks);
        }
        Ok(row)
    };
    let rows = quiz.questions().zip(1..).map(row);
    let rows = rows.collect::<Result<_, Failure>>()?;
    let head = head.into_iter().map(text_cell).collect();
    Ok(with_row_heads(table(head, rows)))
}
