# Quit and reopen Stronghold afterwards to run the new build.
# Release build → ~/Applications/Stronghold.app, with ~/.cargo/bin/stronghold linked to it.
install:
    scripts/install.sh

# Loads the Clan plugin from this checkout into Orca; it follows the folder as it changes.
# The first load prints an `--approve` command to re-run.
orca-plugin:
    orca plugin dev load orca-plugin

# Same as install, but leaves ~/.cargo/bin/stronghold alone.
install-app:
    scripts/install.sh --app-only

# Release build bundled into target/release/Stronghold.app, nothing installed.
bundle:
    cargo build --release
    scripts/bundle.py
