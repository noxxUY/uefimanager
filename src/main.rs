#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod backup;
mod files;
mod loadopt;
mod model;
mod system;
mod ui;

use std::sync::Arc;
use system::{System, demo::Demo, windows::Windows};

fn main() -> anyhow::Result<()> {
    // `--demo` runs on sample data and never touches the firmware.
    let has = |flag: &str| std::env::args().any(|a| a == flag);
    let sys: Arc<dyn System> = if has("--demo") {
        if has("--light") || has("--dark") {
            let _ = ui::theme::DEMO_DARK.set(has("--dark"));
        }
        Arc::new(Demo::new("demo")?)
    } else {
        Arc::new(Windows::new())
    };
    ui::start(sys);
    Ok(())
}
