use super::*;
use std::io;
fn users(prefix: &Path, e: &str) -> PathBuf {
    prefix
        .join("drive_c/users/steamuser/AppData/Roaming")
        .join(if e == "preview" {
            "Minecraft Bedrock Preview"
        } else {
            "Minecraft Bedrock"
        })
        .join("Users")
}
fn destination(prefix: &Path, e: &str, personal: bool) -> Result<PathBuf> {
    let users = users(prefix, e);
    if personal && users.exists() {
        let newest = fs::read_dir(&users)?
            .filter_map(Result::ok)
            .filter(|f| f.file_type().is_ok_and(|t| t.is_dir()))
            .map(|f| f.path().join("games/com.mojang"))
            .filter_map(|p| {
                Some((
                    fs::metadata(p.join("minecraftpe/options.txt"))
                        .ok()?
                        .modified()
                        .ok()?,
                    p,
                ))
            })
            .max();
        if let Some((_, p)) = newest {
            return Ok(p);
        }
    }
    Ok(users.join("Shared/games/com.mojang"))
}
pub(super) fn backup_worlds(root: &Path, prefix: &Path, e: &str) -> Result<()> {
    let users = users(prefix, e);
    if !users.exists() {
        return Ok(());
    }
    let backups = root.join("backups");
    fs::create_dir_all(&backups)?;
    let tmp = tempfile::Builder::new()
        .prefix("worlds-")
        .tempdir_in(&backups)?;
    let mut copied = false;
    for f in fs::read_dir(&users)? {
        let f = f?;
        if !f.file_type()?.is_dir() {
            continue;
        }
        let worlds = f.path().join("games/com.mojang/minecraftWorlds");
        if !worlds.is_dir() {
            continue;
        }
        for item in WalkDir::new(&worlds) {
            let item = item?;
            let out = tmp
                .path()
                .join(f.file_name())
                .join(item.path().strip_prefix(&worlds)?);
            if item.file_type().is_dir() {
                fs::create_dir_all(&out)?;
            } else if item.file_type().is_file() {
                fs::copy(item.path(), out)?;
                copied = true;
            }
        }
    }
    if copied {
        println!("World backup saved to {}", tmp.keep().display());
    }
    Ok(())
}
fn clean(s: &str) -> String {
    let n = s
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || " -_()".contains(c) {
                c
            } else {
                '_'
            }
        })
        .take(70)
        .collect::<String>();
    if n.trim().is_empty() {
        "Imported content".into()
    } else {
        n.trim().into()
    }
}
pub(super) fn import(file: &Path, prefix: &Path, e: &str) -> Result<()> {
    let ext = file
        .extension()
        .and_then(OsStr::to_str)
        .unwrap_or("")
        .to_lowercase();
    ensure!(
        matches!(
            ext.as_str(),
            "mcworld" | "mctemplate" | "mcpack" | "mcaddon" | "mcskin"
        ),
        "Unsupported file type"
    );
    let mut zip = zip::ZipArchive::new(File::open(file)?)?;
    let root = users(prefix, e);
    fs::create_dir_all(&root)?;
    let tmp = tempfile::tempdir_in(&root)?;
    let extracted = tmp.path().join("content");
    fs::create_dir(&extracted)?;
    let mut total = 0u64;
    ensure!(zip.len() <= 150_000, "Too many files in archive");
    for i in 0..zip.len() {
        let mut member = zip.by_index(i)?;
        let rel = member.enclosed_name().context("Invalid path in archive")?;
        ensure!(
            member.unix_mode().is_none_or(|m| m & 0o170000 != 0o120000),
            "Symbolic links are unsupported"
        );
        let to = extracted.join(rel);
        if member.is_dir() {
            fs::create_dir_all(to)?;
            continue;
        }
        total = total
            .checked_add(member.size())
            .context("Archive too large")?;
        ensure!(total <= 8 << 30, "Content exceeds 8 GiB");
        fs::create_dir_all(to.parent().unwrap())?;
        let mut out = File::create_new(to)?;
        io::copy(&mut member, &mut out)?;
    }
    let base = file
        .file_stem()
        .and_then(OsStr::to_str)
        .unwrap_or("Imported content");
    let mut moves = Vec::new();
    if ext == "mcworld" || ext == "mctemplate" {
        moves.push((
            extracted,
            if ext == "mcworld" {
                "minecraftWorlds"
            } else {
                "world_templates"
            },
            clean(base),
        ));
    } else {
        let mut manifests = WalkDir::new(&extracted)
            .into_iter()
            .filter_map(Result::ok)
            .filter(|f| f.file_type().is_file() && f.file_name() == "manifest.json")
            .map(|f| f.path().to_owned())
            .collect::<Vec<_>>();
        manifests.sort_by_key(|p| p.components().count());
        for mf in manifests {
            let dir = mf.parent().unwrap();
            if moves.iter().any(|(p, _, _)| dir.starts_with(p)) {
                continue;
            }
            let v: Value = serde_json::from_reader(File::open(&mf)?)?;
            let types = v["modules"]
                .as_array()
                .context("Pack manifest has no modules")?
                .iter()
                .filter_map(|m| m["type"].as_str())
                .collect::<Vec<_>>();
            let dest = if types.iter().any(|t| matches!(*t, "skin_pack" | "skins")) {
                "skin_packs"
            } else if types
                .iter()
                .any(|t| matches!(*t, "data" | "script" | "client_data"))
            {
                "behavior_packs"
            } else if types.contains(&"world_template") {
                "world_templates"
            } else {
                "resource_packs"
            };
            moves.push((
                dir.to_owned(),
                dest,
                clean(v["header"]["name"].as_str().unwrap_or(base)),
            ));
        }
        ensure!(!moves.is_empty(), "This pack contains no manifest.json");
    }
    let mut committed = Vec::new();
    let result = (|| -> Result<()> {
        for (src, kind, name) in moves {
            let parent = destination(
                prefix,
                e,
                matches!(kind, "minecraftWorlds" | "world_templates"),
            )?
            .join(kind);
            fs::create_dir_all(&parent)?;
            let mut dest = parent.join(&name);
            let mut index = 2;
            while dest.try_exists()? {
                dest = parent.join(format!("{name} ({index})"));
                index += 1;
            }
            fs::rename(&src, &dest)?;
            committed.push((src, dest));
        }
        Ok(())
    })();
    if result.is_err() {
        for (src, dest) in committed.iter().rev() {
            fs::rename(dest, src)?;
        }
    }
    result
}
