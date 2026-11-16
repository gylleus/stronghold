//! Restart recovery discovery and mutations.
use super::{
    backend::Control,
    tools::{ACTS, READ, ToolOutput, object, tool},
};
use serde_json::{Value, json};
pub fn definitions() -> Vec<Value> {
    vec![
        tool(
            "fallen_dwarves",
            "Fallen dwarves",
            "Lists unsettled restart groups, saved identities and per-dwarf raise steps. include_settled=true includes recent raised handles. Check after a restart; held or busy rows never permit fresh replacements. Never repeats a failed raise automatically.",
            object(
                json!({"include_settled":{"type":"boolean","default":false}}),
                &[],
            ),
            READ,
        ),
        tool(
            "raise_fallen",
            "Raise fallen dwarves",
            "Resumes the SAME sessions in their original worktrees. Dry run defaults true; show Karl the plan and wait for confirmation before passing plan_digest and dry_run=false. All skips parked and held dwarves. retry=true requires explicit ids and fresh proof the previous attempt is gone. Partial results may include not_started; dry-run those again. Needs Stronghold running for real raises.",
            object(
                json!({"ids":{"type":"array","items":{"type":"string"}},"all":{"type":"boolean"},"dry_run":{"type":"boolean","default":true},"retry":{"type":"boolean","default":false},"plan_digest":{"type":"string"}}),
                &[],
            ),
            ACTS,
        ),
        tool(
            "dismiss_fallen",
            "Dismiss fallen dwarves",
            "Dismisses named fallen dwarves. Held rows are released to normal graveyard reconciliation without a restart burial; proven absent unraised rows are buried with cause restart. Never closes a terminal.",
            object(
                json!({"ids":{"type":"array","items":{"type":"string"},"minItems":1}}),
                &["ids"],
            ),
            ACTS,
        ),
    ]
}
pub fn call(control: &mut dyn Control, name: &str, args: &Value) -> Option<ToolOutput> {
    if !crate::recovery::api::METHODS.contains(&name) {
        return None;
    }
    let result = if name == "raise_fallen" && args["dry_run"] == false {
        control
            .call(name, args.clone())
            .map_err(|e| format!("{e:?}"))
    } else {
        crate::recovery::api::call(name, args, None).map_err(|e| e.message)
    };
    Some(match result {
        Ok(v) => ToolOutput::ok(serde_json::to_string_pretty(&v).unwrap_or_default(), v),
        Err(e) => ToolOutput::error(e),
    })
}
