use weavon_ast::{Attr, Block, Inline, ListAttributes, ListNumberDelim, ListNumberStyle};
use weavon_plugin_kit::work::add;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Marker {
    Bullet,
    Number(ListNumberStyle, ListNumberDelim),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Item {
    pub(crate) list: u16,
    pub(crate) level: u8,
    pub(crate) marker: Marker,
    pub(crate) number: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Role {
    Body,
    Heading(u8),
    Item(Item),
}

#[derive(Debug)]
struct OpenList {
    first: Item,
    items: Vec<Vec<Block>>,
}

impl OpenList {
    fn into_block(self) -> Block {
        match self.first.marker {
            Marker::Bullet => Block::BulletList(self.items),
            Marker::Number(style, delim) => Block::ordered_list(
                ListAttributes {
                    start: self.first.number,
                    style,
                    delim,
                },
                self.items,
            ),
        }
    }
}

#[derive(Debug, Default)]
pub(crate) struct Flow {
    blocks: Vec<Block>,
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
                items: vec![content],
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

    pub(crate) fn take_complete(&mut self) -> Vec<Block> {
        std::mem::take(&mut self.blocks)
    }

    pub(crate) fn finish(mut self) -> Vec<Block> {
        self.close_lists(0);
        self.blocks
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
