//! Convert one displayed Steam picture to a bounded BGRA bitmap. The decoder sees
//! one snapshot and the packaged runtime, in a namespace without network.

use foamy_helper::sandbox::{BpfFilter, Bwrap};
use foamy_helper::{child::Bounded, fs::read_file_limited, process};
use rustix::fs::{MemfdFlags, SealFlags, fcntl_add_seals, memfd_create};
use std::fs::File;
use std::io::{self, Seek, Write};
use std::os::fd::{AsRawFd, OwnedFd};
use std::path::Path;
use std::process::ExitCode;
use std::time::Duration;

const MAX_BYTES: u64 = 5 * 1024 * 1024;
const MAX_SIDE: u32 = 4096;
const MAX_PIXELS: u64 = 4 * 1024 * 1024;
const MAX_WIDTH: u32 = 256;
const MAX_HEIGHT: u32 = 384;
const MAX_PIXELS_OUT: usize = MAX_WIDTH as usize * MAX_HEIGHT as usize * 4;
const BMP_HEADER: usize = 14 + 108;
const PNG: &[u8] = b"\x89PNG\r\n\x1a\n";

fn snapshot(bytes: &[u8]) -> io::Result<File> {
    let mut file = File::from(memfd_create(
        "steam-art",
        MemfdFlags::CLOEXEC | MemfdFlags::ALLOW_SEALING,
    )?);
    file.write_all(bytes)?;
    fcntl_add_seals(
        &file,
        SealFlags::WRITE | SealFlags::GROW | SealFlags::SHRINK | SealFlags::SEAL,
    )?;
    Ok(file)
}

// Each invocation gets fresh read-only mounts of the same in-memory inputs.
// No Steam path, environment override, or writable home reaches ImageMagick.
fn magick(art: &mut File, policy: &mut File, filter: &OwnedFd) -> io::Result<Bounded> {
    art.rewind()?;
    policy.rewind()?;
    Ok(Bwrap::new("/usr/bin/bwrap")
        .unshare_all()
        .die_with_parent()
        .new_session()
        .cap_drop("ALL")
        .ro_bind("/usr", "/usr")
        .symlink("usr/lib", "/lib")
        .symlink("usr/lib", "/lib64")
        .dev("/dev")
        .arg("--ro-bind-data")
        .arg(art.as_raw_fd().to_string())
        .arg("/art")
        .arg("--ro-bind-data")
        .arg(policy.as_raw_fd().to_string())
        .arg("/etc/ImageMagick-7/policy.xml")
        .clearenv()
        .setenv("MAGICK_CONFIGURE_PATH", "/etc/ImageMagick-7")
        .setenv("OMP_NUM_THREADS", "1")
        .remount_ro("/")
        .seccomp(filter)
        .end_of_options()
        .bounded(["/usr/bin/magick"])
        .env_clear()
        .inherit_fd(&*art)
        .inherit_fd(&*policy)
        .timeout(Duration::from_secs(3))
        .rlimit(process::Resource::Core, 0)
        .rlimit(process::Resource::As, 384 << 20)
        .rlimit(process::Resource::Cpu, 2)
        .rlimit(process::Resource::Fsize, MAX_BYTES)
        .rlimit(process::Resource::Nofile, 64))
}

fn best_frame(sizes: &str, ico: bool, max_side: u32, max_pixels: u64) -> Option<usize> {
    let mut best = None;
    for (index, line) in sizes.lines().enumerate() {
        if index >= 32 || (!ico && index != 0) {
            return None;
        }
        let (w, h) = line.split_once(' ')?;
        let (w, h) = (w.parse::<u32>().ok()?, h.parse::<u32>().ok()?);
        let area = u64::from(w) * u64::from(h);
        if area == 0 || w.max(h) > max_side || area > max_pixels {
            return None;
        }
        if best.is_none_or(|(_, largest)| area > largest) {
            best = Some((index, area));
        }
    }
    best.map(|(i, _)| i)
}

// The sandbox emits one short geometry line and raw top-down BGRA pixels.
// Qt receives only our BITMAPV4HEADER and the exact pixel payload it declares.
fn bitmap(raw: &[u8]) -> Option<Vec<u8>> {
    let newline = raw.iter().take(8).position(|&b| b == b'\n')?;
    let (w, h) = std::str::from_utf8(&raw[..newline]).ok()?.split_once(' ')?;
    let (w, h) = (w.parse::<u32>().ok()?, h.parse::<u32>().ok()?);
    if !(1..=MAX_WIDTH).contains(&w) || !(1..=MAX_HEIGHT).contains(&h) {
        return None;
    }
    let pixels = &raw[newline + 1..];
    if pixels.len() != (w * h * 4) as usize {
        return None;
    }
    let size = BMP_HEADER + pixels.len();
    let mut bmp = Vec::with_capacity(size);
    bmp.extend_from_slice(b"BM");
    bmp.extend_from_slice(&(size as u32).to_le_bytes());
    bmp.extend_from_slice(&[0; 4]);
    bmp.extend_from_slice(&(BMP_HEADER as u32).to_le_bytes());
    bmp.extend_from_slice(&108u32.to_le_bytes());
    bmp.extend_from_slice(&w.to_le_bytes());
    bmp.extend_from_slice(&(-(h as i32)).to_le_bytes());
    bmp.extend_from_slice(&1u16.to_le_bytes()); // one plane
    bmp.extend_from_slice(&32u16.to_le_bytes());
    bmp.extend_from_slice(&3u32.to_le_bytes()); // BI_BITFIELDS
    bmp.extend_from_slice(&(pixels.len() as u32).to_le_bytes());
    bmp.extend_from_slice(&[0; 16]); // no resolution or colour table
    for mask in [0x00ff0000u32, 0x0000ff00, 0x000000ff, 0xff000000] {
        bmp.extend_from_slice(&mask.to_le_bytes());
    }
    bmp.extend_from_slice(&0x73524742u32.to_le_bytes()); // LCS_sRGB
    bmp.resize(BMP_HEADER, 0);
    bmp.extend_from_slice(pixels);
    Some(bmp)
}

fn decoder_output(command: Bounded) -> io::Result<Vec<u8>> {
    let out = command.run().map_err(|_| io::ErrorKind::Unsupported)?;
    if !out.success() {
        // Bubblewrap reports setup/exec failures with its own prefix.
        // Decoder diagnostics can contain image data; never forward them.
        return Err(if out.stderr.starts_with(b"bwrap:") {
            io::ErrorKind::Unsupported
        } else {
            io::ErrorKind::InvalidData
        }
        .into());
    }
    Ok(out.stdout)
}

fn thumbnail(path: &Path) -> io::Result<Vec<u8>> {
    let data = read_file_limited(path, MAX_BYTES)?;
    let invalid = || io::Error::from(io::ErrorKind::InvalidData);
    let coder = if data.starts_with(b"\xff\xd8\xff") {
        "JPEG"
    } else if data.starts_with(PNG) {
        "PNG"
    } else if data.starts_with(b"\0\0\x01\0") {
        "ICO"
    } else {
        return Err(invalid());
    };
    let mut art = snapshot(&data)?;
    let mut policy = snapshot(include_bytes!("steam_art_policy.xml"))?;
    // Bwrap rewinds this filter descriptor for each of the two sequential runs.
    let filter = BpfFilter::decoder()?.memfd()?;
    let info = decoder_output(
        magick(&mut art, &mut policy, &filter)?
            .args([
                "identify",
                "-ping",
                "-regard-warnings",
                "-format",
                "%w %h\n",
            ])
            .arg(format!("{coder}:/art"))
            .max_output(1024),
    )?;
    let frame = best_frame(
        std::str::from_utf8(&info).map_err(|_| invalid())?,
        coder == "ICO",
        MAX_SIDE,
        MAX_PIXELS,
    )
    .ok_or_else(invalid)?;
    let raw = decoder_output(
        magick(&mut art, &mut policy, &filter)?
            .arg("-regard-warnings")
            .arg(format!("{coder}:/art[{frame}]"))
            .args([
                "-auto-orient",
                "-thumbnail",
                "256x384>",
                "-colorspace",
                "sRGB",
                "-alpha",
                "set",
                "-depth",
                "8",
                "-format",
                "%w %h\n",
                "-write",
                "info:-",
                "BGRA:-",
            ])
            .max_output(MAX_PIXELS_OUT + 8),
    )?;
    let bmp = bitmap(&raw).ok_or_else(invalid)?;
    let encoded = Bounded::new("/usr/bin/base64")
        .arg("-w0")
        .stdin(bmp)
        .timeout(Duration::from_secs(1))
        .max_output((MAX_PIXELS_OUT + BMP_HEADER).div_ceil(3) * 4)
        .run()
        .map_err(|_| io::ErrorKind::Unsupported)?;
    if !encoded.success() {
        return Err(invalid());
    }
    Ok(encoded.stdout)
}

pub(crate) fn main(path: &Path) -> ExitCode {
    process::set_run_budget(Duration::from_secs(6));
    match thumbnail(path).and_then(|data| io::stdout().lock().write_all(&data)) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) if error.kind() == io::ErrorKind::Unsupported => ExitCode::from(3),
        Err(_) => ExitCode::FAILURE, // The delegate shows the game's fallback.
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bitmap_requires_one_complete_bgra_frame() {
        assert!(bitmap(b"1 1\nABCD").is_some());
        assert!(bitmap(b"1 1\nABC").is_none());
        assert!(bitmap(b"1 1\nABCDE").is_none());
        assert!(bitmap(b"0 1\n").is_none());
        assert!(bitmap(b"1 385\n").is_none());
    }

    #[test]
    fn frame_bounds_and_selection() {
        assert_eq!(best_frame("8 8\n16 16\n", true, 32, 256), Some(1));
        assert_eq!(best_frame("16 16\n", false, 32, 255), None);
        assert_eq!(best_frame("8 16\n", false, 15, 256), None);
    }
}
