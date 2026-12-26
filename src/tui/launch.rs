use std::{fs, path::Path};

use crate::error::Result;

use crate::i18n::{text, LocalizedContext};
use crate::{
    hc::{find_live, opened_live},
    Agent, Herdr, ListedConversation, OpenedTerminal, Paths, SessionKey, StartTerminal,
};

use super::row_title;

/// What runs in a new terminal.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Program {
    Agent(Agent),
    Incognito(Agent),
    /// Claude Code, asked to reset its limits.
    LimitReset,
    Shell,
}

pub fn open(herdr: &impl Herdr, entry: &ListedConversation<'_>) -> Result<OpenedTerminal> {
    let session = entry.conversation;
    crate::ensure!(!session.is_run(), text::RUN_READ_ONLY.diagnostic());
    let key = session.key();
    if let Some(terminal) = find_live(herdr.live_terminals()?, &key) {
        let mut opened = opened_live(terminal);
        opened.cwd.get_or_insert_with(|| session.folder.clone());
        return Ok(opened);
    }

    let history = session.agent.history();
    let history = history.localized_context(|| text::CANNOT_RESUME)?;
    let file = session.transcript.as_ref().filter(|_| history.resumes_file);
    let target = file.map_or(session.id.as_str().into(), |file| file.to_string_lossy());
    herdr.start(StartTerminal {
        folder: &session.folder,
        name: row_title(entry),
        agent: session.agent.spec().id,
        session: Some(&key),
        argv: &[history.resume, &[&target]].concat(),
    })
}

pub fn start(
    herdr: &impl Herdr,
    paths: &Paths,
    selected_folder: &Path,
    program: Program,
) -> Result<OpenedTerminal> {
    let incognito = paths.incognito_folder();
    let folder = if matches!(program, Program::Incognito(_)) {
        fs::create_dir_all(&incognito)
            .localized_context(|| text::create_path(incognito.display()))?;
        &incognito
    } else {
        selected_folder
    };
    let agent = match program {
        Program::Agent(agent) => Some(agent),
        Program::LimitReset => Some(Agent::Claude),
        Program::Incognito(_) | Program::Shell => None,
    };
    let label = match program {
        Program::Incognito(agent) => agent.incognito_label(),
        _ => agent.map_or("bash", |agent| agent.spec().id).to_owned(),
    };
    let mut argv = agent.map_or(vec![label.as_str()], |agent| agent.spec().start.to_vec());
    let id = new_session_id();
    let id_option = agent.and_then(|agent| Some((agent, agent.history()?.id_option?)));
    let key = id_option.map(|(agent, option)| {
        argv.extend([option, &id]);
        SessionKey {
            agent,
            id: id.clone(),
        }
    });
    if program == Program::LimitReset {
        argv.push("/limit-reset");
    }
    herdr.start(StartTerminal {
        folder,
        name: &label,
        agent: &label,
        session: key.as_ref(),
        argv: &argv,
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
            transcript: None,
            parent: None,
            subagent: false,
            run_active: false,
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
                &entry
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
                &entry
            )
            .unwrap()
            .address,
            "t-external"
        );

        entry.terminal = Some(&live);
        assert_eq!(
            open(&FakeHerdr { live: vec![] }, &entry).unwrap().address,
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
            transcript: None,
            parent: None,
            subagent: false,
            run_active: false,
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
            assert_eq!(open(&herdr, &entry).unwrap().address, "t-live");
        }
    }
}
