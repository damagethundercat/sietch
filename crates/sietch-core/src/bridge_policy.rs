//! Shared command prefixes for native approval callbacks and Claude CLI rules.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Access {
    ReadOnly,
    Mutating,
}
use Access::*;
const VERBS: &[(&str, Access)] = &[
    ("--help", ReadOnly),
    ("-h", ReadOnly),
    ("help", ReadOnly),
    ("context", ReadOnly),
    ("tools", ReadOnly),
    ("guide", ReadOnly),
    ("options", ReadOnly),
    ("skill list", ReadOnly),
    ("skill read", ReadOnly),
    ("swarm profiles", ReadOnly),
    ("swarm status", ReadOnly),
    ("swarm wait", ReadOnly),
    ("creator runtime", ReadOnly),
    ("creator logs", ReadOnly),
    ("swarm spawn", Mutating),
    ("swarm stop", Mutating),
    ("creator install", Mutating),
    ("creator reload", Mutating),
    ("creator enable", Mutating),
    ("generate", Mutating),
    ("pending", Mutating),
    ("progress", Mutating),
    ("commit", Mutating),
    ("action", Mutating),
    ("open-panel", Mutating),
    ("panel-open", Mutating),
    ("note", Mutating),
    ("section", Mutating),
    ("layout", Mutating),
    ("delete", Mutating),
];
pub(crate) fn verbs(plan: bool) -> impl Iterator<Item = &'static str> {
    VERBS
        .iter()
        .filter(move |(_, access)| !plan || *access == ReadOnly)
        .map(|(verb, _)| *verb)
}
pub(crate) fn allows(command: &str, plan: bool) -> bool {
    // Only direct invocations. Never unwrap shell programs or interpret quotes as code.
    if command
        .chars()
        .any(|c| c.is_control() || ";|&$<>%()^!`".contains(c))
    {
        return false;
    }
    let mut words = command.split_ascii_whitespace();
    if !matches!(words.next(), Some("sietch-bridge" | "sietch-bridge.exe")) {
        return false;
    }
    verbs(plan).any(|verb| {
        let mut args = words.clone();
        verb.split_ascii_whitespace()
            .all(|part| args.next() == Some(part))
    })
}
#[test]
fn command_boundaries() {
    for &(verb, access) in VERBS {
        let cmd = format!("sietch-bridge {verb}");
        assert!(allows(&cmd, false));
        assert_eq!(allows(&cmd, true), access == ReadOnly);
    }
    for cmd in [
        "generate --prompt-file scratch/p.txt --params-file params.json",
        "note --text-file 'my note.txt'",
    ] {
        assert!(allows(&format!("sietch-bridge {cmd}"), false));
    }
    for cmd in [
        "swarm",
        "skill delete",
        "swarm spawnx",
        "context; whoami",
        "note --text-file x && whoami",
        "note --text-file $(whoami)",
        "unknown",
    ] {
        assert!(!allows(&format!("sietch-bridge {cmd}"), false));
    }
}
