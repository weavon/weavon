from weavon import Block, Document, parse


def check_types() -> tuple[int, bytes, object, list[Block]]:
    managed = Document.parse(b"# Title")
    count: int = managed.blocks_len()
    pdf: bytes = managed.walk({}).to_pdf()
    title = managed.meta().get("title")
    plain = parse("hello")
    return count, pdf, title, plain.blocks
