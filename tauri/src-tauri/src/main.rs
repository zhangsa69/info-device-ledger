#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::path::PathBuf;
use tauri::{Manager, WebviewUrl, WebviewWindowBuilder};

fn main() {
    tauri::Builder::default()
        .setup(|app| {
            let data = app.path().app_data_dir()?;
            std::fs::create_dir_all(&data)?;
            let web = resolve_web(app);
            let srv = ledger_server::build_app(&data, web);

            let (tx, rx) = std::sync::mpsc::channel::<u16>();
            std::thread::spawn(move || {
                let rt = tokio::runtime::Runtime::new().expect("tokio");
                rt.block_on(async move {
                    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.expect("bind");
                    let port = listener.local_addr().expect("addr").port();
                    tx.send(port).ok();
                    ledger_server::serve(srv, listener).await;
                });
            });
            let port = rx.recv().expect("port");
            let url: tauri::Url = format!("http://127.0.0.1:{port}/").parse()?;
            WebviewWindowBuilder::new(app, "main", WebviewUrl::External(url))
                .title("信息类设备管理系统")
                .inner_size(1320.0, 880.0)
                .min_inner_size(1024.0, 680.0)
                .background_color(tauri::window::Color(0xf4, 0xf6, 0xfa, 0xff))
                .build()?;
            Ok(())
        })
        .run(tauri::generate_context!())
        .expect("failed to run app");
}

fn resolve_web(app: &tauri::App) -> PathBuf {
    if let Ok(res) = app.path().resource_dir() {
        let p = res.join("web");
        if p.join("index.html").exists() {
            return p;
        }
    }
    PathBuf::from("../web")
}
