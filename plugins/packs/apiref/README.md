# The apiref plugin

The `apiref` plugin turns the definition of an interface into a reference document. It reads OpenAPI, AsyncAPI, GraphQL, Protocol Buffers, and SQL definitions, and writes Pandoc JSON through the plugin interface `weavon-plugin-1`. The module is `apiref.wasm`, and a signed pack (ADR 0013) holds it with `plugin.json`. The `weavon` program does not contain the plugin.

## Build and test

Run these commands from the repository root.

```sh
cargo build --manifest-path plugins/packs/Cargo.toml --target wasm32-unknown-unknown --release -p weavon-plugin-apiref
cargo test --manifest-path plugins/packs/Cargo.toml -p weavon-plugin-apiref
```

The module is `plugins/packs/target/wasm32-unknown-unknown/release/apiref.wasm`. The tests in `tests/wasm.rs` build the release module and run it in `weavon_wasm_filter` with `PluginLimits::restricted()`. The tests in `src/tests/` run the plugin on the host. Each input file in `tests/fixtures/` has the outline of its output in a `.txt` file with the same name.

The fuzz target `apiref_read` runs with `scripts/fuzz.sh plugins/packs/apiref apiref_read`.

## Formats

The interface gives no format name to the module, so the module finds the format from the first words of the text.

| Format | Extensions | Recognised by |
| --- | --- | --- |
| `openapi` | `yaml`, `yml` | the key `openapi` with a version 3 value, in JSON or YAML |
| `asyncapi` | none | the key `asyncapi` with a version 2 or 3 value, in JSON or YAML |
| `graphql` | `graphql`, `graphqls`, `gql` | a definition of the GraphQL schema definition language |
| `protobuf` | `proto` | a statement of `proto2` or `proto3` |
| `sql` | `sql`, `ddl` | an SQL statement |

`weavon` uses the last extension of a file name. An AsyncAPI document with the extension `yaml` works, because the module finds the format from the content. The extension `json` belongs to the reader of Pandoc JSON, so select the format by name for a JSON document.

```sh
weavon -f openapi orders.openapi.json -o orders.html
```

The text is UTF-8, or UTF-16 or UTF-32 with a byte order mark.

## Output

Each definition has a heading with an identifier, for example `schema-Order` or `table-public.orders`. Each use of the definition is a link to that heading. A table leaves out a column that has no content. A description in OpenAPI, AsyncAPI, or GraphQL is GitHub Flavored Markdown, and the plugin reads the comments of Protocol Buffers and SQL in the same way.

| Input | Output |
| --- | --- |
| OpenAPI | the metadata `title` and `version`, the servers, the security schemes, the operations below their tags, the webhooks, and the schemas |
| AsyncAPI | the metadata `title` and `version`, the servers, the security schemes, the channels, the operations, the messages, and the schemas |
| GraphQL | the queries, mutations, and subscriptions, the types by kind, and the directives |
| Protocol Buffers | the metadata `title` with the package name, the imports, the services with their HTTP routes, the messages, the enums, and the extensions |
| SQL | the tables with their columns, constraints, and indexes, the views, and the types |

An operation of OpenAPI shows its parameters, request body, responses, response headers, callbacks, and examples. The table of a schema has one row for each field. A field of an inline object has the path of the field as its name, for example `address.city` or `lines[].sku`.

The SQL reader knows the syntax of `CREATE TABLE`, `CREATE VIEW`, `CREATE INDEX`, `CREATE TYPE`, `CREATE DOMAIN`, `ALTER TABLE ... ADD`, and `COMMENT ON` in PostgreSQL, MySQL, SQLite, SQL Server, and Oracle scripts. It skips each other statement. The description of a table or a column is its `COMMENT`, or else the `--` comment before it or in its line.

## Statuses

The status of `weavon_plugin_run` is 0 for success, or the status of the `Failure`.

| `Failure` | Status | Meaning |
| --- | --- | --- |
| `UnknownFormat` | 1 | The input is in no format of the plugin, for example a Swagger 2.0 document. |
| `Malformed` | 2 | The input breaks a rule of its format. |
| `Limit` | 3 | The input passes a cap of the plugin. |
| `Input` | 4 | The host refused a read. |
| `Output` | 5 | The host refused a write. |

## Caps

An input that passes a cap ends with the failure `Limit`, except where the table names a different result.

| Cap | Constant |
| --- | --- |
| Size of the input | `MAX_INPUT_BYTES` in `src/lib.rs` |
| Values of a JSON or YAML document | `MAX_VALUES` in `src/lib.rs` |
| Tokens and comments of a GraphQL, Protocol Buffers, or SQL text | `MAX_TOKENS` in `src/lib.rs` |
| Blocks and table rows of the output | `MAX_ITEMS` in `src/lib.rs` |
| Descriptions in the output | `MAX_TEXT_BYTES` in `src/lib.rs` |
| Collections in collections of a YAML document | `MAX_DEPTH` in `src/yaml.rs` |
| JSON text of a YAML document, after its aliases | `MAX_JSON_BYTES` in `src/yaml.rs` |
| Messages in messages of Protocol Buffers | `MAX_MESSAGE_DEPTH` in `src/protobuf.rs` |
| Objects in objects of a schema. The table leaves out the deeper fields. | `MAX_SCHEMA_DEPTH` in `src/schema.rs` |
| Callbacks in callbacks. The document leaves out the deeper callbacks. | `MAX_CALLBACK_DEPTH` in `src/openapi.rs` |

## Fuel

The plugin asks the host for its fuel before each step, and a file that needs more fuel than the limit of the host ends with `Limit`. `weavon` sets a limit of 500 million, and `weavon --sandbox` sets the restricted limit of 25 million. The default limit of the Rust library `weavon_wasm_filter` is 50 million. The fuel grows in proportion to the size of the input, because each definition becomes a table row.

| Input | Fuel for each input byte | Restricted limit, 25 million | Library default, 50 million |
| --- | --- | --- | --- |
| OpenAPI in YAML | approximately 570 | 70 operations with 70 schemas | 140 operations with 140 schemas |
| GraphQL | approximately 1,200 | 250 types of three fields | 490 types of three fields |
| Protocol Buffers | approximately 1,150 | 190 messages of three fields | 375 messages of three fields |
| SQL | approximately 1,150 | 155 tables of four columns | 320 tables of four columns |

A description with Markdown marks uses more fuel than a plain description. The release profile builds this module and the shared crates for speed (`opt-level = 3`).

## Not read

- OpenAPI and Swagger documents before version 3, and AsyncAPI documents before version 2.
- References to other files. The document shows the address of the reference.
- The keywords `not`, `if`, `patternProperties`, `dependentSchemas`, and `$defs` of JSON Schema.
- The keys with the prefix `x-`, the `bindings` of AsyncAPI, and the `traits` of its operations.
- YAML mapping keys that are collections or have a tag or an anchor, and the merge key `<<`. The plugin reads only the first document of a YAML stream.
- The operations of a GraphQL client, such as a query or a fragment.
- The options of a Protocol Buffers file, service, message, or method, except `deprecated` and `google.api.http`.
- The functions, triggers, sequences, and rows of an SQL script. `ALTER TABLE` only adds columns, constraints, and keys.
