//! Capture with `inspect HANDLE [TRANSCRIPT] > snapshot.json`, then
//! `answer snapshot.json '{"Choose":2}'`. Reusing the snapshot tests stale refusal.

use serde::{Deserialize, Serialize};
use stronghold::{
    actions::{Action, ActionExecutor, OrcaExecutor},
    orca::{OrcaClient, processes::AgentProcess},
    prompt::{
        self, Answer, PendingPrompt, PromptIo, PromptTarget, TranscriptRef, guard::OrcaPromptIo,
    },
};

#[derive(Serialize, Deserialize)]
struct Snapshot {
    target: PromptTarget,
    prompt: PendingPrompt,
    transcript: Option<TranscriptRef>,
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<_> = std::env::args().skip(1).collect();
    let client = OrcaClient::new();
    match args.first().map(String::as_str) {
        Some("identities") => {
            let terminals = client.terminal_list()?.terminals;
            let processes = client.agent_processes(&terminals)?;
            let rows: Vec<_> = terminals
                .iter()
                .filter(|t| t.execution_host_id.as_deref() == Some("local"))
                .filter_map(|t| {
                    let process = processes.get(&t.handle).cloned().unwrap_or_default();
                    if t.agent_identity.is_none()
                        && !matches!(process, AgentProcess::Running { .. })
                    {
                        return None;
                    }
                    let passes = t.connected
                        && t.writable
                        && t.incarnation_id.is_some()
                        && matches!(
                            process,
                            AgentProcess::Running {
                                foreground: true,
                                ..
                            }
                        );
                    Some(serde_json::json!({
                        "handle": t.handle, "agent": t.agent_identity,
                        "process": format!("{process:?}"), "connected": t.connected,
                        "writable": t.writable, "incarnation": t.incarnation_id, "passes": passes,
                    }))
                })
                .collect();
            println!("{}", serde_json::to_string_pretty(&rows)?);
        }
        Some("inspect") if args.len() >= 2 => {
            let io = OrcaPromptIo { client: &client };
            let terminal = io.identity(&args[1])?;
            let target = PromptTarget::from_terminal(&terminal)
                .ok_or("No live agent identity or incarnation")?;
            let screen = io.read_screen(&target.handle)?;
            let reference = args.get(2).map(|p| TranscriptRef { path: p.into() });
            let prompt =
                prompt::load_pending(&screen.tail, Some(&target.agent), reference.as_ref())
                    .ok_or("No pending prompt")?;
            println!(
                "{}",
                serde_json::to_string_pretty(&Snapshot {
                    target,
                    prompt,
                    transcript: reference
                })?
            );
        }
        Some("answer") if args.len() == 3 => {
            let snapshot: Snapshot = serde_json::from_slice(&std::fs::read(&args[1])?)?;
            let answer: Answer = serde_json::from_str(&args[2])?;
            let action = Action::AnswerPrompt {
                target: snapshot.target,
                fingerprint: snapshot.prompt.fingerprint,
                transcript: snapshot.transcript,
                answer,
            };
            let executor = OrcaExecutor::new(client.timeout(stronghold::actions::ACTION_TIMEOUT));
            let (result, outcome) = executor.execute_detailed(&action);
            println!(
                "{}",
                serde_json::to_string_pretty(
                    &serde_json::json!({"outcome":outcome,"result":result,"refresh":format!("{:?}",action.prompt_refresh())})
                )?
            );
        }
        _ => {
            return Err(
                "Use identities | inspect HANDLE [TRANSCRIPT] | answer SNAPSHOT ANSWER_JSON".into(),
            );
        }
    }
    Ok(())
}
