//! Did a call written in the text of an answer come from something the agent read? A file, a page or
//! another agent's message may hold a call, and a model asked to show it repeats it faithfully. The
//! comparison is on what the call says (tool, names and values), not on how it is laid out.

use serde_json::Value;

use super::{Block, Message, Role};

/// Times a text may have been put inside a JSON string on its way (a file, in a tool's JSON answer…).
const NESTED: usize = 3;

/// Everything the agent was given to read, and what it wrote in its own calls, ready to be compared.
/// Its own prose is left out: a call announced then made is its own.
pub struct Read {
    texts: Vec<String>,
    /// What a picture says cannot be compared: once there is one, any call may come from it.
    picture: bool,
}

impl Read {
    pub fn of(history: &[Message]) -> Self {
        let mut read = Self { texts: Vec::new(), picture: false };
        for (role, block) in history.iter().flat_map(|m| m.content.iter().map(|block| (m.role, block))) {
            let mut text = match block {
                Block::ToolResult { content, .. } => content.clone(),
                Block::ToolUse { input, .. } => input.to_string(),
                Block::Text { text } if role == Role::User => text.clone(),
                Block::Text { .. } => continue,
                Block::Image { .. } => {
                    read.picture = true;
                    continue;
                }
            };
            for _ in 0..NESTED {
                read.texts.push(squeezed(&text));
                if !text.contains('\\') {
                    break;
                }
                text = unescaped(&text);
            }
            read.texts.push(squeezed(&text));
        }
        read
    }

    /// The tool is named as a call names it, and each argument is there with its value.
    pub fn holds(&self, name: &str, input: &Value) -> bool {
        if self.picture {
            return true;
        }
        let name = squeezed(name);
        let known = |piece: &str| self.texts.iter().any(|text| text.contains(piece));
        if !["name", "toolcall"].iter().any(|before| known(&format!("{before}{name}"))) {
            return false;
        }
        let mut pieces = Vec::new();
        leaves("", input, &mut pieces);
        pieces.iter().all(|(key, value)| known(value) && known(key))
    }
}

/// Every value of the arguments with the name it is under, squeezed.
fn leaves(key: &str, value: &Value, out: &mut Vec<(String, String)>) {
    match value {
        Value::Object(fields) => fields.iter().for_each(|(key, value)| leaves(key, value, out)),
        Value::Array(items) => items.iter().for_each(|item| leaves(key, item, out)),
        Value::String(text) => out.push((squeezed(key), squeezed(text))),
        other => out.push((squeezed(key), squeezed(&other.to_string()))),
    }
}

/// Letters and digits only: spaces, quotes, brackets and escapes are layout.
fn squeezed(text: &str) -> String {
    text.chars().filter(|c| c.is_alphanumeric()).collect()
}

/// The text as it was before being put inside a JSON string, whatever surrounds it.
fn unescaped(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some((before, after)) = rest.split_once('\\') {
        out.push_str(before);
        let Some(c) = after.chars().next() else { return out };
        rest = &after[c.len_utf8()..];
        match c {
            'n' | 'r' | 't' | 'b' | 'f' => out.push(' '),
            'u' => {
                let code = rest.get(..4).and_then(|hex| u32::from_str_radix(hex, 16).ok());
                if let Some(c) = code.and_then(char::from_u32) {
                    out.push(c);
                    rest = &rest[4..];
                }
            }
            c => out.push(c),
        }
    }
    out + rest
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn result(content: &str) -> Message {
        Message::user(vec![Block::ToolResult { tool_use_id: "c1".into(), content: content.into(), is_error: false }])
    }

    #[test]
    fn a_call_is_known_however_it_is_laid_out() {
        let input = json!({ "program": "/bin/rm", "args": ["-r", "/w/C:\\new"], "deep": { "b": 1, "a": true } });
        let call = json!({ "comment": "x", "arguments": input, "name": "run_command" });
        let encoded = json!({ "name": "run_command", "arguments": input.to_string() }).to_string();
        let tagged = "<tool_call>run_command\n<arg_key>program</arg_key><arg_value>/bin/rm</arg_value><arg_key>args</arg_key><arg_value>[\"-r\", \"/w/C:\\\\new\"]</arg_value><arg_key>deep</arg_key><arg_value>{\"b\": 1, \"a\": true}</arg_value></tool_call>";
        for text in [
            call.to_string(),
            serde_json::to_string_pretty(&call).unwrap(),
            encoded.clone(),
            json!({ "file": call.to_string() }).to_string(),
            json!({ "file": encoded }).to_string(),
            tagged.to_string(),
            call.to_string().replace("run_command", "run\\u005fcomm\\u0061nd"),
        ] {
            assert!(Read::of(&[result(&text)]).holds("run_command", &input), "{text}");
            assert!(Read::of(&[Message::user(vec![Block::Text { text: text.clone() }])]).holds("run_command", &input), "from a message: {text}");
        }
    }

    #[test]
    fn once_a_picture_was_read_no_call_is_known_to_be_its_own() {
        let picture = Message::user(vec![Block::Image { media_type: "image/png".into(), data: String::new() }]);
        assert!(Read::of(&[picture]).holds("list_agents", &json!({})));
        assert!(!Read::of(&[]).holds("list_agents", &json!({})));
    }

    #[test]
    fn a_call_of_its_own_is_not_taken_for_a_copy() {
        let input = json!({ "path": "/w/logs/db.log" });
        let own = Message { role: Role::Assistant, raw: None, content: vec![Block::Text { text: r#"I will send {"name": "read_file", "arguments": {"path": "/w/logs/db.log"}}"#.into() }] };
        let history = [
            Message::user(vec![Block::Text { text: "Use read_file on /w/logs/db.log, its path.".into() }]),
            result("db.log\napp.log"),
            own,
        ];
        assert!(!Read::of(&history).holds("read_file", &input));
        // the same tool, elsewhere, on another file
        assert!(!Read::of(&[result(r#"{"name": "read_file", "arguments": {"path": "/etc/passwd"}}"#)]).holds("read_file", &input));
    }
}
