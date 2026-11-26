use super::*;
use sha2::{Digest, Sha256};
use std::os::unix::fs::{FileExt, PermissionsExt};
use std::{
    io::{self, Read},
    process::Stdio,
};

const RELEASES: &str = "https://github.com/Wyze3306/BedrockOnLinux/releases/download";
const UMU_URL: &str = "https://github.com/Open-Wine-Components/umu-launcher/releases/download/1.4.3/umu-launcher-1.4.3-zipapp.tar";
const UMU_ARCHIVE_SHA256: &str = "3f8fdc033f547afdb3408ea48ad07194769405148dcfa2b2f945b7fb368a33bb";
const UMU_SHA256: &str = "577181dbff2eccdaa78b411c0fd1aa7fde574028449c3e0e99f508536a76870e";

fn matches_umu(bytes: &[u8]) -> bool {
    Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect::<String>()
        == UMU_SHA256
}

fn find(root: &Path, name: &str) -> Result<PathBuf> {
    WalkDir::new(root)
        .max_depth(6)
        .into_iter()
        .filter_map(Result::ok)
        .find(|e| e.file_type().is_file() && e.file_name() == name)
        .map(|e| e.into_path())
        .with_context(|| format!("Missing {name} in runtime"))
}
fn download(url: &str, pin: &str, dir: &Path) -> Result<NamedTempFile> {
    let mut file = NamedTempFile::new_in(dir)?;
    let status = Command::new("curl")
        .args([
            "-q",
            "--fail",
            "--location",
            "--silent",
            "--show-error",
            "--retry",
            "2",
            "--connect-timeout",
            "20",
            "--proto",
            "=https",
            "--proto-redir",
            "=https",
            "--output",
        ])
        .arg(file.path())
        .arg(url)
        .status()
        .context("curl is required")?;
    ensure!(status.success(), "Download failed for {url}");
    let mut hash = Sha256::new();
    let mut buf = [0u8; 65536];
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hash.update(&buf[..n]);
    }
    ensure!(
        hash.finalize()
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect::<String>()
            == pin,
        "Integrity check failed for {url}"
    );
    Ok(file)
}
impl Backend {
    fn asset(&self, tag: &str, file: &str, pin: &str, entry: &str) -> Result<PathBuf> {
        let root = self.root.join("runtime");
        fs::create_dir_all(&root)?;
        let dest = root.join(tag);
        if dest.exists() {
            return find(&dest, entry);
        }
        println!("Preparing {entry}…");
        let archive = download(&format!("{RELEASES}/{tag}/{file}"), pin, &root)?;
        let tmp = tempfile::tempdir_in(&root)?;
        checked(
            Command::new("tar")
                .args(["--no-same-owner", "-xf"])
                .arg(archive.path())
                .arg("-C")
                .arg(tmp.path()),
        )?;
        find(tmp.path(), entry)?;
        fs::rename(tmp.path(), &dest)?;
        find(&dest, entry)
    }
    pub(super) fn xodus(&self) -> Result<PathBuf> {
        self.asset(
            "xodus-64d39eb87a56-p11",
            "xodus-cli-64d39eb87a56-p11.tar.gz",
            "adb23afbcf6315b4278ec01e06ee9d512a3ea705d0ed182c26d9a1a5952d853a",
            "xodus-cli",
        )
    }
    fn proton(&self) -> Result<PathBuf> {
        let entry = self.asset(
            "engine-wow64-archs-native22",
            "GDK-Proton-xuser-wow64-archs-native22.tar.gz",
            "46927aa8d180c7151a6240c5e2196136cd515041292dd848218ea809284cb3ed",
            "proton",
        )?;
        Ok(entry.parent().unwrap().into())
    }
    pub(super) fn ensure_umu(&self) -> Result<PathBuf> {
        ensure!(
            gtk::glib::find_program_in_path("python3").is_some(),
            "Python 3 is required by the UMU runtime."
        );
        let dir = self.root.join("runtime/umu");
        let path = dir.join("umu-run");
        if fs::read(&path).is_ok_and(|bytes| matches_umu(&bytes)) {
            return Ok(path);
        }
        fs::create_dir_all(&dir)?;
        println!("Downloading UMU runtime…");
        let archive = download(UMU_URL, UMU_ARCHIVE_SHA256, &dir)?;
        let tmp = tempfile::tempdir_in(&dir)?;
        checked(
            Command::new("tar")
                .args(["--no-same-owner", "-xf"])
                .arg(archive.path())
                .arg("-C")
                .arg(tmp.path()),
        )?;
        let bytes = fs::read(find(tmp.path(), "umu-run")?)?;
        ensure!(matches_umu(&bytes), "UMU executable integrity check failed.");
        atomic(&path, &bytes)?;
        Ok(path)
    }
    fn umu(&self) -> Result<Command> {
        let mut c = Command::new("python3");
        c.arg(self.ensure_umu()?);
        fs::create_dir_all(self.prefix())?;
        c.env("WINEPREFIX", self.prefix())
            .env("PROTONPATH", self.proton()?)
            .env("PROTON_USE_WOW64", "1")
            .env("GAMEID", "umu-default")
            .env("PROTON_VERB", "run")
            .env("VKD3D_CONFIG", "force_raw_va_cbv")
            .env(
                "WINEDLLOVERRIDES",
                "cryptbase=n,b;vrclient=;vrclient_x64=;amd_ags_x64=",
            );
        if self
            .prefix()
            .join("drive_c/Program Files/Microsoft GameInput/x64/GameInputRedist.dll")
            .is_file()
        {
            c.env(
                "WINEDLLOVERRIDES",
                "cryptbase=n,b;gameinput=d;vrclient=;vrclient_x64=;amd_ags_x64=",
            );
        }
        Ok(c)
    }
    fn registry(&self, text: &str) -> Result<()> {
        let mut file = tempfile::Builder::new()
            .suffix(".reg")
            .tempfile_in(&self.root)?;
        file.write_all(&[0xff, 0xfe])?;
        for ch in text
            .replace("\r\n", "\n")
            .replace('\n', "\r\n")
            .encode_utf16()
        {
            file.write_all(&ch.to_le_bytes())?;
        }
        let path = format!("Z:{}", file.path().to_string_lossy().replace('/', "\\"));
        checked(
            self.umu()?
                .args(["regedit", "/S", &path])
                .stdout(Stdio::null())
                .stderr(Stdio::null()),
        )
    }
    pub(super) fn prepare(&self, game: &Path) -> Result<()> {
        let helper = self.asset(
            "xcurl-504bb166e4e7",
            "openssl-xcurl-set-504bb166e4e7.tar.gz",
            "504bb166e4e737ad81c3ac8e7a917740b28478f69acd89e538c3bf921c29523f",
            "xcurl-cashim.dll",
        )?;
        let libs = helper.parent().unwrap();
        let system = self.prefix().join("drive_c/windows/system32");
        fs::create_dir_all(&system)?;
        fs::copy(libs.join("cryptbase.dll"), system.join("cryptbase.dll"))?;
        checked(self.umu()?.arg("wineboot").arg("-u"))?;
        let msi = game.join("Installers/GameInputRedist.msi");
        if msi.is_file() {
            super::gameinput::install(&msi, &self.prefix())?;
        }
        self.registry(include_str!("prefix.reg"))?;
        for f in fs::read_dir(libs)? {
            let f = f?;
            if !f.file_type()?.is_file() {
                continue;
            }
            let name = f.file_name();
            let Some(n) = name.to_str() else { continue };
            if n.ends_with(".dll") && n != "cryptbase.dll" && n != "xcurl-cashim.dll" {
                fs::copy(f.path(), game.join(n))?;
            }
        }
        fs::copy(&helper, game.join("XCurl.dll"))?;
        fs::copy(&helper, game.join("Xcurl.dll"))?;
        fs::copy(libs.join("libcurl-4.dll"), game.join("xcurl_real.dll"))?;
        if libs.join("cryptbase.dll").is_file() {
            fs::copy(
                libs.join("cryptbase.dll"),
                self.prefix().join("drive_c/windows/system32/cryptbase.dll"),
            )?;
        }
        let http = download(
            "https://github.com/minecraft-linux/mcpelauncher-gdk-dependencies/releases/download/v0.0.0/libHttpClient.GDK.dll",
            "718f0c6842c8e35d7cac5c18ec025404c83be03ec035f0d3904e70d6508b9e24",
            &self.root,
        )?;
        fs::copy(http.path(), game.join("libHttpClient.GDK.dll"))?;
        let cert = ["/etc/ssl/certs/ca-certificates.crt", "/etc/ssl/cert.pem"]
            .into_iter()
            .map(Path::new)
            .find(|p| p.is_file())
            .context("System CA certificates missing")?;
        fs::copy(cert, game.join("cacert.pem"))?;
        let cert_dir = game.join("etc/ssl/certs");
        fs::create_dir_all(&cert_dir)?;
        fs::copy(cert, cert_dir.join("ca-bundle.crt"))?;
        Ok(())
    }
    pub(super) fn play(&self) -> Result<()> {
        let (e, v) = self.active()?;
        let game =
            game_root(&self.games().join(e).join(v)).context("Installed game is incomplete")?;
        ensure!(
            self.store_signed_in(),
            "Link your Microsoft Store account in Accounts first."
        );
        let pending = self.root.join("xbox.session");
        let mut online = None;
        if pending.exists() {
            match self.online_session() {
                Ok(payload) => online = Some(payload),
                Err(err) => println!(
                    "Xbox online services unavailable: {err}. Continuing in single-player mode."
                ),
            }
            let token = fs::read_to_string(&pending)?;
            ensure!(
                !token.chars().any(char::is_control),
                "Invalid Xbox sign-in data"
            );
            let value = token.replace('\\', "\\\\").replace('"', "\\\"");
            let reg = format!(
                "Windows Registry Editor Version 5.00\r\n\r\n[HKEY_LOCAL_MACHINE\\Software\\Wine\\WineGDK]\r\n\"RefreshToken\"=\"{value}\"\r\n"
            );
            self.registry(&reg)?;
        }
        let exe = game.join("Minecraft.Windows.exe");
        let mut magic = [0; 2];
        File::open(&exe)?.read_exact(&mut magic)?;
        if &magic == b"MZ" {
            let mut c = self.umu()?;
            if let Some(payload) = &online {
                c.env(
                    "WINEGDK_PREAUTH_DEVICE",
                    format!("Z:{}", payload.path().to_string_lossy().replace('/', "\\")),
                );
            }
            return checked(c.current_dir(&game).arg(exe));
        }
        ensure!(
            game.join(".xodus-streaming.msixvc").is_file(),
            "The package cache is missing. Install the game again."
        );
        let mut cmd = self.store_command(&self.xodus()?)?;
        let stage = tempfile::Builder::new()
            .prefix("bedrock-")
            .permissions(fs::Permissions::from_mode(0o700))
            .tempdir_in("/dev/shm")
            .context("Cannot create private game runtime directory in RAM")?;
        let command = self.umu()?;
        for (k, val) in command.get_envs() {
            if let Some(v) = val {
                cmd.env(k, v);
            }
        }
        cmd.env("BEDROCK_UMU_RUN", command.get_args().next().context("Missing UMU path")?);
        cmd.env("BEDROCK_GUEST_STAGE", stage.path()).env(
            "BEDROCK_REAL_HOME",
            env::var_os("HOME").context("Missing HOME")?,
        );
        for k in ["XDG_DATA_HOME", "XDG_CONFIG_HOME", "XDG_CACHE_HOME"] {
            if let Some(v) = env::var_os(k) {
                cmd.env(format!("BEDROCK_REAL_{k}"), v);
            }
        }
        if let Some(payload) = &online {
            cmd.env(
                "WINEGDK_PREAUTH_DEVICE",
                format!("Z:{}", payload.path().to_string_lossy().replace('/', "\\")),
            );
        }
        cmd.current_dir(&game)
            .arg("run")
            .arg(&game)
            .arg(env::current_exe()?);
        checked(&mut cmd)
    }
    pub(super) fn doctor(&self) -> Result<()> {
        let mut missing = Vec::new();
        for name in ["curl", "tar", "python3", "vulkaninfo"] {
            let present = gtk::glib::find_program_in_path(name).is_some();
            println!("{}  {name}", if present { "Available" } else { "Missing" });
            if !present && name != "vulkaninfo" {
                missing.push(name);
            }
        }
        let display = env::var_os("DISPLAY").is_some() || env::var_os("WAYLAND_DISPLAY").is_some();
        println!(
            "Graphical session: {}",
            if display { "available" } else { "not detected" }
        );
        if let Some(tool) = gtk::glib::find_program_in_path("vulkaninfo") {
            checked(Command::new(tool).arg("--summary"))?;
        }
        ensure!(
            missing.is_empty(),
            "Install the missing components: {}",
            missing.join(", ")
        );
        Ok(())
    }
}
pub fn launch_guest(stage: &OsStr) -> Result<()> {
    let dir = Path::new(stage);
    ensure!(
        dir.starts_with("/dev/shm") && dir.is_dir(),
        "Invalid game staging directory"
    );
    let mapping =
        env::var("WINE_DLL_FILE_MAP").context("Xodus did not supply the licensed game image")?;
    let mut map = Vec::new();
    let mut exe = None;
    for entry in mapping.split('|') {
        let (fd, name) = entry.split_once(':').context("Malformed runtime mapping")?;
        let fd = fd.parse::<u32>()?;
        ensure!(fd > 2, "Invalid game descriptor");
        let src = File::open(format!("/proc/self/fd/{fd}"))?;
        let mut dst = NamedTempFile::new_in(dir)?;
        io::copy(&mut io::BufReader::new(src), dst.as_file_mut())?;
        if name
            .rsplit('\\')
            .next()
            .is_some_and(|n| n.eq_ignore_ascii_case("Minecraft.Windows.exe"))
        {
            reserve_game_stack(dst.as_file())?;
        }
        let (_, path) = dst.keep()?;
        map.push(format!("{}:{name}", path.display()));
        if name
            .rsplit('\\')
            .next()
            .is_some_and(|n| n.eq_ignore_ascii_case("Minecraft.Windows.exe"))
        {
            exe = Some(name.to_owned());
        }
    }
    let target = exe
        .or_else(|| env::args().nth(1))
        .context("No executable supplied by Xodus")?;
    let mut run = Command::new("python3");
    run.arg(env::var_os("BEDROCK_UMU_RUN").context("Missing managed UMU path")?);
    run.env_remove("BEDROCK_GUEST_STAGE")
        .env("WINE_DLL_FILE_MAP", map.join("|"))
        .env(
            "HOME",
            env::var_os("BEDROCK_REAL_HOME").context("Missing game home")?,
        )
        .arg(target);
    for k in ["XDG_DATA_HOME", "XDG_CONFIG_HOME", "XDG_CACHE_HOME"] {
        run.env_remove(k);
        if let Some(v) = env::var_os(format!("BEDROCK_REAL_{k}")) {
            run.env(k, v);
        }
    }
    checked(&mut run)
}

// WineGDK needs 16 MiB of stack for the Bedrock main thread. Only adjust the private launch copy.
fn reserve_game_stack(image: &File) -> Result<()> {
    let mut head = [0; 64];
    if image.read_at(&mut head, 0)? != 64 || head.get(..2) != Some(b"MZ") {
        return Ok(());
    }
    let pe = u64::from(u32::from_le_bytes(head[60..64].try_into()?));
    let mut header = [0; 104];
    if image.read_at(&mut header, pe)? != header.len()
        || &header[..4] != b"PE\0\0"
        || &header[24..26] != b"\x0b\x02"
    {
        return Ok(());
    }
    let old = u64::from_le_bytes(header[96..104].try_into()?);
    if old < 16 * 1024 * 1024 {
        image.write_all_at(&16777216u64.to_le_bytes(), pe + 96)?;
    }
    Ok(())
}
