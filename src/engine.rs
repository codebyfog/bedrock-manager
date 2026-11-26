use gtk::{gio, glib, prelude::*};
use std::{env, ffi::OsString, path::PathBuf};

pub fn setup(preview: bool, version: &str) -> Vec<OsString> {
    let mut args = words(&["setup", "--mc", if preview { "preview" } else { "release" }]);
    if !version.trim().is_empty() {
        args.extend(["--version".into(), version.trim().into()]);
    }
    args
}

pub fn words(values: &[&str]) -> Vec<OsString> {
    values.iter().map(OsString::from).collect()
}

pub fn import(files: Vec<PathBuf>) -> Vec<OsString> {
    let mut args = words(&["import", "--"]);
    args.extend(files.into_iter().map(PathBuf::into_os_string));
    args
}

pub async fn run(args: Vec<OsString>, cancel: Option<&gio::Cancellable>, mut on_line: impl FnMut(&str)) -> Result<(), String> {
    let launcher = gio::SubprocessLauncher::new(
        gio::SubprocessFlags::STDOUT_PIPE | gio::SubprocessFlags::STDERR_MERGE,
    );
    if let Some(cancel) = cancel {
        if cancel.is_cancelled() {
            return Err("Sign-in cancelled".into());
        }
        // Isolate the login worker and its HTTP client before exec.
        unsafe {
            launcher.set_child_setup(|| {
                if libc::setpgid(0, 0) != 0 {
                    libc::_exit(1);
                }
            });
        }
    }
    let program = env::current_exe()
        .map_err(|e| e.to_string())?
        .into_os_string();
    let engine_arg = OsString::from("--engine");
    let argv = [&program, &engine_arg]
        .into_iter()
        .chain(&args)
        .map(|s| s.as_os_str())
        .collect::<Vec<_>>();
    let child = launcher.spawn(&argv).map_err(|e| {
        format!(
            "Could not start {}. Could not launch the native worker.\n{e}",
            program.to_string_lossy()
        )
    })?;
    let handler = cancel.and_then(|cancel| {
        let worker = child.clone();
        cancel.connect_cancelled_local(move |_| {
            if let Some(pid) = worker.identifier().and_then(|id| id.parse::<i32>().ok()).filter(|pid| *pid > 1) {
                // The child is its own process-group leader (see setpgid above).
                unsafe { libc::kill(-pid, libc::SIGTERM); }
            }
        })
    });
    let stream = gio::DataInputStream::new(&child.stdout_pipe().expect("requested stdout pipe"));
    let read_result = loop {
        match stream.read_line_future(glib::Priority::DEFAULT).await {
            Ok(Some(line)) => on_line(&String::from_utf8_lossy(&line).replace('\0', "�")),
            Ok(None) => break Ok(()),
            Err(e) => break Err(e.to_string()),
        }
    };
    let exit = child.wait_check_future().await;
    if let (Some(cancel), Some(handler)) = (cancel, handler) {
        cancel.disconnect_cancelled(handler);
    }
    exit.map_err(|e| e.to_string())?;
    read_result
}

#[derive(Default)]
pub struct Catalog {
    pub stable: Vec<String>,
    pub preview: Vec<String>,
    edition: Option<bool>,
}

impl Catalog {
    pub fn accept(&mut self, line: &str) {
        if line.contains("(--mc ") {
            self.edition = match line.split_once("(--mc ").map(|(_, id)| id.trim_end()) {
                Some("release)") => Some(false),
                Some("preview)") => Some(true),
                _ => None,
            };
        } else if line.starts_with("    ") {
            let Some(build) = line.split_whitespace().next() else {
                return;
            };
            if !build
                .split('.')
                .all(|part| !part.is_empty() && part.bytes().all(|c| c.is_ascii_digit()))
            {
                return;
            }
            match self.edition {
                Some(true) => self.preview.push(build.to_owned()),
                Some(false) => self.stable.push(build.to_owned()),
                None => (),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn catalog_keeps_editions_separate() {
        let mut catalog = Catalog::default();
        for line in [
            "Minecraft for Windows  (--mc release)",
            "    1.20.4        installed",
            "Minecraft Preview for Windows  (--mc preview)",
            "    1.21.0",
            "    warning",
        ] {
            catalog.accept(line);
        }
        assert_eq!(catalog.stable, ["1.20.4"]);
        assert_eq!(catalog.preview, ["1.21.0"]);
    }
    #[test]
    fn newest_and_specific_builds() {
        assert_eq!(setup(false, " "), words(&["setup", "--mc", "release"]));
        assert_eq!(
            setup(true, " 1.2 "),
            words(&["setup", "--mc", "preview", "--version", "1.2"])
        );
    }
    #[test]
    fn file_arguments_keep_boundaries() {
        assert_eq!(
            import(vec!["a b.mcworld".into(), "-b.mcpack".into()]),
            words(&["import", "--", "a b.mcworld", "-b.mcpack"])
        );
    }
}
