use super::*;
use std::io::{Read, Seek, SeekFrom};
fn image_kind(bytes: &[u8]) -> Option<bool> {
    if bytes.get(..2)? != b"MZ" {
        return None;
    }
    let pe = u32::from_le_bytes(bytes.get(60..64)?.try_into().ok()?) as usize;
    if bytes.get(pe..pe + 4)? != b"PE\0\0" {
        return None;
    }
    Some(u16::from_le_bytes(bytes.get(pe + 22..pe + 24)?.try_into().ok()?) & 0x2000 != 0)
}
pub(super) fn install(msi: &Path, prefix: &Path) -> Result<()> {
    let mut ole = cfb::open(msi)?;
    let streams = ole
        .walk()
        .filter(|e| e.is_stream() && e.len() >= 4)
        .map(|e| e.path().to_owned())
        .collect::<Vec<_>>();
    for path in streams {
        let mut stream = ole.open_stream(path)?;
        let mut magic = [0; 4];
        stream.read_exact(&mut magic)?;
        if &magic != b"MSCF" {
            continue;
        }
        stream.seek(SeekFrom::Start(0))?;
        let mut cabinet = cab::Cabinet::new(stream)?;
        let names = cabinet
            .folder_entries()
            .flat_map(|folder| folder.file_entries().map(|f| f.name().to_owned()))
            .collect::<Vec<_>>();
        let (mut dlls, mut exes) = (Vec::new(), Vec::new());
        for name in names {
            let mut bytes = Vec::new();
            cabinet
                .read_file(&name)?
                .take(64 << 20)
                .read_to_end(&mut bytes)?;
            match image_kind(&bytes) {
                Some(true) => dlls.push(bytes),
                Some(false) => exes.push(bytes),
                None => (),
            }
        }
        ensure!(
            !dlls.is_empty() && !exes.is_empty(),
            "Unsupported GameInput redist"
        );
        dlls.sort_by_key(|b| std::cmp::Reverse(b.len()));
        exes.sort_by_key(|b| std::cmp::Reverse(b.len()));
        let base = prefix.join("drive_c/Program Files/Microsoft GameInput");
        for (path, bytes) in [
            (base.join("x64/GameInputRedist.dll"), dlls.first()),
            (base.join("x64/GameInputBridge.dll"), dlls.get(1)),
            (base.join("x86/GameInputRedist.dll"), dlls.get(2)),
            (base.join("x64/GameInputRedistService.exe"), exes.first()),
            (base.join("x64/GameInputRawInputProxy.exe"), exes.get(1)),
            (
                prefix.join("drive_c/windows/system32/GameInputRedist.dll"),
                dlls.first(),
            ),
        ] {
            if let Some(bytes) = bytes {
                atomic(&path, bytes)?;
            }
        }
        return Ok(());
    }
    bail!("The GameInput installer contains no cabinet")
}
