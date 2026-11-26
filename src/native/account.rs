use super::*;
use std::{
    os::unix::fs::DirBuilderExt,
    thread,
    time::{Duration, Instant},
};
pub(super) fn post(url: &str, headers: &[String], body: &[u8]) -> Result<Value> {
    use std::process::Stdio;
    let mut c = Command::new("curl");
    c.args([
        "-q",
        "--silent",
        "--show-error",
        "--proto",
        "=https",
        "--max-time",
        "30",
        "--max-filesize",
        "1048576",
        "--data-binary",
        "@-",
    ]);
    for h in headers {
        c.arg("--header").arg(h);
    }
    let mut child = c
        .arg(url)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()?;
    let write = child
        .stdin
        .take()
        .context("Missing HTTP input")?
        .write_all(body);
    let out = child.wait_with_output()?;
    write?;
    ensure!(
        out.status.success(),
        "The sign-in service could not be reached."
    );
    serde_json::from_slice(&out.stdout).context("The sign-in service sent an unreadable response.")
}
pub(super) fn form(url: &str, fields: &[(&str, &str)]) -> Result<Value> {
    let body = url::form_urlencoded::Serializer::new(String::new())
        .extend_pairs(fields.iter().copied())
        .finish();
    post(
        url,
        &["Content-Type: application/x-www-form-urlencoded".into()],
        body.as_bytes(),
    )
}
impl Backend {
    pub(super) fn store_command(&self, binary: &Path) -> Result<Command> {
        let home = self.root.join("store");
        fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(&home)?;
        let mut cmd = Command::new(binary);
        cmd.env("HOME", &home)
            .env("XDG_DATA_HOME", home.join("data"))
            .env("XDG_CACHE_HOME", home.join("cache"))
            .env("XDG_CONFIG_HOME", home.join("config"))
            .env_remove("XODUS_LOG");
        Ok(cmd)
    }
    pub(super) fn store_signed_in(&self) -> bool {
        fs::read_to_string(self.root.join("store/.xodus-keyring.ron"))
            .is_ok_and(|s| s.contains("\"user-tokens\"") && s.contains("\"user-DA\""))
    }
    pub(super) fn store_login(&self) -> Result<()> {
        if self.store_signed_in() {
            return Ok(());
        }
        checked(self.store_command(&self.xodus()?)?.arg("login"))?;
        ensure!(
            self.store_signed_in(),
            "Microsoft Store sign-in was closed before it finished."
        );
        Ok(())
    }
    pub(super) fn xbox_login(&self) -> Result<()> {
        let client = "0000000048183522";
        let response = form(
            "https://login.live.com/oauth20_connect.srf",
            &[
                ("client_id", client),
                ("scope", "service::user.auth.xboxlive.com::MBI_SSL"),
                ("response_type", "device_code"),
            ],
        )?;
        let device = response["device_code"]
            .as_str()
            .context("Microsoft did not issue a sign-in challenge")?;
        let code = response["user_code"]
            .as_str()
            .context("Missing sign-in code")?;
        ensure!(
            code.len() <= 20 && code.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-'),
            "Invalid sign-in code"
        );
        println!("Microsoft sign-in → https://www.microsoft.com/link code {code}");
        let end = Instant::now()
            + Duration::from_secs(response["expires_in"].as_u64().unwrap_or(900).min(1800));
        let mut delay = response["interval"].as_u64().unwrap_or(5).clamp(1, 60);
        while Instant::now() < end {
            thread::sleep(Duration::from_secs(delay));
            let result = form(
                "https://login.live.com/oauth20_token.srf",
                &[
                    ("client_id", client),
                    ("grant_type", "device_code"),
                    ("device_code", device),
                ],
            )?;
            if let Some(token) = result["refresh_token"].as_str() {
                ensure!(
                    !token.is_empty() && !token.chars().any(char::is_control),
                    "Invalid response from Microsoft"
                );
                return atomic(&self.root.join("xbox.session"), token.as_bytes());
            }
            match result["error"].as_str() {
                Some("authorization_pending") => (),
                Some("slow_down") => delay += 5,
                _ => {
                    bail!("Microsoft sign-in expired or was declined. Sign in again from Accounts.")
                }
            }
        }
        bail!("The Xbox sign-in code expired.")
    }
}
