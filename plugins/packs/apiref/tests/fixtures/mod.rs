#![allow(dead_code, reason = "each test program uses a part of the fixtures")]

pub(crate) struct Fixture {
    pub(crate) name: &'static str,
    pub(crate) input: &'static str,
    pub(crate) outline: &'static str,
}

macro_rules! fixture {
    ($name:literal) => {
        Fixture {
            name: $name,
            input: include_str!($name),
            outline: include_str!(concat!($name, ".txt")),
        }
    };
}

pub(crate) const OPENAPI_YAML: &str = include_str!("openapi.yaml");
pub(crate) const ASYNCAPI_2_YAML: &str = include_str!("asyncapi-2.yaml");

pub(crate) const FIXTURES: [Fixture; 10] = [
    fixture!("openapi.yaml"),
    fixture!("openapi.json"),
    fixture!("asyncapi-2.yaml"),
    fixture!("asyncapi-3.json"),
    fixture!("schema.graphql"),
    fixture!("service.proto"),
    fixture!("legacy.proto"),
    fixture!("postgresql.sql"),
    fixture!("mysql.sql"),
    fixture!("sqlserver.sql"),
];

pub(crate) fn large_openapi(count: usize) -> String {
    let mut paths = String::new();
    let mut schemas = String::new();
    for index in 0..count {
        paths.push_str(&format!(
            "  /items{index}/{{id}}:
    get:
      summary: Read item {index}
      description: Gives the item with the identifier in the path.
      parameters:
        - {{name: id, in: path, required: true, schema: {{type: string}}}}
      responses:
        '200':
          description: The item.
          content:
            application/json:
              schema: {{$ref: '#/components/schemas/Item{index}'}}
"
        ));
        schemas.push_str(&format!(
            "    Item{index}:
      type: object
      required: [id]
      properties:
        id: {{type: string, description: The identifier of the item.}}
        size: {{type: integer, minimum: 0, description: The size of the item.}}
"
        ));
    }
    format!(
        "openapi: 3.1.0
info: {{title: Items, version: '1'}}
paths:
{paths}components:
  schemas:
{schemas}"
    )
}

pub(crate) fn deep_openapi(depth: usize) -> String {
    let open = r#"{"type":"object","properties":{"a":"#.repeat(depth);
    let close = "}}".repeat(depth);
    format!(
        r#"{{"openapi":"3.1.0","info":{{}},"components":{{"schemas":{{"Deep":{open}{{}}{close}}}}}}}"#
    )
}

pub(crate) fn deep_proto(depth: usize) -> String {
    format!(
        "syntax = \"proto3\"; {}{}",
        "message A { ".repeat(depth),
        "}".repeat(depth)
    )
}

pub(crate) fn wide_table(count: usize) -> String {
    let columns: Vec<_> = (0..count).map(|index| format!("c{index} int")).collect();
    format!("CREATE TABLE t ({});", columns.join(","))
}
