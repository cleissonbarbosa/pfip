#![cfg(target_os = "linux")]

use std::fs;
use std::net::TcpListener;
use std::path::Path;
use std::process::Stdio;
use std::time::Duration;

use reqwest::StatusCode;
use serde_json::Value;
use tempfile::TempDir;
use tokio::process::{Child, Command};
use tokio::time::{sleep, timeout};

fn pfip(home: &Path, args: &[&str]) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_pfip"));
    command
        .args(args)
        .env("PFIP_HOME", home)
        .env("PFIP_KEY_BACKEND", "file")
        .env("TOKIO_WORKER_THREADS", "2")
        .kill_on_drop(true);
    command
}

async fn desktop_status(home: &Path) -> Value {
    let output = pfip(home, &["desktop-info"]).output().await.unwrap();
    assert!(output.status.success());
    serde_json::from_slice(&output.stdout).unwrap()
}

async fn init(home: &Path, port: u16) {
    let initialized = pfip(home, &["init"]).output().await.unwrap();
    assert!(initialized.status.success(), "pfip init failed");
    fs::write(
        home.join("config/config.toml"),
        format!("[server]\nport = {port}\n"),
    )
    .unwrap();
}

async fn start(home: &Path) -> Child {
    let child = pfip(home, &["serve"])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let pid = child.id().unwrap();
    timeout(Duration::from_secs(15), async {
        loop {
            let info = desktop_status(home).await;
            if info["state"] == "ready" {
                assert_eq!(info["pid"], pid);
                break;
            }
            sleep(Duration::from_millis(50)).await;
        }
    })
    .await
    .expect("desktop service must become ready");
    child
}

async fn stop(child: &mut Child) {
    let exited = Command::new("kill")
        .args(["-TERM", &child.id().unwrap().to_string()])
        .status()
        .await
        .unwrap();
    assert!(exited.success());
    let status = timeout(Duration::from_secs(10), child.wait())
        .await
        .expect("the service must stop while the dashboard stream is held open")
        .unwrap();
    assert!(status.success());
}

#[tokio::test]
async fn desktop_identifies_the_environment_and_restarts_with_a_dashboard_stream_open() {
    let home = TempDir::new().unwrap();
    let other = TempDir::new().unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();

    assert_eq!(desktop_status(home.path()).await["state"], "uninitialized");
    init(home.path(), port).await;
    init(other.path(), port).await;
    assert_eq!(desktop_status(home.path()).await["state"], "conflict");
    let failed_open = pfip(home.path(), &["open", "--desktop"])
        .output()
        .await
        .unwrap();
    assert!(!failed_open.status.success());
    assert!(failed_open.stdout.is_empty());

    drop(listener);
    assert_eq!(desktop_status(home.path()).await["state"], "stopped");
    let mut server = start(home.path()).await;
    assert_eq!(desktop_status(other.path()).await["state"], "conflict");
    let duplicate = pfip(home.path(), &["serve"]).output().await.unwrap();
    assert!(!duplicate.status.success());
    assert_eq!(
        desktop_status(home.path()).await["pid"],
        server.id().unwrap()
    );

    let login = pfip(home.path(), &["open", "--desktop"])
        .output()
        .await
        .unwrap();
    assert!(login.status.success());
    let login_url = std::str::from_utf8(&login.stdout).unwrap().trim();
    let http = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .no_proxy()
        .build()
        .unwrap();
    let login_response = http.get(login_url).send().await.expect("dashboard login");
    assert_eq!(login_response.status(), StatusCode::SEE_OTHER);
    let cookie = login_response.headers()["set-cookie"].to_str().unwrap();
    let mut events = http
        .get(format!("http://127.0.0.1:{port}/api/v1/events"))
        .header("Cookie", cookie.split(';').next().unwrap())
        .send()
        .await
        .expect("open dashboard event stream");
    assert_eq!(events.status(), StatusCode::OK);

    stop(&mut server).await;
    assert!(events.chunk().await.unwrap().is_none());
    assert_eq!(desktop_status(home.path()).await["state"], "stopped");
    let mut restarted = start(home.path()).await;
    stop(&mut restarted).await;
}
