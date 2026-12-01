//! Sends the paste key through a virtual keyboard on `/dev/uinput`.
//!
//! The device is created once at startup: compositors need a moment to pick
//! up a new input device, and a device made at paste time would lose the
//! first key presses.

use evdev::uinput::VirtualDevice;
use evdev::{AttributeSet, EventType, InputEvent, KeyCode};
use klistra_core::config::PasteKey;
use std::time::Duration;

pub struct Keyboard {
    dev: VirtualDevice,
}

const KEYS: &[KeyCode] = &[KeyCode::KEY_LEFTCTRL, KeyCode::KEY_LEFTSHIFT, KeyCode::KEY_V, KeyCode::KEY_INSERT, KeyCode::KEY_LEFT];

impl Keyboard {
    pub fn new() -> std::io::Result<Keyboard> {
        let mut keys = AttributeSet::<KeyCode>::new();
        for k in KEYS {
            keys.insert(*k);
        }
        let dev = VirtualDevice::builder()?.name("klistra virtual keyboard").with_keys(&keys)?.build()?;
        Ok(Keyboard { dev })
    }

    fn key(&mut self, k: KeyCode, down: bool) -> std::io::Result<()> {
        self.dev.emit(&[InputEvent::new(EventType::KEY.0, k.0, down as i32)])
    }

    fn chord(&mut self, mods: &[KeyCode], key: KeyCode) -> std::io::Result<()> {
        for m in mods {
            self.key(*m, true)?;
        }
        std::thread::sleep(Duration::from_millis(8));
        self.key(key, true)?;
        std::thread::sleep(Duration::from_millis(8));
        self.key(key, false)?;
        for m in mods.iter().rev() {
            self.key(*m, false)?;
        }
        Ok(())
    }

    pub fn paste(&mut self, how: PasteKey) -> std::io::Result<()> {
        match how {
            PasteKey::CtrlV => self.chord(&[KeyCode::KEY_LEFTCTRL], KeyCode::KEY_V),
            PasteKey::CtrlShiftV => self.chord(&[KeyCode::KEY_LEFTCTRL, KeyCode::KEY_LEFTSHIFT], KeyCode::KEY_V),
            PasteKey::ShiftInsert => self.chord(&[KeyCode::KEY_LEFTSHIFT], KeyCode::KEY_INSERT),
        }
    }

    /// Moves the caret left, for the `{cursor}` template variable.
    pub fn left(&mut self, times: usize) -> std::io::Result<()> {
        for _ in 0..times.min(10_000) {
            self.key(KeyCode::KEY_LEFT, true)?;
            self.key(KeyCode::KEY_LEFT, false)?;
            std::thread::sleep(Duration::from_millis(2));
        }
        Ok(())
    }
}
