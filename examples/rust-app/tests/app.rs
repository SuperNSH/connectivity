use nsh_core::prelude::*;
use nsh_engine::{Clock, EngineConfig, Root};
use nsh_testing::Headless;
use std::time::SystemTime;

#[component]
pub fn TestApp() -> impl IntoElement {
    rust_app::screen(rust_app::fake())
}

#[test]
fn checks_and_refreshes_with_fake_backend() -> Result<(), String> {
    let config = EngineConfig {
        clock: Clock::manual(SystemTime::UNIX_EPOCH),
        ..EngineConfig::new(Root::of::<TestApp>())
    };
    let mut app = Headless::start(config).map_err(|e| format!("the engine did not start: {e}"))?;
    app.wait_for("idle")?;

    app.press("id:check").map_err(|e| e.to_string())?;
    app.wait_for("wifi")?;

    app.press("id:refresh").map_err(|e| e.to_string())?;
    app.wait_for("wifi reachable")?;
    Ok(())
}
