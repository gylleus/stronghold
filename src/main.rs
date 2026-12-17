//! Stronghold binary: sets up logging (stderr and the log file) and launches the eframe window.

use stronghold::{APP_NAME, StrongholdApp};

fn main() -> eframe::Result {
    // Metadata must be safe to read without opening a window or migrating data.
    if std::env::args().nth(1).as_deref() == Some("--build-info") {
        println!(
            "{}",
            serde_json::to_string(&stronghold::update::Build::current()).unwrap()
        );
        return Ok(());
    }
    let args: Vec<String> = std::env::args().skip(1).collect();
    // Header helpers must not migrate data, start logging or initialize the app.
    if let Some(code) = stronghold::mcp_auth::run_cli(&args) {
        std::process::exit(code);
    }
    if !args.starts_with(&["graveyard".into(), "archive".into()]) {
        stronghold::legacy::carry_over_data_dir();
    }
    let cli = stronghold::claude::hook::run_cli(&args)
        .or_else(|| stronghold::mail::hook::run_cli(&args))
        .or_else(|| stronghold::control::client::run_cli(&args))
        .or_else(|| stronghold::mcp::run_cli(&args))
        .or_else(|| stronghold::mcp::standup::run_cli(&args))
        .or_else(|| stronghold::lorekeeper::run_cli(&args))
        .or_else(|| stronghold::lorekeeper::archive::run_cli(&args))
        .or_else(|| stronghold::spawn::restricted_codex::run_cli(&args))
        .or_else(|| stronghold::playbook::run_cli(&args))
        .or_else(|| stronghold::notify::run_cli(&args))
        .or_else(|| stronghold::voice::tts::run_cli(&args))
        .or_else(|| stronghold::review::run_cli(&args))
        .or_else(|| stronghold::graveyard::run_cli(&args))
        .or_else(|| stronghold::recovery::api::run_cli(&args));
    if let Some(result) = cli {
        if let Err(e) = result {
            eprintln!("stronghold: {e:#}");
            std::process::exit(1);
        }
        return Ok(());
    }

    stronghold::logfile::init();
    stronghold::notify::init();
    stronghold::login_path::init();

    let options = eframe::NativeOptions {
        viewport: eframe::egui::ViewportBuilder::default()
            .with_title(APP_NAME)
            .with_inner_size([1280.0, 800.0])
            .with_min_inner_size([640.0, 400.0]),
        // A test instance with its own data dir keeps its UI state there too.
        persistence_path: stronghold::legacy::env_os("STRONGHOLD_DATA_DIR")
            .filter(|d| !d.is_empty())
            .map(|d| std::path::PathBuf::from(d).join("app.ron")),
        ..Default::default()
    };

    let auth = stronghold::mcp_auth::Service::production();
    let result = eframe::run_native(
        APP_NAME,
        options,
        Box::new(move |cc| {
            let mut app = StrongholdApp::new(cc);
            app.configure_mcp_auth(auth);
            Ok(Box::new(app))
        }),
    );
    if let Err(error) = stronghold::update::reopen_after_exit() {
        log::error!("Could not reopen Stronghold: {error}");
    }
    result
}
