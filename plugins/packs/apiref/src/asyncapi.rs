//! AsyncAPI 2 and 3 documents.
//!
//! In version 2, a channel holds its operations. In version 3, an operation
//! refers to its channel.

use std::borrow::Cow;

use weavon_ast::Inline;
use weavon_plugin_kit::doc::{concat, copy, push_words, words};
use weavon_plugin_kit::json::JsonValue;
use weavon_plugin_kit::work::{collect, push};
use weavon_plugin_sdk::{Failure, Output, fueled};

use crate::page::{
    Page, anchor, cell, code, code_cell, extend, extend_facts, join, link, push_fact,
};
use crate::schema::{NameSet, Schemas, entries, items, reference_name, shown, text};
use crate::{Rows, info};

pub(crate) fn is_supported(root: JsonValue<'_>) -> bool {
    root.lookup("asyncapi")
        .map(shown)
        .is_some_and(|version| version.starts_with("2.") || version.starts_with("3."))
}

pub(crate) fn write(root: JsonValue<'_>, output: &mut Output) -> Result<(), Failure> {
    let mut page = info::start(root, ("asyncapi", "AsyncAPI"), output)?;
    let writer = Writer::new(root);
    writer.write_servers(&mut page)?;
    info::write_security_schemes(&mut page, &writer.schemas, root)?;
    writer.write_channels(&mut page)?;
    writer.write_operations(&mut page)?;
    writer.write_shared_messages(&mut page)?;
    writer.schemas.write_all(&mut page)?;
    page.finish()
}

struct Message<'t> {
    name: Cow<'t, str>,
    value: JsonValue<'t>,
    is_shared: bool,
}

struct Writer<'t> {
    root: JsonValue<'t>,
    schemas: Schemas<'t>,
    shared: NameSet<'t>,
}

impl<'t> Writer<'t> {
    fn new(root: JsonValue<'t>) -> Self {
        let components = root.lookup("components");
        let messages = components.into_iter().flat_map(|c| entries(c, "messages"));
        Writer {
            root,
            schemas: Schemas::new(root),
            shared: NameSet::new(messages.map(|(name, _)| name)),
        }
    }

    fn write_servers(&self, page: &mut Page<'_>) -> Result<(), Failure> {
        let mut rows = Rows::default();
        for (name, server) in entries(self.root, "servers") {
            let server = self.schemas.resolve(server);
            let address = match text(server, "url") {
                "" => concat(&[text(server, "host"), text(server, "pathname")]),
                url => copy(url),
            };
            let mut protocol = words(text(server, "protocol"));
            if let Some(version) = server.lookup("protocolVersion") {
                push_words(&mut protocol, " ");
                push_words(&mut protocol, &shown(version));
            }
            let security = server.lookup("security");
            let security = security.map_or_else(Vec::new, info::authorization);
            let description = page.description(text(server, "description"), security)?;
            let row = [
                code_cell(name),
                code_cell(&address),
                cell(protocol),
                description,
            ];
            push(&mut rows, row)?;
        }
        if rows.is_empty() {
            return Ok(());
        }
        page.section(1, "Servers")?;
        page.table(["Name", "Address", "Protocol", "Description"], rows)
    }

    fn write_channels(&self, page: &mut Page<'_>) -> Result<(), Failure> {
        for (index, (name, channel)) in entries(self.root, "channels").enumerate() {
            if index == 0 {
                page.section(1, "Channels")?;
            }
            let channel = self.schemas.resolve(channel);
            let title = text(channel, "title");
            let address = match text(channel, "address") {
                "" => name,
                address => address,
            };
            if title.is_empty() {
                page.heading(2, &anchor("channel", name), vec![code(address)])?;
            } else {
                page.heading(2, &anchor("channel", name), words(title))?;
                page.para(vec![code(address)])?;
            }
            page.describe(text(channel, "summary"), 2)?;
            page.describe(text(channel, "description"), 2)?;
            self.write_parameters(page, channel)?;
            for (action, title) in [("publish", "Publish"), ("subscribe", "Subscribe")] {
                if let Some(operation) = channel.lookup(action) {
                    self.write_channel_operation(page, operation, title)?;
                }
            }
            let messages = entries(channel, "messages");
            let messages = messages.map(|(name, value)| self.message(Cow::Borrowed(name), value));
            self.write_messages(page, collect(messages.map(Ok))?, 3)?;
        }
        Ok(())
    }

    fn write_parameters(&self, page: &mut Page<'_>, channel: JsonValue<'t>) -> Result<(), Failure> {
        let mut rows = Rows::default();
        for (name, parameter) in entries(channel, "parameters") {
            let parameter = self.schemas.resolve(parameter);
            let schema = parameter.lookup("schema");
            let facts = self.schemas.facts(schema.unwrap_or(parameter));
            let description = page.description(text(parameter, "description"), facts)?;
            let row = [
                code_cell(name),
                cell(schema.map(|s| self.schemas.type_of(s)).unwrap_or_default()),
                description,
            ];
            push(&mut rows, row)?;
        }
        page.table(["Parameter", "Type", "Description"], rows)
    }

    fn write_channel_operation(
        &self,
        page: &mut Page<'_>,
        operation: JsonValue<'t>,
        title: &str,
    ) -> Result<(), Failure> {
        let mut heading = words(title);
        let name = text(operation, "operationId");
        let id = if name.is_empty() {
            String::new()
        } else {
            heading.extend([Inline::Space, code(name)]);
            anchor("operation", name)
        };
        page.heading(3, &id, heading)?;
        page.describe(text(operation, "summary"), 3)?;
        page.describe(text(operation, "description"), 3)?;
        let Some(message) = operation.lookup("message") else {
            return Ok(());
        };
        let messages: Vec<_> = if message.lookup("oneOf").is_some() {
            items(message, "oneOf").collect()
        } else {
            vec![message]
        };
        let messages = messages.into_iter().map(|value| {
            let name = match text(value, "name") {
                "" => text(value, "messageId"),
                name => name,
            };
            Ok(self.message(Cow::Borrowed(name), value))
        });
        self.write_messages(page, collect(messages)?, 4)
    }

    fn message(&self, name: Cow<'t, str>, value: JsonValue<'t>) -> Message<'t> {
        let (reference, value) = self.schemas.resolve_named(value);
        let name = reference.map_or(name, reference_name);
        Message {
            is_shared: reference.is_some() && self.shared.contains(&name),
            name,
            value,
        }
    }

    fn write_messages(
        &self,
        page: &mut Page<'_>,
        messages: Vec<Message<'t>>,
        level: i64,
    ) -> Result<(), Failure> {
        let shared = fueled(&messages).filter(|message| message.is_shared);
        let mut links = shared.map(|m| vec![message_link(&m.name)]).peekable();
        if links.peek().is_some() {
            page.para(label("Messages", join(links, ", ")))?;
        }
        for message in fueled(&messages).filter(|message| !message.is_shared) {
            self.write_message(page, &message.name, message.value, level)?;
        }
        Ok(())
    }

    fn write_message(
        &self,
        page: &mut Page<'_>,
        name: &str,
        message: JsonValue<'t>,
        level: i64,
    ) -> Result<(), Failure> {
        let title = match text(message, "title") {
            "" if name.is_empty() => words("Message"),
            "" => words(name),
            title => words(title),
        };
        let id = if name.is_empty() {
            String::new()
        } else {
            anchor("message", name)
        };
        page.heading(level, &id, title)?;
        page.describe(text(message, "summary"), level)?;
        page.describe(text(message, "description"), level)?;
        let content_type = match text(message, "contentType") {
            "" => text(self.root, "defaultContentType"),
            content_type => content_type,
        };
        let mut facts = Vec::new();
        if !content_type.is_empty() {
            push_fact(&mut facts, "Content type", content_type);
        }
        if let Some(correlation) = message.lookup("correlationId") {
            let location = text(self.schemas.resolve(correlation), "location");
            push_fact(&mut facts, "Correlation identifier", location);
        }
        page.para(facts)?;
        let traits = items(message, "traits").map(|value| self.schemas.resolve(value));
        for owner in [message].into_iter().chain(traits) {
            if let Some(headers) = owner.lookup("headers") {
                self.write_content(page, "Headers", headers, "")?;
            }
        }
        if let Some(payload) = message.lookup("payload") {
            self.write_content(page, "Payload", payload, text(message, "schemaFormat"))?;
        }
        for example in items(message, "examples") {
            let Some(payload) = example.lookup("payload") else {
                continue;
            };
            let mut line = words("Example");
            let name = text(example, "name");
            if !name.is_empty() {
                line.extend([Inline::Space, code(name)]);
            }
            push_words(&mut line, ".");
            page.para(line)?;
            write_json(page, payload)?;
        }
        Ok(())
    }

    fn write_content(
        &self,
        page: &mut Page<'_>,
        name: &str,
        value: JsonValue<'t>,
        format: &str,
    ) -> Result<(), Failure> {
        let (format, schema) = match value.lookup("schemaFormat") {
            Some(format) => (
                format.as_str().unwrap_or_default(),
                value.lookup("schema").unwrap_or(value),
            ),
            None => (format, value),
        };
        let is_json_schema = format.is_empty()
            || ["schema+json", "schema+yaml", "asyncapi", "openapi"]
                .iter()
                .any(|known| format.contains(known));
        if !is_json_schema {
            page.para(label(name, vec![code(format)]))?;
            return match schema.as_str() {
                Some(source) => page.code_block("text", source),
                None => write_json(page, schema),
            };
        }
        let mut line = label(name, self.schemas.type_of(schema));
        let facts = self.schemas.facts(schema);
        extend_facts(&mut line, facts);
        page.para(line)?;
        page.describe(text(schema, "description"), 4)?;
        self.schemas.write_fields(page, schema)
    }

    fn write_operations(&self, page: &mut Page<'_>) -> Result<(), Failure> {
        for (index, (name, operation)) in entries(self.root, "operations").enumerate() {
            if index == 0 {
                page.section(1, "Operations")?;
            }
            let operation = self.schemas.resolve(operation);
            let title = match text(operation, "title") {
                "" => vec![code(name)],
                title => words(title),
            };
            page.heading(2, &anchor("operation", name), title)?;
            page.describe(text(operation, "summary"), 2)?;
            page.describe(text(operation, "description"), 2)?;
            let mut facts = Vec::new();
            push_fact(&mut facts, "Action", text(operation, "action"));
            page.para(facts)?;
            self.write_exchange(page, operation, "Channel", "Messages")?;
            if let Some(reply) = operation.lookup("reply") {
                let reply = self.schemas.resolve(reply);
                self.write_exchange(page, reply, "Reply channel", "Reply messages")?;
            }
        }
        Ok(())
    }

    fn write_exchange(
        &self,
        page: &mut Page<'_>,
        value: JsonValue<'t>,
        channel_label: &str,
        messages_label: &str,
    ) -> Result<(), Failure> {
        let reference = value.lookup("channel").map(|channel| text(channel, "$ref"));
        if let Some(reference) = reference.filter(|reference| !reference.is_empty()) {
            let name = reference_name(reference);
            let channel = link(&name, &anchor("channel", &name));
            page.para(label(channel_label, vec![channel]))?;
        }
        let messages = items(value, "messages")
            .map(|value| self.message(Cow::Borrowed(""), value))
            .filter(|message| !message.name.is_empty())
            .map(|message| vec![message_link(&message.name)]);
        let mut messages = messages.peekable();
        if messages.peek().is_none() {
            return Ok(());
        }
        page.para(label(messages_label, join(messages, ", ")))
    }

    fn write_shared_messages(&self, page: &mut Page<'_>) -> Result<(), Failure> {
        let Some(components) = self.root.lookup("components") else {
            return Ok(());
        };
        for (index, (name, value)) in entries(components, "messages").enumerate() {
            if index == 0 {
                page.section(1, "Messages")?;
            }
            self.write_message(page, name, self.schemas.resolve(value), 2)?;
        }
        Ok(())
    }
}

fn message_link(name: &str) -> Inline {
    link(name, &anchor("message", name))
}

fn label(name: &str, value: Vec<Inline>) -> Vec<Inline> {
    let mut line = words(name);
    line.push(Inline::Space);
    extend(&mut line, value);
    push_words(&mut line, ".");
    line
}

fn write_json(page: &mut Page<'_>, value: JsonValue<'_>) -> Result<(), Failure> {
    page.code_block("json", &value.to_json(2))
}
