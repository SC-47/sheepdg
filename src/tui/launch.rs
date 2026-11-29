use std::path::Path;

use anyhow::Result;

use crate::i18n::Language;
use crate::{
    hc::{find_live, opened_live},
    Agent, Herdr, ListedConversation, OpenedTerminal, Paths, StartTerminal,
};

use super::{row_title, Program};

pub fn open(herdr: &impl Herdr, entry: &ListedConversation<'_>) -> Result<OpenedTerminal> {
    open_with_language(herdr, entry, Language::default())
}

pub fn open_with_language(
    herdr: &impl Herdr,
    entry: &ListedConversation<'_>,
    language: Language,
) -> Result<OpenedTerminal> {
    let session = entry.conversation;
    let key = session.key();
    if let Some(terminal) = find_live(herdr.live_terminals()?, &key) {
        return Ok(opened_live(terminal));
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
        &incognito
    } else {
        selected_folder
    };
    let command = match program {
        Program::Claude => "claude",
        Program::Codex => "codex",
        Program::IncognitoClaude => "claude-incognito",
        Program::IncognitoCodex => "codex-incognito",
        Program::Bash => "bash",
    };
    let key = (program == Program::Claude).then(|| crate::SessionKey {
        agent: Agent::Claude,
        id: uuid::Uuid::new_v4().to_string(),
    });
    let argv = match &key {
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Conversation, HcTerminal};
    use std::path::PathBuf;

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
            interactive: true,
            preview: Vec::new(),
        };
        let live = serde_json::from_str::<HcTerminal>(
            r#"{"address":"t-live","name":"already-open","state":"live","labels":{"sheepdg":"1","agent":"codex","session_id":"old"}}"#,
        ).unwrap();
        let mut entry = ListedConversation {
            conversation: &session,
            title: Some("舊對話"),
            terminal: None,
        };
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

        entry.terminal = Some(&live);
        assert_eq!(
            open(&FakeHerdr { live: vec![] }, &entry).unwrap().address,
            "t-new"
        );
    }
}
