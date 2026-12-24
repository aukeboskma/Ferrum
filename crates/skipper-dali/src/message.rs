//! The text messages of the router: `>V:1,C:152,@1.1.2.15#` asks, `?V:1,C:152,@1.1.2.15=25#`
//! answers, `!…=11#` refuses. A long answer comes in parts that end with `$`.

use crate::address::{Lamp, Target};
use bytes::{Buf, BytesMut};

/// Command numbers.
pub mod command {
    pub const RECALL_SCENE: u16 = 11;
    pub const GROUP_LEVEL: u16 = 13;
    pub const LAMP_LEVEL: u16 = 14;
    pub const LAST_SCENE: u16 = 103;
    pub const GROUP_NAME: u16 = 105;
    pub const STATE: u16 = 110;
    pub const LEVEL: u16 = 152;
    pub const LAMP_POWER: u16 = 160;
    pub const GROUP_POWER: u16 = 161;
    pub const MEMBERS: u16 = 164;
    pub const GROUPS: u16 = 165;
    pub const SCENE_NAMES: u16 = 166;
    pub const PROTOCOL: u16 = 191;
}

/// The commands that came with version 2 of the protocol.
fn version(command: u16) -> u8 {
    1 + u8::from(matches!(command, 164..=167))
}

/// What a message is about. An answer repeats it, and answers can come in any order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Topic {
    pub command: u16,
    pub target: Option<Target>,
    pub block: Option<u8>,
}

impl Topic {
    pub fn new(command: u16) -> Topic {
        Topic {
            command,
            target: None,
            block: None,
        }
    }

    pub fn of(command: u16, target: Target) -> Topic {
        Topic {
            target: Some(target),
            ..Topic::new(command)
        }
    }

    /// The text to send. `extra` are parameters that the answer need not repeat.
    pub fn text(&self, extra: &str) -> String {
        let mut s = format!(">V:{},C:{}", version(self.command), self.command);
        if let Some(Target::Group(g)) = self.target {
            s += &format!(",G:{g}");
        }
        if let Some(b) = self.block {
            s += &format!(",B:{b}");
        }
        s += extra;
        if let Some(Target::Lamp(l)) = self.target {
            s += &format!(",@{l}");
        }
        s + "#"
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// Something was switched, by a panel for example. Only when the router is set to
    /// tell this.
    Command,
    Reply,
    Error,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Message {
    pub kind: Kind,
    pub topic: Topic,
    /// Fade time in 0.01 s.
    pub fade: Option<u32>,
    /// What comes after `=`.
    pub data: String,
}

impl Message {
    /// Without the end character. `None` when it is not a message.
    pub fn parse(text: &str) -> Option<Message> {
        let kind = match text.chars().next()? {
            '>' | '<' => Kind::Command,
            '?' => Kind::Reply,
            '!' => Kind::Error,
            _ => return None,
        };
        let (head, data) = text[1..].split_once('=').unwrap_or((&text[1..], ""));
        let (mut command, mut group, mut lamp, mut block, mut fade) =
            (None, None, None, None, None);
        // Some answers have no comma before the address.
        for p in head.replace('@', ",@").split(',') {
            if let Some(address) = p.strip_prefix('@') {
                lamp = Lamp::parse(address.trim_start_matches(':'));
            }
            match p.split_once(':') {
                Some(("C", v)) => command = v.trim().parse().ok(),
                Some(("G", v)) => group = v.trim().parse().ok(),
                Some(("B", v)) => block = v.trim().parse().ok(),
                Some(("F", v)) => fade = v.trim().parse().ok(),
                _ => {}
            }
        }
        Some(Message {
            kind,
            topic: Topic {
                command: command?,
                target: group.map(Target::Group).or(lamp.map(Target::Lamp)),
                block,
            },
            fade,
            data: data.to_string(),
        })
    }
}

/// Takes the messages out of the bytes that come in.
#[derive(Default)]
pub struct Reader {
    /// First parts of an answer that is not complete.
    partial: Option<Message>,
}

impl Reader {
    /// The next complete message in `buf`; what is left waits for more bytes.
    pub fn next(&mut self, buf: &mut BytesMut) -> Option<Message> {
        while let Some(end) = buf.iter().position(|b| matches!(b, b'#' | b'$')) {
            let more = buf[end] == b'$';
            let piece = buf.split_to(end);
            buf.advance(1);
            // Names are in the Windows character set; its letters are those of Latin-1.
            let text: String = piece.iter().map(|b| char::from(*b)).collect();
            let text = text.trim_start_matches(['\r', '\n', '\0']);
            let m = match (Message::parse(text), self.partial.take()) {
                (Some(m), Some(mut p)) if m.kind == p.kind && m.topic == p.topic => {
                    p.data += &m.data;
                    p
                }
                // Something else came between the parts.
                (Some(m), Some(p)) if !more => {
                    self.partial = Some(p);
                    m
                }
                (Some(m), _) => m,
                (None, Some(mut p)) => {
                    p.data += text;
                    p
                }
                // The rest of a name with an end character in it.
                (None, None) => continue,
            };
            if more {
                self.partial = Some(m);
            } else {
                return Some(m);
            }
        }
        None
    }
}

/// Why the router refused.
pub fn error_text(code: u32) -> &'static str {
    match code {
        1 => "invalid group",
        2 => "invalid cluster",
        3 => "invalid router",
        4 => "invalid subnet",
        5 | 6 => "invalid device",
        7 => "invalid block",
        8 => "invalid scene",
        9 => "this cluster does not exist",
        10 => "this router does not exist",
        11 => "this device does not exist",
        12 => "this device does not have that",
        15 => "the router does not know this command",
        18 => "the router speaks another version",
        _ => "the router does not accept the message",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(bytes: &[u8]) -> Vec<Message> {
        let (mut r, mut buf) = (Reader::default(), BytesMut::new());
        // One byte at a time: a message can be cut anywhere.
        bytes
            .iter()
            .filter_map(|b| {
                buf.extend([*b]);
                r.next(&mut buf)
            })
            .collect()
    }

    #[test]
    fn writes_as_in_the_manual() {
        let lamp = Lamp::parse("1.2.3.4").map(Target::Lamp);
        let t = Topic {
            target: lamp,
            ..Topic::new(command::LAMP_LEVEL)
        };
        assert_eq!(t.text(",L:60,F:9000"), ">V:1,C:14,L:60,F:9000,@1.2.3.4#");
        let t = Topic {
            block: Some(2),
            ..Topic::of(command::LAST_SCENE, Target::Group(5))
        };
        assert_eq!(t.text(""), ">V:1,C:103,G:5,B:2#");
        assert_eq!(Topic::new(command::GROUPS).text(""), ">V:2,C:165#");
    }

    #[test]
    fn reads_answers_errors_and_commands() {
        let m =
            read(b"?V:1,C:152,@1.1.2.15=25#!V:1,C:104,@:2.2.1.1=11#>V:1,C:11,G:17,B:2,S:5,F:90#");
        assert_eq!(m.len(), 3);
        assert_eq!((m[0].kind, m[0].data.as_str()), (Kind::Reply, "25"));
        assert_eq!(m[0].topic.target, Lamp::parse("1.1.2.15").map(Target::Lamp));
        assert_eq!((m[1].kind, m[1].data.as_str()), (Kind::Error, "11"));
        assert_eq!(m[1].topic.target, Lamp::parse("2.2.1.1").map(Target::Lamp));
        assert_eq!((m[2].kind, m[2].fade), (Kind::Command, Some(90)));
        let m = read(b"?V:2,C:167@1.1.1.4=100,75#");
        assert_eq!(m[0].topic.target, Lamp::parse("1.1.1.4").map(Target::Lamp));
    }

    #[test]
    fn puts_parts_together() {
        for text in [
            "?V:2,C:165=1,2,$3,4#",
            "?V:2,C:165=1,2,$?V:2,C:165=3,4#",
            "?V:2,C:165=1,2,$>V:1,C:11,G:1,B:1,S:1#?V:2,C:165=3,4#",
        ] {
            let m = read(text.as_bytes());
            assert_eq!(m.last().map(|m| m.data.as_str()), Some("1,2,3,4"), "{text}");
        }
    }

    #[test]
    fn names() {
        let m = read(b"?V:1,C:105,G:5=Hal #1 = caf\xe9#?V:1,C:105,G:6=Hal 2#");
        assert_eq!(m.len(), 2, "{m:?}");
        assert_eq!(m[0].data, "Hal ");
        assert_eq!(m[1].data, "Hal 2");
        assert_eq!(read(b"?V:1,C:105,G:5=caf\xe9#")[0].data, "caf\u{e9}");
    }
}
