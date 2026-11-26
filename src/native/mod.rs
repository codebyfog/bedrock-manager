mod account;
mod content;
mod gameinput;
mod runtime;
mod xbox;
use anyhow::{Context, Result, bail, ensure};
use serde_json::Value;
use std::{
    env,
    ffi::{OsStr, OsString},
    fs::{self, File},
    io::Write,
    path::{Path, PathBuf},
    process::Command,
};
use tempfile::NamedTempFile;
use walkdir::WalkDir;

pub fn atomic(path: &Path, bytes: &[u8]) -> Result<()> {
    let dir = path.parent().context("Missing parent directory")?;
    fs::create_dir_all(dir)?;
    let mut tmp = NamedTempFile::new_in(dir)?;
    tmp.write_all(bytes)?;
    tmp.as_file().sync_all()?;
    tmp.persist(path)?;
    Ok(())
}
pub fn checked(cmd: &mut Command) -> Result<()> {
    let name = cmd.get_program().to_string_lossy().into_owned();
    let status = cmd
        .status()
        .with_context(|| format!("Could not start {name}"))?;
    ensure!(status.success(), "{name} exited with {status}");
    Ok(())
}
fn version(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 48
        && s.split('.').all(|p| {
            !p.is_empty() && p.bytes().all(|c| c.is_ascii_digit()) && p.parse::<u32>().is_ok()
        })
}
fn edition(s: &str) -> Result<&str> {
    ensure!(matches!(s, "release" | "preview"), "Unknown edition");
    Ok(s)
}
fn content_id(e: &str) -> &str {
    if e == "preview" {
        "98bd2335-9b01-4e4c-bd05-ccc01614078b"
    } else {
        "7792d9ce-355a-493c-afbd-768f4a77c3b0"
    }
}
fn sources(json: &Value, e: &str) -> Result<Vec<(String, Vec<String>)>> {
    let channel = json[e]
        .as_object()
        .context("Edition missing from catalog")?;
    let mut builds = Vec::new();
    for (v, values) in channel {
        if !version(v) {
            continue;
        }
        let urls: Vec<String> = values
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .filter(|s| {
                let Ok(u) = url::Url::parse(s) else {
                    return false;
                };
                matches!(u.scheme(), "http" | "https")
                    && u.host_str()
                        .is_some_and(|h| h.ends_with(".xboxlive.com") || h == "xboxlive.com")
                    && u.username().is_empty()
                    && u.password().is_none()
                    && u.port().is_none()
                    && u.path().to_ascii_lowercase().contains(content_id(e))
                    && u.path().to_ascii_lowercase().ends_with(".msixvc")
            })
            .map(str::to_owned)
            .collect();
        if !urls.is_empty() {
            builds.push((v.clone(), urls));
        }
    }
    builds.sort_by_cached_key(|(v, _)| {
        std::cmp::Reverse(
            v.split('.')
                .filter_map(|n| n.parse::<u32>().ok())
                .collect::<Vec<_>>(),
        )
    });
    Ok(builds)
}

pub struct InstalledVersion {
    pub edition: String,
    pub version: String,
    pub bytes: u64,
    pub active: bool,
}

pub fn installed_versions() -> Result<Vec<InstalledVersion>> {
    Backend::new()?.installations()
}

pub struct Backend {
    root: PathBuf,
}
impl Backend {
    fn new() -> Result<Self> {
        let root = gtk::glib::user_data_dir().join("bedrock-manager/native");
        use std::os::unix::fs::DirBuilderExt;
        fs::DirBuilder::new()
            .mode(0o700)
            .recursive(true)
            .create(&root)?;
        Ok(Self { root })
    }
    fn prefix(&self) -> PathBuf {
        self.root.join("compat/pfx")
    }
    fn active(&self) -> Result<(String, String)> {
        let text = fs::read_to_string(self.root.join("active"))
            .context("Install a version from Installation first")?;
        let (e, v) = text
            .trim()
            .split_once('/')
            .context("Invalid active installation")?;
        edition(e)?;
        ensure!(version(v), "Invalid active version");
        Ok((e.into(), v.into()))
    }
    fn games(&self) -> PathBuf {
        self.root.join("games")
    }
    fn catalog(&self) -> Result<Value> {
        let cache = self.root.join("catalog.json");
        let fetch = (|| -> Result<Value> {
            let out = Command::new("curl").args(["-q","--fail","--silent","--show-error","--location","--proto","=https","--proto-redir","=https","--max-time","30","--max-filesize","4194304","https://raw.githubusercontent.com/MinecraftBedrockArchiver/GdkLinks/master/urls.json"]).output()?;
            ensure!(out.status.success(), "Cannot reach the version catalog.");
            let v: Value = serde_json::from_slice(&out.stdout)?;
            for e in ["release", "preview"] {
                sources(&v, e)?;
            }
            atomic(&cache, &serde_json::to_vec(&v)?)?;
            Ok(v)
        })();
        fetch.or_else(|err| {
            eprintln!("Could not refresh the catalog. Checking the saved copy.");
            let bytes = fs::read(cache).map_err(|_| err)?;
            Ok(serde_json::from_slice(&bytes)?)
        })
    }
    fn installations(&self) -> Result<Vec<InstalledVersion>> {
        let active = self.active().ok();
        let mut rows = Vec::new();
        for e in ["release", "preview"] {
            let dir = self.games().join(e);
            if !dir.exists() {
                continue;
            }
            for f in fs::read_dir(dir)? {
                let f = f?;
                let v = f.file_name().to_string_lossy().into_owned();
                if !f.file_type()?.is_dir() || !version(&v) || !f.path().join(".ready").is_file() {
                    continue;
                }
                let size = WalkDir::new(f.path())
                    .into_iter()
                    .filter_map(Result::ok)
                    .filter(|f| f.file_type().is_file())
                    .filter_map(|f| f.metadata().ok())
                    .map(|m| m.len())
                    .sum::<u64>();
                rows.push(InstalledVersion {
                    active: active.as_ref().is_some_and(|(a, b)| a == e && b == &v),
                    edition: e.to_owned(),
                    version: v,
                    bytes: size,
                });
            }
        }
        rows.sort_by_cached_key(|r| (
            !r.active, r.edition.clone(),
            std::cmp::Reverse(r.version.split('.').filter_map(|n| n.parse::<u32>().ok()).collect::<Vec<_>>())
        ));
        Ok(rows)
    }
    fn installed(&self) -> Result<()> {
        let rows = self.installations()?;
        if rows.is_empty() {
            println!("No Minecraft build is installed.");
        }
        for r in rows {
            let marker = if r.active { " (in use)" } else { "" };
            println!("  {}  {:.2} GiB  {}{marker}", r.version, r.bytes as f64 / 1073741824.0, r.edition);
        }
        Ok(())
    }
    fn remove_installation(&self, e: &str, v: &str) -> Result<()> {
        edition(e)?;
        ensure!(version(v), "Invalid version");
        let games = self.games();
        let channel = games.join(e);
        let path = channel.join(v);
        for dir in [&games, &channel, &path] {
            ensure!(fs::symlink_metadata(dir)?.is_dir(), "Invalid installation directory");
        }
        ensure!(path.join(".ready").is_file(), "Version is not installed");
        let active = self.active().is_ok_and(|(a, b)| a == e && b == v);
        if active {
            content::backup_worlds(&self.root, &self.prefix(), e)?;
        }
        let removed = tempfile::Builder::new().prefix(".removing-").tempdir_in(&channel)?;
        let staged = removed.path().join("game");
        fs::rename(&path, &staged)?;
        if active {
            if let Err(error) = fs::remove_file(self.root.join("active")) {
                fs::rename(&staged, &path)?;
                return Err(error.into());
            }
        }
        removed.close().context("Could not finish removing game files")?;
        Ok(())
    }
    fn install(&self, e: &str, requested: Option<&str>) -> Result<()> {
        edition(e)?;
        if let Some(v) = requested {
            ensure!(version(v), "Invalid version");
            if self.games().join(e).join(v).join(".ready").is_file() {
                return self.activate(e, v);
            }
        }
        let mut builds = sources(&self.catalog()?, e)?;
        let (v, urls) = if let Some(v) = requested {
            builds
                .into_iter()
                .find(|x| x.0 == v)
                .context("Version is unavailable")?
        } else {
            ensure!(!builds.is_empty(), "The catalog contains no builds");
            builds.remove(0)
        };
        let dest = self.games().join(e).join(&v);
        if !dest.join(".ready").is_file() {
            ensure!(
                self.store_signed_in(),
                "Link your Microsoft Store account in Accounts first."
            );
            self.ensure_umu()?;
            let parent = dest.parent().unwrap();
            fs::create_dir_all(parent)?;
            let stage = tempfile::tempdir_in(parent)?;
            let xodus = self.xodus()?;
            println!("Downloading Minecraft {v}…");
            let mut installed = None;
            for url in urls {
                if checked(
                    self.store_command(&xodus)?
                        .arg("streaming")
                        .arg(&url)
                        .arg(stage.path()),
                )
                .is_ok()
                {
                    installed = game_root(stage.path());
                    if installed.is_some() {
                        break;
                    }
                }
            }
            let game=installed.context("The Store did not install a complete game. Check ownership, sign-in, and free space.")?;
            self.prepare(&game)?;
            atomic(&stage.path().join(".ready"), b"1")?;
            fs::rename(stage.path(), &dest)?;
        }
        self.activate(e, &v)
    }
    fn activate(&self, e: &str, v: &str) -> Result<()> {
        if self
            .active()
            .is_ok_and(|(old_e, old_v)| old_e == e && old_v != v)
        {
            content::backup_worlds(&self.root, &self.prefix(), e)?;
        }
        atomic(&self.root.join("active"), format!("{e}/{v}").as_bytes())
    }
    fn shortcut(&self) -> Result<()> {
        let cmd = desktop_exec(&env::current_exe()?)?;
        atomic(&gtk::glib::user_data_dir().join("applications/io.github.codebyfog.BedrockManager.Game.desktop"),format!("[Desktop Entry]\nType=Application\nName=Minecraft Bedrock\nExec=\"{cmd}\" --engine play\nIcon=io.github.codebyfog.BedrockManager\nTerminal=false\nCategories=Game;\n").as_bytes())
    }
}
fn desktop_exec(exe: &Path) -> Result<String> {
    let mut escaped = String::new();
    for c in exe
        .to_str()
        .context("Executable path is not UTF-8")?
        .chars()
    {
        ensure!(
            !c.is_control(),
            "Unsupported control character in executable path"
        );
        if "\\\"`$".contains(c) {
            escaped.push('\\');
        }
        if c == '%' {
            escaped.push('%');
        }
        escaped.push(c);
    }
    Ok(escaped.replace('\\', "\\\\"))
}
pub fn install_desktop() -> Result<()> {
    use std::os::unix::fs::PermissionsExt;
    let data = gtk::glib::user_data_dir();
    let dest = data.join("bedrock-manager/bedrock-manager");
    let source = env::current_exe()?;
    fs::create_dir_all(dest.parent().unwrap())?;
    let mut temp = NamedTempFile::new_in(dest.parent().unwrap())?;
    std::io::copy(&mut File::open(source)?, temp.as_file_mut())?;
    temp.as_file()
        .set_permissions(fs::Permissions::from_mode(0o755))?;
    temp.persist(&dest)?;
    atomic(
        &data.join("icons/hicolor/scalable/apps/io.github.codebyfog.BedrockManager.svg"),
        include_bytes!("../../data/bedrock-manager.svg"),
    )?;
    let old_icon = data.join("icons/hicolor/256x256/apps/io.github.codebyfog.BedrockManager.png");
    match fs::remove_file(old_icon) {
        Err(err) if err.kind() != std::io::ErrorKind::NotFound => return Err(err.into()),
        _ => {}
    }
    let entry = include_str!("../../data/io.github.codebyfog.BedrockManager.desktop").replace(
        "Exec=bedrock-manager",
        &format!("Exec=\"{}\"", desktop_exec(&dest)?),
    );
    atomic(
        &data.join("applications/io.github.codebyfog.BedrockManager.desktop"),
        entry.as_bytes(),
    )
}
fn game_root(dir: &Path) -> Option<PathBuf> {
    WalkDir::new(dir)
        .max_depth(5)
        .into_iter()
        .filter_map(Result::ok)
        .find(|e| {
            e.file_name() == "Minecraft.Windows.exe"
                && e.file_type().is_file()
                && e.path().parent().is_some_and(|p| {
                    p.join("AppxManifest.xml").is_file() || p.join("appxmanifest.xml").is_file()
                })
        })
        .and_then(|e| e.path().parent().map(Path::to_owned))
}
pub fn dispatch(args: &[OsString]) -> Result<()> {
    let b = Backend::new()?;
    let cmd = args.first().and_then(|s| s.to_str()).unwrap_or("");
    let arg = |i: usize| args.get(i).and_then(|s| s.to_str()).unwrap_or("");
    if cmd == "status" {
        match b.active() {
            Ok((e, v)) if b.games().join(&e).join(&v).join(".ready").is_file() => {
                println!("  {v} {e} (in use)")
            }
            _ => {
                let remaining = ["release", "preview"].iter().any(|e| {
                    fs::read_dir(b.games().join(e)).ok().is_some_and(|mut entries| {
                        entries.any(|f| f.is_ok_and(|f|
                            version(&f.file_name().to_string_lossy()) && f.path().join(".ready").is_file()
                        ))
                    })
                });
                if remaining {
                    println!("No active version selected.");
                } else {
                    println!("No Minecraft build is installed.");
                }
            }
        }
        return Ok(());
    }
    if cmd == "versions" && arg(1) == "--installed" {
        return b.installed();
    }
    let lock = File::options()
        .create(true)
        .truncate(false)
        .write(true)
        .open(b.root.join("operation.lock"))?;
    fs2::FileExt::try_lock_exclusive(&lock).context("Another launcher operation is in progress")?;
    match cmd {
        "versions" => {
            let data = b.catalog()?;
            for e in ["release", "preview"] {
                println!("Minecraft (--mc {e})");
                for (v, _) in sources(&data, e)? {
                    println!("    {v}");
                }
            }
            Ok(())
        }
        "setup" => {
            ensure!(arg(1) == "--mc", "Expected --mc");
            b.install(
                arg(2),
                if arg(3) == "--version" {
                    Some(arg(4))
                } else {
                    None
                },
            )
        }
        "activate" => {
            let e = edition(arg(1))?;
            let v = arg(2);
            ensure!(version(v) && b.games().join(e).join(v).join(".ready").is_file(), "Version is not installed");
            b.activate(e, v)
        }
        "remove" => b.remove_installation(arg(1), arg(2)),
        "store-login" => b.store_login(),
        "login" => b.xbox_login(),
        "play" => b.play(),
        "shortcut" => b.shortcut(),
        "doctor" => b.doctor(),
        "import" => {
            let files = args
                .iter()
                .skip(1)
                .skip_while(|s| s.as_os_str() == OsStr::new("--"))
                .collect::<Vec<_>>();
            ensure!(!files.is_empty(), "Select a content file");
            let (e, _) = b.active()?;
            for f in files {
                content::import(Path::new(f), &b.prefix(), &e)?;
            }
            Ok(())
        }
        _ => bail!("Unknown engine command"),
    }
}
pub use runtime::launch_guest;

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn removal_keeps_other_versions_and_player_data() {
        let tmp = tempfile::tempdir().unwrap();
        let backend = Backend { root: tmp.path().to_owned() };
        for channel in ["release", "preview"] {
            atomic(&backend.games().join(channel).join("1.2/.ready"), b"1").unwrap();
        }
        atomic(&backend.root.join("active"), b"release/1.2").unwrap();
        let world = backend.prefix().join("worlds/example");
        atomic(&world, b"saved").unwrap();
        assert!(backend.remove_installation("release", "../preview").is_err());
        backend.remove_installation("preview", "1.2").unwrap();
        assert!(backend.active().is_ok());
        backend.remove_installation("release", "1.2").unwrap();
        assert!(!backend.root.join("active").exists());
        assert!(backend.installations().unwrap().is_empty());
        assert_eq!(fs::read(world).unwrap(), b"saved");
    }

    #[test]
    fn trusted_catalog() {
        let key = content_id("release");
        let good = format!("http://assets1.xboxlive.com/{key}/asset.msixvc");
        let data = serde_json::json!({"release":{"1.2":[good],"1.10":[good],"1.13":[format!("https://other.example/{key}.msixvc")],"../bad":[good]}});
        let rows = sources(&data, "release").unwrap();
        assert_eq!(
            rows.iter().map(|x| x.0.as_str()).collect::<Vec<_>>(),
            ["1.10", "1.2"]
        );
    }
}
