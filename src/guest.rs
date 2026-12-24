//! The panel's guest eye test (panel/src/guest_test.h): someone other than the headset's owner wears it for a few
//! minutes while the panel records their eyes. Whatever that wearer's eyes teach frameeyeosc must not stay for the
//! owner, so from the moment the panel binds HOLD_SOCKET_NAME in the status folder ("hand the headset over") until the
//! headset has been taken off after the test, frameeyeosc holds what it otherwise learns and keeps on its own:
//!   - the eyelid calibration (each eye's relaxed openness, LidCalibration) neither learns nor is saved, so the
//!     `calibration` file and the scales in use stay the owner's;
//!   - a gaze capture with gaze_source "eyeball" does not go into the eyeball maps (EyeballSetup::capture_done saves
//!     eyeball_map at every centre capture and every complete set). The panel asks for no capture during the test;
//!     this only keeps a capture from elsewhere (`--action`, a stray re-center) from saving the guest's eyes as the
//!     owner's map.
//! Nothing else changes: the samples go out as always (the guest's eyes move the avatar), and status.json says the
//! hold is on (`guest_hold`, and `guest_hold_until_off` once the panel has let go), so the panel can show it and write
//! into the test's record that frameeyeosc took it.
//!
//! Two stages:
//!   - Panel: the socket answers. It is looked at once every LOOK_INTERVAL: a datagram (PROBE) is sent to it, and the
//!     hold is on while one goes through (or the panel's queue is full: it is there but busy).
//!   - UntilOff: the panel let go (the test ended, the guest declined, the panel quit or crashed: a socket file left by
//!     a crashed panel refuses the datagram) while the guest may still wear the headset. The hold stays on until the
//!     headset has been off for OFF_RELEASE: no eye sample for that long (SteamVR stops the eye tracker), looked at once
//!     a second and also when the samples come back (GuestHold::sample), so a gap that ended between two looks counts
//!     too (on 2026-12-10 a 5.7 s gap slipped between them). Whoever wears it next is the owner again, and their wear
//!     starts as any new one (the eyelid calibration waits CAL_SETTLE again: tracking already counted as lost a second
//!     after the last sample). A marker file (UNTIL_OFF_MARKER) keeps this stage over a restart of frameeyeosc; counted
//!     from the restart then. A headset that keeps sending eye samples after it is set down (the eye server may start
//!     again with no camera behind them, openness pinned at 1.0) would never end it, so the owner can end it by hand
//!     on the panel ("the owner wears it": two presses, owner only): the panel binds RELEASE_SOCKET_NAME for a few
//!     seconds, and while the hold waits for the headset to come off frameeyeosc sends RELEASE_PROBE there at each
//!     look; one going through ends the hold here (the marker removed by frameeyeosc, never by the panel). Nothing in
//!     it reads the wearer: proximity and re-wear fire on a mere adjustment, the eye cameras' frames also stop while
//!     it is worn (eyecam-rec searching again, as for the eyes of another face), and Valve's openness pinned at 1.0 is
//!     no sign either (a relaxed open eye reads 1.000 on some SteamOS releases), so none of them ends the hold.

use std::io::ErrorKind;
use std::os::unix::fs::FileTypeExt;
use std::os::unix::net::UnixDatagram;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// The panel's socket in the status folder while a guest test holds the owner's learning.
pub const HOLD_SOCKET_NAME: &str = "guest-hold.sock";
/// The file in the status folder while the hold waits for the headset to come off (kept over a restart).
pub const UNTIL_OFF_MARKER: &str = "guest-hold.until-off";
/// What is sent to it to see that the panel is there: b"FEOH" and version 1 (5 bytes; the panel ignores it).
pub const PROBE: [u8; 5] = *b"FEOH\x01";
/// The panel's socket while the owner ends the UntilOff wait by hand.
pub const RELEASE_SOCKET_NAME: &str = "guest-release.sock";
/// What is sent to it (only in UntilOff): b"FEOR" and version 1 (5 bytes; the panel ignores it).
pub const RELEASE_PROBE: [u8; 5] = *b"FEOR\x01";
/// How often the socket is looked at.
const LOOK_INTERVAL: Duration = Duration::from_secs(1);
/// After the panel let go, the hold ends once no eye sample has come for this long: the headset taken off. The same as the panel's auto re-center's take-off (auto_recenter.h kOffSec, counted there from
/// status.json's `tracking` going false, a second after the last sample), so the hold is over before the panel takes the
/// next wear as the owner's.
pub const OFF_RELEASE: Duration = Duration::from_secs(5);

/// Where the hold is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stage {
    /// No guest test
    Free,
    /// The panel's socket answers
    Panel,
    /// The panel let go; held until the headset has been off OFF_RELEASE
    UntilOff,
}

/// Whether a guest test holds the owner's learning.
pub struct GuestHold {
    path: PathBuf,
    release: PathBuf,
    marker: PathBuf,
    socket: Option<UnixDatagram>,
    stage: Stage,
    looked: Option<Instant>,
    // When UntilOff began (the off time counts from here when no sample came since)
    until_off_since: Option<Instant>,
    // A gap of OFF_RELEASE or more between samples ended while the hold waited (GuestHold::sample)
    gap_off: bool,
}

impl GuestHold {
    /// `dir` is the status folder ($XDG_RUNTIME_DIR/frameeyeosc), where the panel binds the socket. A marker left there
    /// (frameeyeosc restarted while the hold waited for the headset to come off) starts it in UntilOff.
    pub fn new(dir: &Path) -> Self {
        let marker = dir.join(UNTIL_OFF_MARKER);
        let waiting = std::fs::symlink_metadata(&marker).is_ok_and(|meta| meta.is_file());
        Self {
            path: dir.join(HOLD_SOCKET_NAME),
            release: dir.join(RELEASE_SOCKET_NAME),
            marker,
            socket: None,
            stage: if waiting { Stage::UntilOff } else { Stage::Free },
            looked: None,
            until_off_since: waiting.then(Instant::now),
            gap_off: false,
        }
    }

    /// An eye sample came at `now`, the one before it at `previous` (None: none since frameeyeosc started). Call it
    /// before update, with every sample: a gap of OFF_RELEASE or more that ends while the hold waits for the headset
    /// to come off ends the hold at the look this makes due at once, even if it ended between two looks.
    pub fn sample(&mut self, now: Instant, previous: Option<Instant>) {
        if self.stage != Stage::UntilOff {
            return;
        }
        // (none since a restart while waiting: counted from the restart, as in update)
        let Some(from) = previous.or(self.until_off_since) else {
            return;
        };
        if now.saturating_duration_since(from) >= OFF_RELEASE {
            self.gap_off = true;
            self.looked = None;
        }
    }

    /// Whether update would look now.
    pub fn due(&self, now: Instant) -> bool {
        self.looked.is_none_or(|at| now.duration_since(at) >= LOOK_INTERVAL)
    }

    /// Look at the socket if it is time to, and end the hold once the headset has been off. `last_sample` is when the
    /// last eye sample came (None: none since frameeyeosc started). Returns the line for the journal when the stage
    /// changed.
    pub fn update(&mut self, now: Instant, last_sample: Option<Instant>) -> Option<&'static str> {
        if !self.due(now) {
            return None;
        }
        self.looked = Some(now);
        let answered = Self::send(&mut self.socket, &self.path, &PROBE);
        // (the owner ending the wait by hand: only looked at while waiting)
        let by_hand =
            !answered && self.stage == Stage::UntilOff && Self::send(&mut self.socket, &self.release, &RELEASE_PROBE);
        let next = match (self.stage, answered) {
            (_, true) => Stage::Panel,
            (Stage::Free, false) => Stage::Free,
            (Stage::Panel, false) => Stage::UntilOff,
            (Stage::UntilOff, false) if by_hand => Stage::Free,
            (Stage::UntilOff, false) => {
                // Off since the last sample (also one before the panel let go: the headset was off already), or since
                // the hold began waiting if none came since frameeyeosc started (a restart while waiting); or a gap
                // that long already ended (sample)
                let off_from = last_sample.or(self.until_off_since).unwrap_or(now);
                if self.gap_off || now.saturating_duration_since(off_from) >= OFF_RELEASE {
                    Stage::Free
                } else {
                    Stage::UntilOff
                }
            }
        };
        if next == self.stage {
            return None;
        }
        let was = self.stage;
        self.stage = next;
        self.gap_off = false;
        match next {
            Stage::UntilOff => {
                self.until_off_since = Some(now);
                let _ = std::fs::write(&self.marker, b"");
            }
            Stage::Panel | Stage::Free => {
                self.until_off_since = None;
                let _ = std::fs::remove_file(&self.marker);
            }
        }
        Some(if by_hand { Self::BY_HAND_LINE } else { Self::log_line(was, next) })
    }

    /// The line for the journal when the owner ended the wait by hand.
    pub const BY_HAND_LINE: &'static str = "Guest test over: the owner ended the hold by hand on the panel (the owner wears \
                                            it); eyelid calibration learns again, eyeball maps saved again";

    /// Whether the hold is on (as of the last look): the panel holds it, or it waits for the headset to come off.
    pub fn held(&self) -> bool {
        self.stage != Stage::Free
    }

    /// Whether the panel let go and the hold waits for the headset to come off.
    pub fn until_off(&self) -> bool {
        self.stage == Stage::UntilOff
    }

    /// The line for the journal when the stage changed from `was` to `now`.
    pub fn log_line(was: Stage, now: Stage) -> &'static str {
        match (was, now) {
            (_, Stage::Panel) => {
                "Guest test: the panel holds the owner's learning (eyelid calibration not learned or saved, eyeball \
                 maps not saved)"
            }
            (_, Stage::UntilOff) => {
                "Guest test: the panel let go; the owner's learning stays held until the headset has been off for 5 s"
            }
            (Stage::UntilOff, Stage::Free) => {
                "Guest test over: the headset was off for 5 s; eyelid calibration learns again (from the next wear, \
                 after it settles), eyeball maps saved again"
            }
            (_, Stage::Free) => "Guest test over: eyelid calibration learns again, eyeball maps saved again",
        }
    }

    // Whether `what` goes through to the panel's socket at `path` (a socket file there, someone reading it)
    fn send(socket: &mut Option<UnixDatagram>, path: &Path, what: &[u8]) -> bool {
        let is_socket = std::fs::symlink_metadata(path).is_ok_and(|meta| meta.file_type().is_socket());
        if !is_socket {
            return false;
        }
        if socket.is_none() {
            *socket = UnixDatagram::unbound()
                .and_then(|socket| socket.set_nonblocking(true).map(|()| socket))
                .ok();
        }
        let Some(socket) = socket.as_ref() else {
            return false;
        };
        match socket.send_to(what, path) {
            Ok(_) => true,
            // The panel is there, its queue full for the moment
            Err(error) if error.kind() == ErrorKind::WouldBlock => true,
            Err(_) => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn folder(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("frameeyeosc-guest-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn held_while_the_panel_listens_then_until_the_headset_is_off() {
        let dir = folder("listen");
        let mut hold = GuestHold::new(&dir);
        let start = Instant::now();
        // No socket: no hold
        assert_eq!(hold.update(start, Some(start)), None);
        assert!(!hold.held());
        // The panel binds it: on at the next look, not before
        let panel = UnixDatagram::bind(dir.join(HOLD_SOCKET_NAME)).unwrap();
        panel.set_nonblocking(true).unwrap();
        assert_eq!(hold.update(start + Duration::from_millis(500), Some(start)), None);
        assert!(hold.update(start + LOOK_INTERVAL, Some(start)).is_some());
        assert!(hold.held() && !hold.until_off());
        // The probe arrived as it is
        let mut buffer = [0u8; 16];
        let size = panel.recv(&mut buffer).unwrap();
        assert_eq!(&buffer[..size], &PROBE);
        // Still there: no change
        assert_eq!(hold.update(start + LOOK_INTERVAL * 2, Some(start + LOOK_INTERVAL * 2)), None);
        assert!(hold.held());
        // The panel closes it and removes the file (the test ended): still held, now until the headset comes off,
        // with the marker written
        drop(panel);
        fs::remove_file(dir.join(HOLD_SOCKET_NAME)).unwrap();
        let mut at = start + LOOK_INTERVAL * 3;
        assert!(hold.update(at, Some(at)).is_some());
        assert!(hold.held() && hold.until_off());
        assert!(dir.join(UNTIL_OFF_MARKER).is_file());
        // The guest keeps wearing it for a minute (samples all along): still held
        for _ in 0..60 {
            at += LOOK_INTERVAL;
            assert_eq!(hold.update(at, Some(at)), None);
        }
        assert!(hold.held());
        // Short gaps (the tracker's hiccups, a re-seat under 5 s) don't end it
        let last = at;
        at += Duration::from_secs(4);
        assert_eq!(hold.update(at, Some(last)), None);
        assert!(hold.held());
        // Off for 5 s: over, the marker gone
        at = last + OFF_RELEASE;
        assert!(hold.update(at, Some(last)).is_some());
        assert!(!hold.held());
        assert!(!dir.join(UNTIL_OFF_MARKER).exists());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_crashed_panel_holds_until_the_headset_is_off() {
        let dir = folder("stale");
        let mut hold = GuestHold::new(&dir);
        let start = Instant::now();
        let panel = UnixDatagram::bind(dir.join(HOLD_SOCKET_NAME)).unwrap();
        assert!(hold.update(start, Some(start)).is_some());
        // The panel dies: its socket file stays, nobody reads it. The guest still wears the headset: held
        drop(panel);
        assert!(dir.join(HOLD_SOCKET_NAME).exists());
        let at = start + LOOK_INTERVAL;
        assert!(hold.update(at, Some(at)).is_some());
        assert!(hold.until_off());
        // The headset was already off when the panel let go (no sample for a while): over at the next look
        let off = folder("stale-off");
        let mut quiet = GuestHold::new(&off);
        let panel = UnixDatagram::bind(off.join(HOLD_SOCKET_NAME)).unwrap();
        assert!(quiet.update(start, Some(start)).is_some());
        drop(panel);
        let late = start + Duration::from_secs(30);
        assert!(quiet.update(late, Some(start)).is_some());
        assert!(quiet.until_off());
        assert!(quiet.update(late + LOOK_INTERVAL, Some(start)).is_some());
        assert!(!quiet.held());
        // A plain file of that name is no hold either
        let plain_dir = folder("plain");
        fs::write(plain_dir.join(HOLD_SOCKET_NAME), "x").unwrap();
        let mut plain = GuestHold::new(&plain_dir);
        assert_eq!(plain.update(start, Some(start)), None);
        assert!(!plain.held());
        for d in [dir, off, plain_dir] {
            let _ = fs::remove_dir_all(&d);
        }
    }

    #[test]
    fn the_wait_for_the_headset_to_come_off_survives_a_restart() {
        let dir = folder("restart");
        let start = Instant::now();
        {
            let mut hold = GuestHold::new(&dir);
            let panel = UnixDatagram::bind(dir.join(HOLD_SOCKET_NAME)).unwrap();
            assert!(hold.update(start, Some(start)).is_some());
            drop(panel);
            fs::remove_file(dir.join(HOLD_SOCKET_NAME)).unwrap();
            assert!(hold.update(start + LOOK_INTERVAL, Some(start + LOOK_INTERVAL)).is_some());
            assert!(hold.until_off());
        }
        // frameeyeosc restarts while the guest still wears it: held from the start, samples keep it
        let mut hold = GuestHold::new(&dir);
        assert!(hold.held() && hold.until_off());
        let now = Instant::now();
        assert_eq!(hold.update(now, Some(now)), None);
        assert!(hold.held());
        // Without samples since the restart, the off time counts from the restart
        let mut fresh = GuestHold::new(&dir);
        let now = Instant::now();
        assert_eq!(fresh.update(now + Duration::from_secs(2), None), None);
        assert!(fresh.held());
        assert!(fresh.update(now + OFF_RELEASE + Duration::from_millis(10), None).is_some());
        assert!(!fresh.held());
        assert!(!dir.join(UNTIL_OFF_MARKER).exists());
        // ...and with it gone, a new start holds nothing
        assert!(!GuestHold::new(&dir).held());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_owner_ends_the_wait_by_hand() {
        let dir = folder("byhand");
        let mut hold = GuestHold::new(&dir);
        let mut at = Instant::now();
        // The release socket while the panel holds it: not looked at, still held
        let panel = UnixDatagram::bind(dir.join(HOLD_SOCKET_NAME)).unwrap();
        panel.set_nonblocking(true).unwrap();
        let release = UnixDatagram::bind(dir.join(RELEASE_SOCKET_NAME)).unwrap();
        release.set_nonblocking(true).unwrap();
        assert!(hold.update(at, Some(at)).is_some());
        at += LOOK_INTERVAL;
        assert_eq!(hold.update(at, Some(at)), None);
        assert!(hold.held() && !hold.until_off());
        let mut buffer = [0u8; 16];
        assert!(release.recv(&mut buffer).is_err());
        drop(release);
        fs::remove_file(dir.join(RELEASE_SOCKET_NAME)).unwrap();
        // The panel lets go; a headset that keeps sending samples (set down, still tracking): held for a minute
        drop(panel);
        fs::remove_file(dir.join(HOLD_SOCKET_NAME)).unwrap();
        at += LOOK_INTERVAL;
        assert!(hold.update(at, Some(at)).is_some());
        for _ in 0..60 {
            at += LOOK_INTERVAL;
            assert_eq!(hold.update(at, Some(at)), None);
        }
        assert!(hold.until_off() && dir.join(UNTIL_OFF_MARKER).is_file());
        // A stale release socket (a panel that crashed while asking): nothing
        let stale = UnixDatagram::bind(dir.join(RELEASE_SOCKET_NAME)).unwrap();
        drop(stale);
        at += LOOK_INTERVAL;
        assert_eq!(hold.update(at, Some(at)), None);
        assert!(hold.until_off());
        fs::remove_file(dir.join(RELEASE_SOCKET_NAME)).unwrap();
        // The owner presses "the owner wears it" and confirms: the panel binds the release socket; over at the next
        // look, the marker removed here, the probe as it is
        let release = UnixDatagram::bind(dir.join(RELEASE_SOCKET_NAME)).unwrap();
        release.set_nonblocking(true).unwrap();
        assert_eq!(hold.update(at + Duration::from_millis(500), Some(at)), None);
        at += LOOK_INTERVAL;
        assert_eq!(hold.update(at, Some(at)), Some(GuestHold::BY_HAND_LINE));
        assert!(!hold.held());
        assert!(!dir.join(UNTIL_OFF_MARKER).exists());
        let size = release.recv(&mut buffer).unwrap();
        assert_eq!(&buffer[..size], &RELEASE_PROBE);
        // Free: the release socket isn't looked at any more
        at += LOOK_INTERVAL;
        assert_eq!(hold.update(at, Some(at)), None);
        assert!(release.recv(&mut buffer).is_err());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_full_queue_still_holds() {
        let dir = folder("full");
        let mut hold = GuestHold::new(&dir);
        let start = Instant::now();
        // A panel that doesn't read (busy): the probes fill its queue, the hold stays with the panel
        let _panel = UnixDatagram::bind(dir.join(HOLD_SOCKET_NAME)).unwrap();
        let mut at = start;
        assert!(hold.update(at, Some(at)).is_some());
        for _ in 0..2000 {
            at += LOOK_INTERVAL;
            assert_eq!(hold.update(at, None), None);
        }
        assert!(hold.held() && !hold.until_off());
        let _ = fs::remove_dir_all(&dir);
    }

    /// A hold in UntilOff (the panel came and let go at `start`, samples until then), in a folder of its own.
    fn waiting(name: &str) -> (PathBuf, GuestHold, Instant) {
        let dir = folder(name);
        let mut hold = GuestHold::new(&dir);
        let start = Instant::now();
        let panel = UnixDatagram::bind(dir.join(HOLD_SOCKET_NAME)).unwrap();
        assert!(hold.update(start, Some(start)).is_some());
        drop(panel);
        fs::remove_file(dir.join(HOLD_SOCKET_NAME)).unwrap();
        let at = start + LOOK_INTERVAL;
        assert!(hold.update(at, Some(at)).is_some());
        assert!(hold.until_off());
        (dir, hold, at)
    }

    /// Samples every 11 ms from `from` to `to` (both included; the one before at `from`), with a look whenever one is
    /// due, as the main loop does; returns the first line, if any.
    fn samples(hold: &mut GuestHold, from: Instant, to: Instant) -> Option<&'static str> {
        let mut previous = Some(from);
        let mut at = from;
        while at <= to {
            hold.sample(at, previous);
            if let Some(line) = hold.update(at, Some(at)) {
                return Some(line);
            }
            previous = Some(at);
            at += Duration::from_millis(11);
        }
        None
    }

    #[test]
    fn a_gap_that_ends_between_two_looks_ends_the_hold() {
        // As on the headset on 2026-12-10: the samples stop, the looks a second apart see at most 4.9 s of it, and
        // they come back after 5.7 s (with the eye server's samples of a headset set down)
        let (dir, mut hold, at) = waiting("gap57");
        let last = at + Duration::from_millis(100);
        assert_eq!(samples(&mut hold, at, last), None);
        for look in 1..=5 {
            let now = at + LOOK_INTERVAL * look - Duration::from_millis(100);
            assert_eq!(hold.update(now, Some(last)), None, "look {look}");
        }
        assert!(hold.until_off());
        let back = last + Duration::from_millis(5700);
        // Not a look due by the second (the last at 4.9 s), but the gap makes one at once
        assert!(!hold.due(back - Duration::from_millis(200)));
        hold.sample(back, Some(last));
        let over = GuestHold::log_line(Stage::UntilOff, Stage::Free);
        assert_eq!(hold.update(back, Some(back)), Some(over));
        assert!(!hold.held());
        assert!(!dir.join(UNTIL_OFF_MARKER).exists());
        // And the samples that go on change nothing
        assert_eq!(samples(&mut hold, back, back + Duration::from_secs(3)), None);
        assert!(!hold.held());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn samples_for_minutes_keep_the_hold_and_a_gap_ends_it() {
        // A headset that keeps sending samples (worn, or set down with the eye server going on): held; a gap ends it
        let (dir, mut hold, at) = waiting("nocam");
        let last = at + Duration::from_secs(180);
        assert_eq!(samples(&mut hold, at, last), None);
        assert!(hold.until_off());
        assert_eq!(hold.update(last + Duration::from_millis(4900), Some(last)), None);
        assert!(hold.update(last + Duration::from_millis(5950), Some(last)).is_some());
        assert!(!hold.held());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn short_gaps_keep_the_hold() {
        // Gaps under 5 s that end between looks (or at one)
        let (dir, mut hold, mut at) = waiting("short");
        for gap_ms in [1500u64, 3200, 4500, 4990] {
            let last = at + Duration::from_millis(300);
            assert_eq!(samples(&mut hold, at, last), None);
            let mut look = last;
            while look + LOOK_INTERVAL < last + Duration::from_millis(gap_ms) {
                look += LOOK_INTERVAL;
                assert_eq!(hold.update(look, Some(last)), None, "{gap_ms}");
            }
            at = last + Duration::from_millis(gap_ms);
            hold.sample(at, Some(last));
            assert_eq!(hold.update(at, Some(at)), None, "{gap_ms}");
            assert!(hold.until_off(), "{gap_ms}");
        }
        let _ = fs::remove_dir_all(&dir);
        // A gap that ended while the panel still held it (the guest re-seated during the test) ends nothing later
        let dir = folder("gap-panel");
        let mut hold = GuestHold::new(&dir);
        let start = Instant::now();
        let panel = UnixDatagram::bind(dir.join(HOLD_SOCKET_NAME)).unwrap();
        panel.set_nonblocking(true).unwrap();
        assert!(hold.update(start, Some(start)).is_some());
        let back = start + Duration::from_secs(8);
        hold.sample(back, Some(start));
        assert_eq!(hold.update(back, Some(back)), None);
        drop(panel);
        fs::remove_file(dir.join(HOLD_SOCKET_NAME)).unwrap();
        let at = back + LOOK_INTERVAL;
        hold.sample(at, Some(at - Duration::from_millis(11)));
        assert!(hold.update(at, Some(at)).is_some());
        assert_eq!(samples(&mut hold, at, at + Duration::from_secs(10)), None);
        assert!(hold.until_off());
        let _ = fs::remove_dir_all(&dir);
    }
}
