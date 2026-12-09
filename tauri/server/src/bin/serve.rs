use ledger_server::{build_app, serve};
use std::path::PathBuf;

#[tokio::main]
async fn main() {
    let data = std::env::var("DATA_DIR").unwrap_or_else(|_| "/tmp/ledger-data".into());
    let web = std::env::var("WEB_DIR").unwrap_or_else(|_| "web".into());
    let port: u16 = std::env::var("PORT").ok().and_then(|v| v.parse().ok()).unwrap_or(8096);
    let app = build_app(PathBuf::from(&data).as_path(), PathBuf::from(web));
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", port)).await.unwrap();
    println!("listening on {port}");
    serve(app, listener).await;
}
