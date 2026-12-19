### Changed

- On a screen 800 pixels wide or less, the sidebar of a `weavon build` HTML book is a sticky bar at the top of the page. The book title, the author, the search box and the table of contents fold into a `<details>` element, and a link in the open list closes it again. On a wider screen the sidebar does not change. Without JavaScript the sidebar stays open. The label of the bar is the `toc-title` metadata, or the `Contents` label of the book language.

### Fixed

- A `weavon build` HTML book on a narrow screen no longer loads zoomed out when a code block or an image is wider than the screen.
- A highlighted code block of a `weavon build` HTML book scrolls inside its own background. Before, the code and its background scrolled away together and left an empty area.
