//! What differs between macOS and Windows: folders, dialogs, the clock, opening
//! things, and the local sockets mpv and Discord listen on.

#[cfg(target_os = "macos")]
pub use mac::*;
#[cfg(windows)]
pub use win::*;

use std::{fs, io, path::Path, process::Command};

/// A helper program that never flashes a console window.
pub fn command(program: impl AsRef<std::ffi::OsStr>) -> Command {
    #[allow(unused_mut)]
    let mut command = Command::new(program);
    #[cfg(windows)]
    std::os::windows::process::CommandExt::creation_flags(&mut command, 0x0800_0000);
    command
}

/// Keeps a folder with sign-ins to its owner. A Windows profile already is.
pub fn private_folder(path: &Path) -> io::Result<()> {
    #[cfg(unix)]
    fs::set_permissions(path, std::os::unix::fs::PermissionsExt::from_mode(0o700))?;
    #[cfg(not(unix))]
    fs::metadata(path)?;
    Ok(())
}

/// A new file only its owner can read.
pub fn private_file(path: &Path) -> io::Result<fs::File> {
    let mut options = fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    options.open(path)
}

/// Stops helpers of ours that outlived a crashed player: programs nobody owns any
/// more whose command line holds all of `marks`.
pub fn end_orphans(marks: &[&str]) {
    #[cfg(unix)]
    {
        let Ok(list) = Command::new("/bin/ps").args(["-axww", "-o", "pid=,ppid=,command="]).output() else { return };
        for line in String::from_utf8_lossy(&list.stdout).lines() {
            if let Some(pid) = orphan(line, marks) {
                let _ = Command::new("/bin/kill").arg(pid.to_string()).status();
                for _ in 0..30 {
                    if !Command::new("/bin/kill").args(["-0", &pid.to_string()]).stderr(std::process::Stdio::null()).status().is_ok_and(|s| s.success()) {
                        break;
                    }
                    std::thread::sleep(std::time::Duration::from_millis(100));
                }
            }
        }
    }
    #[cfg(not(unix))]
    let _ = marks;
}

/// The process of a line of `ps`, if it is an orphan with all the marks.
#[cfg(unix)]
fn orphan(line: &str, marks: &[&str]) -> Option<u32> {
    let (pid, rest) = line.trim_start().split_once(' ')?;
    let (parent, command) = rest.trim_start().split_once(' ')?;
    (parent == "1" && marks.iter().all(|mark| command.contains(mark))).then(|| pid.parse().ok())?
}

#[cfg(all(test, unix))]
mod tests {
    #[test]
    fn only_our_orphans_are_ended() {
        let marks = ["--idle=yes", "/mono-"];
        assert_eq!(super::orphan("  12     1 mpv --idle=yes --x=/tmp/mono-3.sock", &marks), Some(12));
        assert_eq!(super::orphan("  12   345 mpv --idle=yes --x=/tmp/mono-3.sock", &marks), None);
        assert_eq!(super::orphan("  12     1 mpv --idle=yes film.mkv", &marks), None);
    }
}

/// The names of keys as the keyboard of this system has them.
pub fn keys(text: &str) -> String {
    if cfg!(target_os = "macos") { text.to_string() } else { text.replace('⌘', "Ctrl") }
}

#[cfg(target_os = "macos")]
mod mac {
    use std::{io, path::{Path, PathBuf}, process::Command, time::Duration};

    fn home() -> PathBuf {
        PathBuf::from(std::env::var_os("HOME").unwrap_or_default())
    }

    pub fn data_folder() -> PathBuf {
        home().join("Library/Application Support/Mono")
    }

    pub fn downloads() -> PathBuf {
        home().join("Downloads")
    }

    fn date(format: &str) -> Option<String> {
        let out = Command::new("/bin/date").arg(format).output().ok()?;
        Some(String::from_utf8_lossy(&out.stdout).trim().to_string())
    }

    /// Today as the clock on the wall has it, «2026-12-22».
    pub fn today() -> Option<String> {
        date("+%Y-%m-%d").filter(|day| day.len() == 10)
    }

    pub fn hour() -> Option<u32> {
        date("+%H")?.parse().ok()
    }

    /// The languages of the system, the preferred one first.
    pub fn languages() -> String {
        let out = Command::new("/usr/bin/defaults").args(["read", "-g", "AppleLanguages"]).output();
        out.map(|o| String::from_utf8_lossy(&o.stdout).into_owned()).unwrap_or_default()
    }

    pub fn open(url: &str) -> io::Result<()> {
        Command::new("/usr/bin/open").arg(url).spawn().map(|_| ())
    }

    pub fn reveal(path: &Path) -> io::Result<()> {
        Command::new("/usr/bin/open").arg("-R").arg(path).spawn().map(|_| ())
    }

    fn pick(prompt: &str, types: &str) -> Option<PathBuf> {
        let script = format!("POSIX path of (choose file with prompt \"{prompt}\" of type {{{types}}})");
        let out = Command::new("/usr/bin/osascript").args(["-e", &script]).output().ok()?;
        out.status.success().then(|| PathBuf::from(String::from_utf8_lossy(&out.stdout).trim_end_matches('\n')))
    }

    pub fn pick_picture(prompt: &str) -> Option<PathBuf> {
        pick(prompt, "\"public.png\", \"public.jpeg\"")
    }

    pub fn pick_font(prompt: &str) -> Option<PathBuf> {
        pick(prompt, "\"public.opentype-font\", \"public.truetype-font\", \"public.truetype-collection-font\"")
    }

    pub type Pipe = std::os::unix::net::UnixStream;

    pub fn pipe_path(name: &str) -> PathBuf {
        std::env::temp_dir().join(name)
    }

    pub fn connect(path: &Path) -> io::Result<Pipe> {
        Pipe::connect(path)
    }

    pub fn read_timeout(pipe: &mut Pipe, limit: Duration) -> io::Result<()> {
        pipe.set_read_timeout(Some(limit))
    }
}

#[cfg(windows)]
mod win {
    use std::{
        ffi::OsStr,
        io::{self, Read, Write},
        os::windows::{ffi::OsStrExt, io::{AsRawHandle, FromRawHandle, OwnedHandle}},
        path::{Path, PathBuf},
        sync::Arc,
        time::Duration,
    };
    use windows::{
        Win32::{
            Foundation::{ERROR_IO_PENDING, HANDLE, WAIT_OBJECT_0},
            Globalization::GetUserDefaultLocaleName,
            Storage::FileSystem::{
                CreateFileW, FILE_FLAG_OVERLAPPED, FILE_GENERIC_READ, FILE_GENERIC_WRITE, FILE_SHARE_NONE,
                OPEN_EXISTING, ReadFile, WriteFile,
            },
            System::{
                IO::{CancelIoEx, GetOverlappedResult, OVERLAPPED},
                SystemInformation::GetLocalTime,
                Threading::{CreateEventW, INFINITE, WaitForSingleObject},
            },
            UI::{Shell::ShellExecuteW, WindowsAndMessaging::SW_SHOWNORMAL},
        },
        core::{PCWSTR, w},
    };

    fn wide(text: impl AsRef<OsStr>) -> Vec<u16> {
        text.as_ref().encode_wide().chain([0]).collect()
    }

    pub fn data_folder() -> PathBuf {
        PathBuf::from(std::env::var_os("APPDATA").unwrap_or_default()).join("Mono")
    }

    pub fn downloads() -> PathBuf {
        PathBuf::from(std::env::var_os("USERPROFILE").unwrap_or_default()).join("Downloads")
    }

    pub fn today() -> Option<String> {
        // SAFETY: fills and returns a plain structure.
        let t = unsafe { GetLocalTime() };
        Some(format!("{:04}-{:02}-{:02}", t.wYear, t.wMonth, t.wDay))
    }

    pub fn hour() -> Option<u32> {
        // SAFETY: as above.
        Some(unsafe { GetLocalTime() }.wHour as u32)
    }

    pub fn languages() -> String {
        let mut name = [0u16; 85];
        // SAFETY: the call writes into the buffer it is given, within its length.
        let length = unsafe { GetUserDefaultLocaleName(&mut name) };
        String::from_utf16_lossy(&name[..(length.max(1) - 1) as usize])
    }

    pub fn open(url: &str) -> io::Result<()> {
        let url = wide(url);
        // SAFETY: both strings end with a zero and outlive the call.
        let done = unsafe { ShellExecuteW(None, w!("open"), PCWSTR(url.as_ptr()), None, None, SW_SHOWNORMAL) };
        if done.0 as usize > 32 { Ok(()) } else { Err(io::Error::last_os_error()) }
    }

    pub fn reveal(path: &Path) -> io::Result<()> {
        // Explorer wants the quotes after the comma, so the argument goes in as is.
        let mut command = std::process::Command::new("explorer.exe");
        std::os::windows::process::CommandExt::raw_arg(&mut command, format!("/select,\"{}\"", path.display()));
        command.spawn().map(|_| ())
    }

    pub fn pick_picture(prompt: &str) -> Option<PathBuf> {
        rfd::FileDialog::new().set_title(prompt).add_filter("PNG, JPEG", &["png", "jpg", "jpeg"]).pick_file()
    }

    pub fn pick_font(prompt: &str) -> Option<PathBuf> {
        rfd::FileDialog::new().set_title(prompt).add_filter("OTF, TTF", &["otf", "ttf", "ttc"]).pick_file()
    }

    /// A named pipe that can be read on one thread while another one writes,
    /// which an ordinary file handle does not allow.
    pub struct Pipe {
        handle: Arc<OwnedHandle>,
        limit: u32,
    }

    pub fn pipe_path(name: &str) -> PathBuf {
        PathBuf::from(format!(r"\\.\pipe\{name}"))
    }

    pub fn connect(path: &Path) -> io::Result<Pipe> {
        let name = wide(path);
        // SAFETY: the name ends with a zero; the handle is owned from here on.
        let handle = unsafe {
            let access = (FILE_GENERIC_READ | FILE_GENERIC_WRITE).0;
            let raw = CreateFileW(PCWSTR(name.as_ptr()), access, FILE_SHARE_NONE, None, OPEN_EXISTING, FILE_FLAG_OVERLAPPED, None)?;
            OwnedHandle::from_raw_handle(raw.0)
        };
        Ok(Pipe { handle: Arc::new(handle), limit: INFINITE })
    }

    pub fn read_timeout(pipe: &mut Pipe, limit: Duration) -> io::Result<()> {
        pipe.limit = limit.as_millis() as u32;
        Ok(())
    }

    impl Pipe {
        pub fn try_clone(&self) -> io::Result<Pipe> {
            Ok(Pipe { handle: self.handle.clone(), limit: self.limit })
        }

        /// Starts a transfer and waits for it; one that takes too long is called off.
        fn wait(&self, limit: u32, start: impl FnOnce(HANDLE, *mut OVERLAPPED) -> windows::core::Result<()>) -> io::Result<usize> {
            let file = HANDLE(self.handle.as_raw_handle());
            // SAFETY: the event and the structure live until the transfer has ended:
            // every way out below first waits for it, called off or not.
            unsafe {
                let event = CreateEventW(None, true, false, None)?;
                let _event = OwnedHandle::from_raw_handle(event.0);
                let mut state = OVERLAPPED { hEvent: event, ..Default::default() };
                if let Err(error) = start(file, &mut state) {
                    if error.code() != ERROR_IO_PENDING.to_hresult() {
                        return Err(error.into());
                    }
                }
                let late = WaitForSingleObject(event, limit) != WAIT_OBJECT_0;
                if late {
                    let _ = CancelIoEx(file, Some(&state));
                }
                let mut moved = 0;
                match GetOverlappedResult(file, &state, &mut moved, true) {
                    Ok(()) => Ok(moved as usize),
                    Err(_) if late => Err(io::ErrorKind::TimedOut.into()),
                    Err(error) => Err(error.into()),
                }
            }
        }
    }

    impl Read for Pipe {
        fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
            // SAFETY: the buffer stays borrowed until `wait` returns.
            self.wait(self.limit, |file, state| unsafe { ReadFile(file, Some(buffer), None, Some(state)) })
        }
    }

    impl Write for Pipe {
        fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
            // SAFETY: as above.
            self.wait(INFINITE, |file, state| unsafe { WriteFile(file, Some(bytes), None, Some(state)) })
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }
}
