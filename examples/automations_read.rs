//! Read a scratch automation and its history without launching an agent.

use stronghold::orca::OrcaClient;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let id = std::env::args()
        .nth(1)
        .ok_or("usage: automations_read <scratch-id>")?;
    let client = OrcaClient::new().without_sender_identity();
    let list = client.automations_list()?;
    let automation = list
        .automations
        .iter()
        .find(|a| a.id == id)
        .ok_or("automation not found")?;
    let runs = client.automations_runs(Some(&id))?;
    println!(
        "{}",
        serde_json::to_string_pretty(&serde_json::json!({"automation":automation,"runs":runs}))?
    );
    Ok(())
}
