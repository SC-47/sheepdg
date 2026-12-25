use serde::Deserialize;

use crate::source::content_text;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Row {
    #[serde(rename = "type")]
    pub kind: Option<String>,
    pub session_id: Option<String>,
    pub cwd: Option<String>,
    pub timestamp: Option<String>,
    pub relocated_cwd: Option<String>,
    pub custom_title: Option<String>,
    pub ai_title: Option<String>,
    pub prompt_source: Option<String>,
    #[serde(default, deserialize_with = "optional_object")]
    pub forked_from: Option<ForkedFrom>,
    /// Where a `derived-from` row says the conversation comes from.
    pub sessions: Option<Vec<Origin>>,
    pub is_sidechain: Option<bool>,
    pub is_meta: Option<bool>,
    pub is_compact_summary: Option<bool>,
    pub is_api_error_message: Option<bool>,
    #[serde(default, deserialize_with = "optional_object")]
    pub message: Option<RowMessage>,
}

impl Row {
    pub fn decode(line: &[u8]) -> Option<Self> {
        let line = std::str::from_utf8(line).ok()?;
        // Derived structs also accept positional arrays. Only objects carry fields.
        if let Ok(Object(row)) = serde_json::from_str(line) {
            return Some(row);
        }
        // Older or unusual rows can contain mixed types and repeated keys.
        // Preserve the generic reader's handling of those rows.
        serde_json::from_str(line)
            .ok()
            .map(|value| Self::from_value(&value))
    }

    pub fn from_value(value: &serde_json::Value) -> Self {
        let string = |key: &str| value[key].as_str().map(str::to_owned);
        let boolean = |key: &str| value[key].as_bool();
        Self {
            kind: string("type"),
            session_id: string("sessionId"),
            cwd: string("cwd"),
            timestamp: string("timestamp"),
            relocated_cwd: string("relocatedCwd"),
            custom_title: string("customTitle"),
            ai_title: string("aiTitle"),
            prompt_source: string("promptSource"),
            forked_from: value["forkedFrom"].is_object().then(|| ForkedFrom {
                session_id: value["forkedFrom"]["sessionId"].as_str().map(str::to_owned),
            }),
            sessions: value["sessions"].as_array().map(|origins| {
                let string = |value: &serde_json::Value| value.as_str().map(str::to_owned);
                origins
                    .iter()
                    .map(|origin| Origin {
                        id: string(&origin["id"]),
                        via: string(&origin["via"]),
                    })
                    .collect()
            }),
            is_sidechain: boolean("isSidechain"),
            is_meta: boolean("isMeta"),
            is_compact_summary: boolean("isCompactSummary"),
            is_api_error_message: boolean("isApiErrorMessage"),
            message: content_text(&value["message"]["content"], &["text"]).map(|content| {
                RowMessage {
                    content: Some(Content::Text(content.into_owned())),
                }
            }),
        }
    }
}

#[derive(Deserialize)]
pub(super) struct Origin {
    pub id: Option<String>,
    pub via: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct ForkedFrom {
    pub session_id: Option<String>,
}

#[derive(Deserialize)]
pub(super) struct RowMessage {
    pub content: Option<Content>,
}

#[derive(Deserialize)]
pub(super) struct Block {
    #[serde(rename = "type")]
    kind: Option<String>,
    text: Option<String>,
}

pub(super) enum Content {
    Text(String),
    Blocks(Vec<Block>),
}

impl<'de> Deserialize<'de> for Content {
    fn deserialize<D: serde::Deserializer<'de>>(
        deserializer: D,
    ) -> std::result::Result<Self, D::Error> {
        use serde::de::{SeqAccess, Visitor};
        struct ContentVisitor;
        impl<'de> Visitor<'de> for ContentVisitor {
            type Value = Content;

            fn expecting(&self, format: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                format.write_str("message text or blocks")
            }

            fn visit_str<E: serde::de::Error>(self, text: &str) -> std::result::Result<Content, E> {
                Ok(Content::Text(text.to_owned()))
            }

            fn visit_seq<A: SeqAccess<'de>>(
                self,
                mut seq: A,
            ) -> std::result::Result<Content, A::Error> {
                let mut blocks = Vec::new();
                while let Some(Object(block)) = seq.next_element()? {
                    blocks.push(block);
                }
                Ok(Content::Blocks(blocks))
            }
        }
        deserializer.deserialize_any(ContentVisitor)
    }
}

impl Content {
    pub fn text(self) -> Option<String> {
        match self {
            Self::Text(text) => (!text.trim().is_empty()).then_some(text),
            Self::Blocks(blocks) => {
                let mut lines = blocks
                    .into_iter()
                    .filter(|block| block.kind.as_deref() == Some("text"))
                    .filter_map(|block| block.text.filter(|text| !text.trim().is_empty()));
                let mut text = lines.next()?;
                for line in lines {
                    text.push('\n');
                    text.push_str(&line);
                }
                Some(text)
            }
        }
    }
}

pub(super) fn nonblank(text: Option<&str>) -> Option<&str> {
    text.filter(|text| !text.trim().is_empty())
}

// Serde's derived structs also accept arrays as positional fields. A
// transcript only gets named fields from a JSON object.
struct Object<T>(T);

impl<'de, T: Deserialize<'de>> Deserialize<'de> for Object<T> {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        use serde::de::{value::MapAccessDeserializer, MapAccess, Visitor};
        use std::marker::PhantomData;

        struct ObjectVisitor<T>(PhantomData<T>);

        impl<'de, T: Deserialize<'de>> Visitor<'de> for ObjectVisitor<T> {
            type Value = Object<T>;

            fn expecting(&self, format: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                format.write_str("a JSON object")
            }

            fn visit_map<M: MapAccess<'de>>(self, map: M) -> Result<Self::Value, M::Error> {
                T::deserialize(MapAccessDeserializer::new(map)).map(Object)
            }
        }

        deserializer.deserialize_map(ObjectVisitor(PhantomData))
    }
}

fn optional_object<'de, D, T>(deserializer: D) -> Result<Option<T>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: Deserialize<'de>,
{
    Option::<Object<T>>::deserialize(deserializer).map(|value| value.map(|Object(value)| value))
}
