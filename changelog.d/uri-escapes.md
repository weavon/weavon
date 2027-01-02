### Fixed

- Keep the characters U+0085, U+2028 and U+2029 in a URL as Pandoc does. Weavon wrote a percent escape for each of them.
- Refuse `%+1` in a query of the HTTP API as an invalid percent escape. The server read it as the byte 1.
