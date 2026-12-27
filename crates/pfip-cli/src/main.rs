#[tokio::main]
async fn main() {
    // Only the binary opens the OS keyring; the library alone, as the tests run it, never does.
    pfip_cli::secrets::enable_system_keyring_from_env();
    if let Err(err) = pfip_cli::run_from_env().await {
        eprintln!("Erro: {err}");
        std::process::exit(1);
    }
}
