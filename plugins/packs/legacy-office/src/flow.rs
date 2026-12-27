use weavon_ast::{Attr, Block, Inline, ListAttributes, ListNumberDelim, ListNumberStyle};
use weavon_plugin_kit::work::{Kept, add};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Marker {
    Bullet,
    Number(ListNumberStyle, ListNumberDelim),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Item {
    pub(crate) list: u32,
    pub(crate) level: u8,
    pub(crate) marker: Marker,
    pub(crate) number: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Role {
    Body,
    Heading(u8),
    Quote,
    Item(Item),
}

#[derive(Debug)]
struct OpenList {
    first: Item,
    items: Kept<Vec<Vec<Block>>>,
}

impl OpenList {
    fn into_block(self) -> Block {
        let items = Kept::into_inner(self.items);
        match self.first.marker {
            Marker::Bullet => Block::BulletList(items),
            Marker::Number(style, delim) => Block::ordered_list(
                ListAttributes {
                    start: self.first.number,
                    style,
                    delim,
                },
                items,
            ),
        }
    }
}

#[derive(Debug, Default)]
pub(crate) struct Flow {
    blocks: Kept<Vec<Block>>,
    lists: Vec<OpenList>,
}

impl Flow {
    pub(crate) fn paragraph(&mut self, role: Role, inlines: Vec<Inline>) {
        if inlines.is_empty() {
            return;
        }
        match role {
            Role::Item(item) => self.item(item, inlines),
            Role::Body => self.block(Block::Para(inlines)),
            Role::Heading(level) => {
                self.block(Block::header(level.into(), Attr::default(), inlines));
            }
            Role::Quote => {
                self.close_lists(0);
                match self.blocks.last_mut() {
                    Some(Block::BlockQuote(quote)) => add(quote, Block::Para(inlines)),
                    _ => add(
                        &mut self.blocks,
                        Block::BlockQuote(vec![Block::Para(inlines)]),
                    ),
                }
            }
        }
    }

    pub(crate) fn block(&mut self, block: Block) {
        self.close_lists(0);
        add(&mut self.blocks, block);
    }

    fn item(&mut self, item: Item, inlines: Vec<Inline>) {
        let continues = |open: &OpenList| {
            open.first.level < item.level
                || (open.first.level == item.level
                    && open.first.list == item.list
                    && open.first.marker == item.marker)
        };
        let kept = self.lists.iter().take_while(|open| continues(open)).count();
        self.close_lists(kept);
        let content = vec![Block::Plain(inlines)];
        match self.lists.last_mut() {
            Some(open) if open.first.level == item.level => add(&mut open.items, content),
            _ => self.lists.push(OpenList {
                first: item,
                items: Kept::new(vec![content]),
            }),
        }
    }

    fn close_lists(&mut self, kept: usize) {
        while self.lists.len() > kept
            && let Some(list) = self.lists.pop()
        {
            let block = list.into_block();
            let parent = self.lists.last_mut().and_then(|open| open.items.last_mut());
            add(parent.unwrap_or(&mut self.blocks), block);
        }
    }

    pub(crate) fn take_complete(&mut self) -> impl Iterator<Item = Block> + '_ {
        let open = matches!(self.blocks.last(), Some(Block::BlockQuote(_)));
        let complete = self.blocks.len() - usize::from(open);
        self.blocks.drain(..complete)
    }

    pub(crate) fn finish(mut self) -> Vec<Block> {
        self.close_lists(0);
        Kept::into_inner(self.blocks)
    }
}

pub(crate) fn cell_content(mut blocks: Vec<Block>) -> Vec<Block> {
    if let [block @ Block::Para(_)] = blocks.as_mut_slice()
        && let Block::Para(inlines) = block
    {
        *block = Block::Plain(std::mem::take(inlines));
    }
    blocks
}
