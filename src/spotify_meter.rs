use objc2::runtime::AnyObject;
use std::{
    ffi::c_void,
    ptr::NonNull,
    sync::mpsc::{self, RecvTimeoutError, Sender},
    thread,
    time::Duration,
};

unsafe extern "C" {
    fn spotify_audio_pid(web_view: *const AnyObject) -> i32;
    fn spotify_meter_open(pid: i32, waiting: *mut bool) -> *mut c_void;
    fn spotify_meter_read(meter: *mut c_void, energy: *mut f32, peak: *mut f32) -> bool;
    fn spotify_meter_close(meter: *mut c_void);
}

pub(super) fn audio_pid(web_view: &AnyObject) -> Option<i32> {
    let pid = unsafe { spotify_audio_pid(web_view) };
    (pid > 0).then_some(pid)
}

struct Meter(NonNull<c_void>);

impl Drop for Meter {
    fn drop(&mut self) {
        unsafe { spotify_meter_close(self.0.as_ptr()) };
    }
}

pub(super) fn worker(report: impl Fn(u64, f32, f32) + Send + 'static) -> Sender<(i32, u64)> {
    let (send, receive) = mpsc::channel::<(i32, u64)>();
    thread::spawn(move || {
        let mut meter = None;
        let mut last_pid = 0;
        let mut unavailable = false;
        loop {
            let request = match receive.recv_timeout(Duration::from_secs(2)) {
                Ok(request) => request,
                Err(RecvTimeoutError::Timeout) => {
                    meter = None;
                    continue;
                }
                Err(RecvTimeoutError::Disconnected) => break,
            };
            let (pid, revision) = receive.try_iter().last().unwrap_or(request);
            if pid != last_pid {
                last_pid = pid;
                unavailable = false;
                meter = None;
            }
            if meter.is_none() && !unavailable {
                let mut waiting = false;
                meter = NonNull::new(unsafe { spotify_meter_open(pid, &mut waiting) }).map(Meter);
                unavailable = meter.is_none() && !waiting;
            }
            if let Some(Meter(meter)) = &meter {
                let (mut energy, mut peak) = (0.0, 0.0);
                if unsafe { spotify_meter_read(meter.as_ptr(), &mut energy, &mut peak) } {
                    report(revision, energy, peak);
                }
            }
        }
    });
    send
}
