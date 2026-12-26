//! Agents that keep all conversations in one SQLite database.

use std::{
    fs, io,
    path::{Path, PathBuf},
    sync::Arc,
    time::SystemTime,
};

use rusqlite::{Connection, OpenFlags};

use crate::{
    agent::{History, Source, Spec},
    error::Result,
    i18n::{text::read_path, LocalizedContext},
    transcript::{
        content_text, PreviewEntry, PreviewFrom, PreviewPage, Transcripts, PREVIEW_MESSAGES,
    },
    Agent, Conversation, Message, Role, SessionKey,
};

pub(crate) struct Queries {
    /// The database in the agent's folder.
    pub file: &'static str,
    /// The table with the conversations, which only some versions have.
    pub table: &'static str,
    /// The ID, folder, title, first message, times in milliseconds, and the
    /// conversation that it came from and whether it only works for that one.
    pub list: &'static str,
    /// A table that not every version has, and a condition for `list` if it is
    /// there.
    pub unless: Option<(&'static str, &'static str)>,
    /// The role and text of each message of conversation `?1`, newest first.
    pub messages: &'static str,
}

/// The size and time of a database and of its newest changes, which are in a
/// file beside it.
type Stamp = [Option<(u64, SystemTime)>; 2];

/// What a database held when it was last read.
pub(crate) type Read = (Stamp, Vec<Arc<Conversation>>);

impl Queries {
    pub fn list(
        &self,
        agent: Agent,
        home: &Path,
        known: &mut Transcripts,
    ) -> Result<Vec<Arc<Conversation>>> {
        let path = home.join(self.file);
        let now = stamp(&path)?;
        if now[0].is_none() {
            return Ok(Vec::new());
        }
        if let Some((before, rows)) = &known.database {
            if *before == now {
                return Ok(rows.clone());
            }
        }
        let rows = self
            .read(agent, &path)
            .localized_context(|| read_path(path.display()))?;
        known.database = Some((now, rows.clone()));
        Ok(rows)
    }

    fn read(&self, agent: Agent, path: &Path) -> rusqlite::Result<Vec<Arc<Conversation>>> {
        let database = open(path)?;
        if !database.table_exists(None, self.table)? {
            return Ok(Vec::new());
        }
        let mut query = self.list.to_owned();
        if let Some((table, condition)) = self.unless {
            if database.table_exists(None, table)? {
                query = format!("{query} AND {condition}");
            }
        }
        let mut query = database.prepare(&query)?;
        let rows = query.query_map([], |row| {
            let id: String = row.get(0)?;
            let mut conversation = Conversation::new(agent, &id);
            let folder: Option<String> = row.get(1)?;
            conversation.folder = folder.unwrap_or_default().into();
            conversation.agent_title = row.get(2)?;
            conversation.first_message = row.get(3)?;
            conversation.created_at_ms = row.get(4)?;
            conversation.updated_at_ms = row.get(5)?;
            let parent: Option<String> = row.get(6)?;
            conversation.parent = parent.map(|id| SessionKey { agent, id });
            conversation.subagent = row.get(7)?;
            conversation.transcript = Some(path.to_owned());
            Ok(conversation)
        })?;
        let mut rows: Vec<_> = rows
            .filter(|row| {
                !row.as_ref()
                    .is_ok_and(|row| row.folder.as_os_str().is_empty())
            })
            .map(|row| row.map(Arc::new))
            .collect::<rusqlite::Result<_>>()?;
        rows.sort_by(|a, b| a.id.cmp(&b.id));
        Ok(rows)
    }

    pub fn preview(&self, path: &Path, id: &str) -> rusqlite::Result<Vec<Message>> {
        Ok(self
            .preview_page(path, id, PreviewFrom::Latest)?
            .entries
            .into_iter()
            .filter_map(|entry| match entry {
                PreviewEntry::Message(message) => Some(message),
                PreviewEntry::Tool(_) => None,
            })
            .collect())
    }

    pub fn preview_page(
        &self,
        path: &Path,
        id: &str,
        from: PreviewFrom,
    ) -> rusqlite::Result<PreviewPage> {
        let limit = PREVIEW_MESSAGES as u64;
        let offset = match from {
            PreviewFrom::Latest => 0,
            PreviewFrom::Before(offset) => offset,
            PreviewFrom::After(offset) => offset.saturating_sub(limit),
        };
        let database = open(path)?;
        let sql = format!("{} LIMIT ?2 OFFSET ?3", self.messages);
        let mut query = database.prepare(&sql)?;
        let mut rows = query.query(rusqlite::params![id, (limit + 1) as i64, offset as i64])?;
        let mut page = PreviewPage {
            newer: (offset > 0).then_some(offset),
            ..Default::default()
        };
        let mut count = 0;
        while let Some(row) = rows.next()? {
            if count == PREVIEW_MESSAGES {
                page.older = Some(offset + limit);
                break;
            }
            count += 1;
            let role = match row.get::<_, String>(0)?.as_str() {
                "user" => Role::User,
                _ => Role::Assistant,
            };
            let text: Option<String> = row.get(1)?;
            let text = text.unwrap_or_default();
            // Some messages are a list of blocks.
            let text = serde_json::from_str(&text)
                .ok()
                .filter(serde_json::Value::is_array)
                .and_then(|blocks| Some(content_text(&blocks, &["text"])?.into_owned()))
                .unwrap_or(text);
            if !text.trim().is_empty() {
                page.entries
                    .push(PreviewEntry::Message(Message { role, text }));
            }
        }
        page.entries.reverse();
        Ok(page)
    }
}

fn open(path: &Path) -> rusqlite::Result<Connection> {
    Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)
}

fn stamp(path: &Path) -> io::Result<Stamp> {
    let mut changes = path.as_os_str().to_owned();
    changes.push("-wal");
    let stamp = |path: &Path| match fs::metadata(path) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        metadata => metadata.and_then(|file| Ok(Some((file.len(), file.modified()?)))),
    };
    Ok([stamp(path)?, stamp(&PathBuf::from(changes))?])
}

const fn spec(
    id: &'static str,
    name: &'static str,
    start: &'static [&'static str],
    resume: &'static [&'static str],
    home: (&'static str, Option<&'static str>),
    queries: Queries,
) -> Spec {
    Spec {
        id,
        name,
        start,
        history: Some(History {
            id_option: None,
            resume,
            resumes_file: false,
            home,
            source: Source::Database(queries),
            delete: None,
        }),
        usage: None,
    }
}

/// OpenCode and the programs made from it. `$message` is what else they ask of
/// a message, and `$session` of a conversation.
macro_rules! opencode {
    ($file:literal, $unless:expr, $message:literal, $session:literal) => {
        Queries {
            file: $file,
            table: "session",
            list: concat!(
                "SELECT s.id, COALESCE(NULLIF(s.directory, ''), p.worktree),
                    CASE WHEN s.title NOT GLOB 'New session - 2*'
                        AND s.title NOT GLOB 'Child session - 2*'
                        AND s.title <> 'Untitled' THEN s.title END,
                    (SELECT json_extract(t.data, '$.text')
                        FROM message m JOIN part t ON t.message_id = m.id
                        WHERE m.session_id = s.id
                        AND json_extract(m.data, '$.role') = 'user' AND ",
                opencode!(@visible $message),
                " ORDER BY m.time_created, m.id, t.id LIMIT 1),
                    s.time_created, s.time_updated, s.parent_id, s.parent_id IS NOT NULL
                FROM session s LEFT JOIN project p ON p.id = s.project_id
                WHERE s.time_archived IS NULL AND ",
                $session
            ),
            unless: $unless,
            messages: concat!(
                "SELECT json_extract(m.data, '$.role'), json_extract(t.data, '$.text')
                FROM message m JOIN part t ON t.message_id = m.id
                WHERE m.session_id = ?1
                AND json_extract(m.data, '$.role') IN ('user', 'assistant') AND ",
                opencode!(@visible $message),
                " ORDER BY m.time_created DESC, m.id DESC, t.id DESC"
            ),
        }
    };
    (@visible $message:literal) => {
        concat!(
            "json_extract(t.data, '$.type') = 'text'
            AND json_extract(t.data, '$.synthetic') IS NOT 1
            AND json_extract(t.data, '$.ignored') IS NOT 1
            AND trim(json_extract(t.data, '$.text')) <> '' AND ",
            $message
        )
    };
}

pub(crate) const OPENCODE: Spec = spec(
    "opencode",
    "OpenCode",
    &["opencode"],
    &["opencode", "--session"],
    (".local/share/opencode", None),
    opencode!(
        "opencode.db",
        // OpenCode 2 leaves the conversations that it took over.
        Some((
            "session_v2",
            "NOT EXISTS (SELECT 1 FROM session_v2 v WHERE v.id = s.id)"
        )),
        "1",
        "1"
    ),
);

pub(crate) const KILO: Spec = spec(
    "kilo",
    "Kilo Code",
    &["kilo"],
    &["kilo", "--session"],
    (".local/share/kilo", None),
    opencode!("kilo.db", None, "1", "1"),
);

pub(crate) const MIMO: Spec = spec(
    "mimo-code",
    "MiMo Code",
    &["mimo"],
    &["mimo", "--session"],
    (".local/share/mimocode", None),
    opencode!(
        "mimocode.db",
        // These are copies of other agents' conversations.
        Some((
            "external_import",
            "NOT EXISTS (SELECT 1 FROM external_import e WHERE e.session_id = s.id)"
        )),
        "m.agent_id = 'main'",
        "s.title NOT IN ('Auto Dream', 'Auto Distill')"
    ),
);

pub(crate) const OPENCODE_2: Spec = spec(
    "opencode2",
    "OpenCode 2",
    &["opencode2", "--standalone"],
    &["opencode2", "--session"],
    (".local/share/opencode", None),
    Queries {
        file: "opencode.db",
        table: "session_v2",
        list: "SELECT s.id, s.directory, s.title,
                (SELECT json_extract(m.data, '$.text') FROM session_message m
                    WHERE m.session_id = s.id AND m.type = 'user'
                    AND trim(json_extract(m.data, '$.text')) <> '' ORDER BY m.seq LIMIT 1),
                s.time_created, s.time_updated, COALESCE(s.parent_id, s.fork_session_id),
                s.parent_id IS NOT NULL
            FROM session_v2 s WHERE s.time_archived IS NULL",
        unless: None,
        messages: "SELECT role, text FROM (
            SELECT m.seq, m.type AS role, 0 AS place, 0 AS number,
                json_extract(m.data, '$.text') AS text
            FROM session_message m WHERE m.session_id = ?1 AND m.type = 'user'
            UNION ALL
            SELECT m.seq, m.type, 0, p.ordinal, json_extract(p.data, '$.text')
            FROM session_message m JOIN session_part p ON p.message_id = m.id
            WHERE m.session_id = ?1 AND m.type = 'assistant' AND p.type = 'text'
            UNION ALL
            SELECT m.seq, m.type, 1, c.key, json_extract(c.value, '$.text')
            FROM session_message m, json_each(m.data, '$.content') c
            WHERE m.session_id = ?1 AND m.type = 'assistant'
            AND json_extract(c.value, '$.type') = 'text'
        ) WHERE trim(text) <> '' ORDER BY seq DESC, place DESC, number DESC",
    },
);

/// What the user or the agent wrote, and not ZCode itself.
macro_rules! zcode_visible {
    () => {
        "json_extract(t.data, '$.type') = 'text'
        AND json_extract(t.data, '$.synthetic') IS NOT 1
        AND json_extract(t.data, '$.ignored') IS NOT 1
        AND json_extract(t.data, '$.metadata.visibility') IS NOT 'model-only'
        AND json_extract(m.data, '$.synthetic') IS NOT 1
        AND json_extract(m.data, '$.visibility') IS NOT 'model-only'
        AND json_extract(m.data, '$.semantics.kind') IS NOT 'compact_summary'
        AND COALESCE(json_extract(m.data, '$.semantics.transcriptVisibility'), 'visible')
            = 'visible'
        AND (json_extract(m.data, '$.role') = 'assistant'
                AND json_extract(m.data, '$.summary') IS NOT 1
            OR json_extract(m.data, '$.role') = 'user'
                AND json_type(m.data, '$.summary') IS NULL
                AND (json_extract(m.data, '$.semantics.origin') = 'real_user'
                    OR json_type(m.data, '$.semantics') IS NULL
                    AND json_extract(m.data, '$.source') IS NULL))"
    };
}

pub(crate) const ZCODE: Spec = spec(
    "zcode",
    "ZCode",
    &["zcode"],
    &["zcode", "--resume"],
    (".zcode/cli/db", None),
    Queries {
        file: "db.sqlite",
        table: "session",
        list: concat!(
            "SELECT s.id, s.directory,
                CASE WHEN s.title_source IS NOT 'default' THEN s.title END,
                (SELECT json_extract(t.data, '$.text')
                    FROM message m JOIN part t ON t.message_id = m.id
                    WHERE m.session_id = s.id
                    AND json_extract(m.data, '$.role') = 'user' AND ",
            zcode_visible!(),
            " ORDER BY m.sequence IS NULL, m.sequence, m.time_created, m.rowid LIMIT 1),
                s.time_created, s.time_updated, s.parent_id,
                s.parent_id IS NOT NULL AND s.task_type IS NOT 'fork'
            FROM session s
            WHERE s.time_deleted IS NULL AND s.time_archived IS NULL"
        ),
        unless: Some((
            "session_purge",
            "NOT EXISTS (SELECT 1 FROM session_purge x WHERE x.session_id = s.id)",
        )),
        messages: concat!(
            "SELECT json_extract(m.data, '$.role'), json_extract(t.data, '$.text')
            FROM message m JOIN part t ON t.message_id = m.id
            WHERE m.session_id = ?1 AND ",
            zcode_visible!(),
            " ORDER BY (m.sequence IS NULL) DESC, m.sequence DESC, m.time_created DESC,
                m.rowid DESC, (t.sequence IS NULL) DESC, t.sequence DESC, t.time_created DESC, t.id DESC"
        ),
    },
);

/// Devin keeps every version of a conversation. The last node of the current
/// one leads back to its start.
macro_rules! devin_chain {
    ($id:literal) => {
        concat!(
            "WITH RECURSIVE chain(node, parent, message, depth) AS (
                SELECT n.node_id, n.parent_node_id, n.chat_message, 0
                FROM sessions c JOIN message_nodes n
                    ON n.session_id = c.id AND n.node_id = c.main_chain_id
                WHERE c.id = ",
            $id,
            " UNION ALL
                SELECT n.node_id, n.parent_node_id, n.chat_message, chain.depth + 1
                FROM chain JOIN message_nodes n
                    ON n.session_id = ",
            $id,
            " AND n.node_id = chain.parent)"
        )
    };
}

pub(crate) const DEVIN: Spec = spec(
    "devin",
    "Devin",
    &["devin"],
    &["devin", "--resume"],
    (".local/share/devin/cli", None),
    Queries {
        file: "sessions.db",
        table: "sessions",
        list: concat!(
            "SELECT s.id, s.working_directory, s.title, (",
            devin_chain!("s.id"),
            " SELECT json_extract(message, '$.content') FROM chain
                WHERE json_extract(message, '$.role') = 'user'
                AND json_extract(message, '$.metadata.is_user_input') = 1
                ORDER BY depth DESC LIMIT 1),
                s.created_at * 1000, s.last_activity_at * 1000, NULL, 0
            FROM sessions s WHERE s.hidden = 0"
        ),
        unless: None,
        messages: concat!(
            devin_chain!("?1"),
            " SELECT json_extract(message, '$.role'), json_extract(message, '$.content')
            FROM chain WHERE trim(json_extract(message, '$.content')) <> ''
                AND (json_extract(message, '$.role') = 'assistant'
                OR json_extract(message, '$.role') = 'user'
                AND json_extract(message, '$.metadata.is_user_input') = 1)
            ORDER BY depth"
        ),
    },
);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sqlite_preview_pages_in_display_order() {
        let dir = tempfile::tempdir_in(".").unwrap();
        let path = dir.path().join("messages.db");
        let database = Connection::open(&path).unwrap();
        database
            .execute_batch("CREATE TABLE messages (id TEXT, seq INTEGER, role TEXT, text TEXT);")
            .unwrap();
        for seq in 1..=12 {
            database
                .execute(
                    "INSERT INTO messages VALUES ('chat', ?1, 'user', ?2)",
                    rusqlite::params![seq, seq.to_string()],
                )
                .unwrap();
        }
        let queries = Queries {
            file: "",
            table: "",
            list: "",
            unless: None,
            messages: "SELECT role, text FROM messages WHERE id = ?1 ORDER BY seq DESC",
        };
        let read = |from| queries.preview_page(&path, "chat", from).unwrap();
        let latest = read(PreviewFrom::Latest);
        let middle = read(PreviewFrom::Before(latest.older.unwrap()));
        let start = read(PreviewFrom::Before(middle.older.unwrap()));
        assert!(start.older.is_none());
        let numbers = |page: PreviewPage| {
            page.entries
                .into_iter()
                .map(|entry| match entry {
                    PreviewEntry::Message(message) => message.text.parse::<i32>().unwrap(),
                    _ => unreachable!(),
                })
                .collect::<Vec<_>>()
        };
        let next = read(PreviewFrom::After(start.newer.unwrap()));
        assert_eq!(numbers(next), [3, 4, 5, 6, 7]);
        assert_eq!(numbers(start), [1, 2]);
        assert_eq!(numbers(middle), [3, 4, 5, 6, 7]);
        assert_eq!(numbers(latest), [8, 9, 10, 11, 12]);
    }
}
