### Added

- Give each paragraph of a Word file its own font in a PDF. Weavon takes the font that the file names when it is installed, then an open font with the same widths, and then the core font at the size that gives the text the width of the named font. The PDF had one font for all the text, so its lines and pages broke at other places than in Word.

### Fixed

- Move a tall line or formula to the next page when the floats of a page leave no room for it. The line covered the bottom margin of the PDF page.
- Show only the cropped part of a Word picture in the body, the headers and the footers of a PDF. The page had the full picture in the box of the crop.
- Put a Word table at the start, in the centre or at the end of the text in a PDF, with its indent and its own width. Each table was at the start margin, and a table wider than the text became narrower.
- Move a tab in a Word header or footer to the next default tab stop in a PDF when the paragraph has no tab stops. The tab went to the centre. A tab character in the text of a Word file is now a tab and not a space.
- Give each section of a Word file its own page size and side margins in a PDF. All pages had the page size and the side margins of the first section, so a landscape section was on portrait pages. An option or a style sheet that sets the page still applies to all pages.
- Keep the font, the alignment and the border of a Word paragraph that has a bottom border in a PDF. The PDF drew a grey rule after the text and used the default format. Paragraphs with the same borders now share one box with the empty paragraphs between them, as in Word.
- Put a Word paragraph with a negative indent into the page margin in a PDF. The text started at the margin.
- Give a Word picture the alignment of its paragraph in a PDF, and give a floating picture its own horizontal place. Each picture was in the centre.
- Use one HTML auto space between two Word paragraphs in a PDF, and none between two list items. The PDF had two of them.
