pub mod auth;
pub mod command;
pub mod model;
pub mod providers;
pub mod state;
pub mod storage;

pub fn init_logging() {
    let _ = tracing_subscriber::fmt()
        .json()
        .with_writer(std::io::stderr)
        .with_max_level(tracing::Level::INFO)
        .try_init();
}
