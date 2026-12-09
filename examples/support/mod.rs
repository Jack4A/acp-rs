#![allow(dead_code)]
use acp_rs::{Agent, AgentBuilder, AgentKind, Command};
pub fn builder(label: &str, command: &Command) -> AgentBuilder {
    let kind: AgentKind = match label.parse() {
        Ok(kind) => kind,
        Err(_) => {
            return Agent::command(command.command()).args(command.arguments().iter().cloned());
        }
    };
    let args = command.arguments();
    let protocol = kind.arguments();
    let args = if args.len() >= protocol.len() && args.iter().zip(protocol).all(|(a, b)| a == b) {
        &args[protocol.len()..]
    } else {
        args
    };
    kind.builder()
        .executable(command.command())
        .args(args.iter().cloned())
}
