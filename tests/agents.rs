//! Agents other than Claude Code and Codex, with files written as in their
//! source code.

use std::{fs, path::Path, sync::Arc};

use sheepdg::{
    read_conversations, tui::launch, Agent, Catalog, Conversation, HcTerminal, Herdr,
    ListedConversation, OpenedTerminal, Paths, Role, StartTerminal, State,
};

fn read(home: &Path) -> Vec<Arc<Conversation>> {
    let paths = Paths::new(home.to_owned(), home, home);
    read_conversations(&paths, &mut Default::default()).unwrap()
}

/// Writes a sample as the file `name` in a new home folder.
fn home(sample: &str, name: &str) -> tempfile::TempDir {
    let home = tempfile::tempdir_in(".").unwrap();
    let path = home.path().join(name);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    let sample = Path::new("tests/agents").join(sample);
    if sample.extension().unwrap() == "sql" {
        let database = rusqlite::Connection::open(path).unwrap();
        let sql = fs::read_to_string(sample).unwrap();
        database.execute_batch(&sql).unwrap();
    } else {
        fs::copy(sample, path).unwrap();
    }
    home
}

struct Started(std::cell::RefCell<Vec<String>>);

impl Herdr for Started {
    fn live_terminals(&self) -> sheepdg::error::Result<Vec<HcTerminal>> {
        Ok(Vec::new())
    }

    fn start(&self, terminal: StartTerminal<'_>) -> sheepdg::error::Result<OpenedTerminal> {
        let argv = terminal.argv.iter().map(|arg| arg.to_string());
        self.0.borrow_mut().extend(argv);
        Ok(OpenedTerminal {
            address: "t1".into(),
            name: "name".into(),
            cwd: None,
        })
    }
}

#[test]
fn conversations_are_listed_shown_and_resumed() {
    let (login, parser) = (
        ["Fix the login test", "Done, the test passes now."],
        ["Fix the parser", "The parser is fixed."],
    );
    for (agent, sample, file, id, title, messages, resume) in [
        (
            Agent::Qwen,
            "qwen-code.jsonl",
            ".qwen/projects/-home-me-app/chats/0f3c1c52.jsonl",
            "0f3c1c52",
            "Login test fix",
            login,
            "qwen --resume 0f3c1c52",
        ),
        (
            Agent::Qoder,
            "qoder.jsonl",
            ".qoder/projects/app/5f0c9a3e-2b7d-4c1a-9e8f-3a6b1d2c4e51.jsonl",
            "5f0c9a3e-2b7d-4c1a-9e8f-3a6b1d2c4e51",
            "Login test fix",
            login,
            "qodercli --resume 5f0c9a3e-2b7d-4c1a-9e8f-3a6b1d2c4e51",
        ),
        (
            Agent::QoderCn,
            "qoder.jsonl",
            ".qoder-cn/projects/app/5f0c9a3e-2b7d-4c1a-9e8f-3a6b1d2c4e51.jsonl",
            "5f0c9a3e-2b7d-4c1a-9e8f-3a6b1d2c4e51",
            "Login test fix",
            login,
            "qoderclicn --resume 5f0c9a3e-2b7d-4c1a-9e8f-3a6b1d2c4e51",
        ),
        (
            Agent::CodeBuddy,
            "codebuddy.jsonl",
            ".codebuddy/projects/home-me-app/01a12fea.jsonl",
            "01a12fea",
            "Login test fix",
            login,
            "codebuddy --resume 01a12fea",
        ),
        (
            Agent::Pi,
            "pi.jsonl",
            ".pi/agent/sessions/--app--/time_id.jsonl",
            "01a1cc1f-9a00-7000-8000-0000000000a1",
            "Login test fix",
            login,
            "pi --session FILE",
        ),
        (
            Agent::Omp,
            "omp.jsonl",
            ".omp/agent/sessions/-app/time_id.jsonl",
            "01a1cc1f-9a00-7000-8000-0000000000b2",
            "Login test fix",
            login,
            "omp --resume FILE",
        ),
        (
            Agent::Prime,
            "prime-agent.jsonl",
            ".prime/agent/sessions/id.jsonl",
            "01a1cc1f-9a00-7000-8000-0000000000c3",
            "Login test fix",
            login,
            "prime-agent --resume FILE",
        ),
        (
            Agent::OpenCode,
            "opencode.sql",
            ".local/share/opencode/opencode.db",
            "ses_1",
            "Fix the parser",
            parser,
            "opencode --session ses_1",
        ),
        (
            Agent::OpenCode2,
            "opencode2.sql",
            ".local/share/opencode/opencode.db",
            "ses_1",
            "Fix the parser",
            parser,
            "opencode2 --session ses_1",
        ),
        (
            Agent::Kilo,
            "opencode.sql",
            ".local/share/kilo/kilo.db",
            "ses_1",
            "Fix the parser",
            parser,
            "kilo --session ses_1",
        ),
        (
            Agent::Mimo,
            "mimo-code.sql",
            ".local/share/mimocode/mimocode.db",
            "ses_1",
            "Fix the parser",
            parser,
            "mimo --session ses_1",
        ),
        (
            Agent::Zcode,
            "zcode.sql",
            ".zcode/cli/db/db.sqlite",
            "sess_1",
            "Fix the parser",
            parser,
            "zcode --resume sess_1",
        ),
        (
            Agent::Devin,
            "devin.sql",
            ".local/share/devin/cli/sessions.db",
            "brisk-otter",
            "Fix the parser",
            parser,
            "devin --resume brisk-otter",
        ),
    ] {
        let home = home(sample, file);
        let rows = read(home.path());
        let row = rows
            .iter()
            .find(|row| row.agent == agent && row.id == id)
            .unwrap_or_else(|| panic!("{agent:?} is not in {rows:?}"));
        assert_eq!(row.title(None), Some(title), "{agent:?}");
        assert_eq!(row.first_message.as_deref(), Some(messages[0]), "{agent:?}");
        assert!(row.folder.is_absolute(), "{agent:?}");
        assert!(!row.subagent && row.parent.is_none(), "{agent:?}");
        // All samples are from 2026.
        for at in [row.created_at_ms, row.updated_at_ms] {
            assert!((1_767_225_600_000..1_798_761_600_000).contains(&at));
        }
        let shown = row.messages();
        assert_eq!(shown.len(), 2, "{agent:?}: {shown:?}");
        assert_eq!(
            (shown[0].role, shown[1].role),
            (Role::User, Role::Assistant)
        );
        assert_eq!([&shown[0].text, &shown[1].text], messages, "{agent:?}");

        let paths = Paths::new(home.path().to_owned(), home.path(), home.path());
        let rows = rows.iter().map(|row| Conversation::clone(row)).collect();
        let catalog = Catalog::new(&paths, State::default(), rows, Vec::new());
        let groups = catalog.groups();
        let entry: &ListedConversation<'_> = groups[0]
            .visible()
            .iter()
            .find(|entry| entry.conversation.id == id)
            .unwrap();
        let started = Started(Default::default());
        launch::open(&started, entry).unwrap();
        let file = home.path().join(file).to_string_lossy().into_owned();
        assert_eq!(started.0.take().join(" "), resume.replace("FILE", &file));
    }
}

#[test]
fn helpers_belong_to_the_conversation_that_started_them() {
    for (agent, sample, file, child, parent) in [
        (
            Agent::OpenCode,
            "opencode.sql",
            ".local/share/opencode/opencode.db",
            "ses_2",
            "ses_1",
        ),
        (
            Agent::Zcode,
            "zcode.sql",
            ".zcode/cli/db/db.sqlite",
            "sess_3",
            "sess_1",
        ),
    ] {
        let home = home(sample, file);
        let rows = read(home.path());
        let row = rows.iter().find(|row| row.id == child).unwrap();
        assert!(row.agent == agent && row.subagent);
        assert_eq!(row.parent.as_ref().unwrap().id, parent);
    }
}

#[test]
fn an_unreadable_database_does_not_hide_other_agents() {
    let home = home("pi.jsonl", ".pi/agent/sessions/id.jsonl");
    let database = home.path().join(".local/share/opencode/opencode.db");
    fs::create_dir_all(database.parent().unwrap()).unwrap();
    fs::write(database, "not a database").unwrap();
    assert_eq!(read(home.path()).len(), 1);
}

#[test]
fn only_commands_in_the_path_are_installed() {
    let home = tempfile::tempdir_in(".").unwrap();
    for command in ["gemini", "agy", "claude"] {
        fs::write(home.path().join(command), "").unwrap();
    }
    let installed = Agent::installed(home.path().as_os_str());
    assert_eq!(installed, [Agent::Gemini, Agent::Antigravity]);
}
