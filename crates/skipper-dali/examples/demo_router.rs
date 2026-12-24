//! A made-up lighting router to try the driver and the screens with:
//! `cargo run -p skipper-dali --example demo_router -- 127.0.0.1:50000`.
//! One lamp in hall 1 is broken.

#[path = "../tests/common/mod.rs"]
mod common;

#[tokio::main(flavor = "current_thread")]
async fn main() {
    let bind = std::env::args().nth(1);
    let bind = bind.unwrap_or_else(|| "127.0.0.1:50000".into());
    let mut w = common::building();
    if let Some(d) = w.devices.get_mut("1.1.1.4") {
        d.state = 2;
    }
    let router = common::Router::start(&bind, w).await;
    println!("lighting router on {}", router.address);
    std::future::pending::<()>().await;
}
