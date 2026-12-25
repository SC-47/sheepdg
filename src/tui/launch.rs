use std::{fs, path::Path};

use crate::error::Result;

use crate::i18n::{text, Language, LocalizedContext};
use crate::{
    hc::{find_live, opened_live},
    Agent, Herdr, ListedConversation, OpenedTerminal, Paths, StartTerminal,
};

use super::{row_title, Program};

pub fn open(
    herdr: &impl Herdr,
    entry: &ListedConversation<'_>,
    language: Language,
) -> Result<OpenedTerminal> {
    let session = entry.conversation;
    let key = session.key();
    if let Some(terminal) = find_live(herdr.live_terminals()?, &key) {
        let mut opened = opened_live(terminal);
        opened.cwd.get_or_insert_with(|| session.folder.clone());
        return Ok(opened);
    }

    let (agent, argv) = match session.agent {
        Agent::Claude => ("claude", ["claude", "--resume", session.id.as_str()]),
        Agent::Codex => ("codex", ["codex", "resume", session.id.as_str()]),
    };
    herdr.start(StartTerminal {
        folder: &session.folder,
        name: row_title(entry, language),
        agent,
        session: Some(&key),
        argv: &argv,
    })
}

pub fn start(
    herdr: &impl Herdr,
    paths: &Paths,
    selected_folder: &Path,
    program: Program,
) -> Result<OpenedTerminal> {
    let incognito = paths.incognito_folder();
    let folder = if program.incognito() {
        fs::create_dir_all(&incognito)
            .localized_context(|| text::create_path(incognito.display()))?;
        &incognito
    } else {
        selected_folder
    };
    let command = match program {
        Program::Claude | Program::ClaudeReset => "claude",
        Program::Codex => "codex",
        Program::IncognitoClaude => "claude-incognito",
        Program::IncognitoCodex => "codex-incognito",
        Program::Bash => "bash",
    };
    let key =
        matches!(program, Program::Claude | Program::ClaudeReset).then(|| crate::SessionKey {
            agent: Agent::Claude,
            id: new_session_id(),
        });
    let argv = match &key {
        Some(key) if program == Program::ClaudeReset => {
            &[command, "--session-id", &key.id, "/limit-reset"][..]
        }
        Some(key) => &[command, "--session-id", &key.id][..],
        None => &[command][..],
    };
    herdr.start(StartTerminal {
        folder,
        name: command,
        agent: command,
        session: key.as_ref(),
        argv,
    })
}

pub(super) fn new_session_id() -> String {
    // Claude expects a v4 UUID. This ID only needs to be unique.
    let mut bytes = [0; 16];
    getrandom::fill(&mut bytes)
        .unwrap_or_else(|error| panic!("could not retrieve random bytes for uuid: {error}"));
    bytes[6] = (bytes[6] & 0x0f) | 0x40;
    bytes[8] = (bytes[8] & 0x3f) | 0x80;
    let id = u128::from_be_bytes(bytes);
    format!(
        "{:08x}-{:04x}-{:04x}-{:04x}-{:012x}",
        id >> 96,
        (id >> 80) as u16,
        (id >> 64) as u16,
        (id >> 48) as u16,
        id & 0xffff_ffff_ffff,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Conversation, HcTerminal};
    use std::path::PathBuf;

    #[test]
    fn new_session_ids_have_v4_format_and_vary() {
        let ids: std::collections::HashSet<_> = (0..32).map(|_| new_session_id()).collect();
        assert_eq!(ids.len(), 32);
        for id in ids {
            assert_eq!(id.len(), 36);
            for (index, byte) in id.bytes().enumerate() {
                match index {
                    8 | 13 | 18 | 23 => assert_eq!(byte, b'-'),
                    14 => assert_eq!(byte, b'4'),
                    19 => assert!(matches!(byte, b'8'..=b'9' | b'a'..=b'b')),
                    _ => assert!(matches!(byte, b'0'..=b'9' | b'a'..=b'f')),
                }
            }
        }
    }

    struct FakeHerdr {
        live: Vec<HcTerminal>,
    }

    impl Herdr for FakeHerdr {
        fn live_terminals(&self) -> Result<Vec<HcTerminal>> {
            Ok(self.live.clone())
        }

        fn start(&self, terminal: StartTerminal<'_>) -> Result<OpenedTerminal> {
            assert_eq!(terminal.folder, Path::new("/fixture/work"));
            assert_eq!(terminal.name, "舊對話");
            assert_eq!(terminal.argv, ["codex", "resume", "old"]);
            assert_eq!(terminal.session.unwrap().id, "old");
            Ok(OpenedTerminal {
                address: "t-new".into(),
                name: "jiu-dui-hua".into(),
                cwd: Some(terminal.folder.to_owned()),
            })
        }
    }

    #[test]
    fn opening_rechecks_live_state_before_resuming() {
        let session = Conversation {
            agent: Agent::Codex,
            id: "old".into(),
            folder: PathBuf::from("/fixture/work"),
            native_title: None,
            agent_title: None,
            first_message: None,
            created_at_ms: 0,
            updated_at_ms: 0,
            preview: Vec::new(),
            parent: None,
            subagent: false,
        };
        let live = serde_json::from_str::<HcTerminal>(
            r#"{"address":"t-live","name":"already-open","state":"live","labels":{"sheepdg":"1","agent":"codex","session_id":"old"}}"#,
        ).unwrap();
        let mut entry = ListedConversation::new(&session, Some("舊對話"), None);
        assert_eq!(
            open(
                &FakeHerdr {
                    live: vec![live.clone()]
                },
                &entry,
                Language::default()
            )
            .unwrap()
            .address,
            "t-live"
        );

        let external = serde_json::from_str::<HcTerminal>(
            r#"{"address":"t-external","state":"live","labels":{"session_id":"old"}}"#,
        )
        .unwrap();
        assert_eq!(
            open(
                &FakeHerdr {
                    live: vec![external]
                },
                &entry,
                Language::default()
            )
            .unwrap()
            .address,
            "t-external"
        );

        entry.terminal = Some(&live);
        assert_eq!(
            open(&FakeHerdr { live: vec![] }, &entry, Language::default())
                .unwrap()
                .address,
            "t-new"
        );
    }

    #[test]
    fn opening_claude_focuses_a_live_terminal_with_the_session_id() {
        let session = Conversation {
            agent: Agent::Claude,
            id: "old".into(),
            folder: "/fixture/work".into(),
            native_title: None,
            agent_title: None,
            first_message: None,
            created_at_ms: 0,
            updated_at_ms: 0,
            preview: Vec::new(),
            parent: None,
            subagent: false,
        };
        let entry = ListedConversation::new(&session, None, None);
        for labels in [
            serde_json::json!({"sheepdg":"1", "agent":"claude-incognito", "session_id":"old"}),
            serde_json::json!({"session_id":"old"}),
        ] {
            let terminal = serde_json::from_value(serde_json::json!({
                "address":"t-live", "state":"live", "labels":labels
            }))
            .unwrap();
            let herdr = FakeHerdr {
                live: vec![terminal],
            };
            assert_eq!(
                open(&herdr, &entry, Language::default()).unwrap().address,
                "t-live"
            );
        }
    }
}
