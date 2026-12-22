//! The Tapiti website. `cargo run -p tapiti-site` serves it on <http://127.0.0.1:3000> (`HOST` and `PORT` override).

mod app;
mod docs;
mod floor;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    if std::env::args().any(|a| a == "--healthcheck") {
        std::process::exit(i32::from(!app::healthcheck()));
    }
    topcoat::start(app::router()).await?;
    Ok(())
}
