//! Route already mapped controller frames. The keyboard and mouse attached to
//! the seat go straight to Weston. Never combine them with the gamepads here.
use gizlet_device_input::{bits, Button, Frame, InputConfig, BUTTONS, GUIDE};
use std::fmt::Write;
use std::time::Duration;

use Button::*;

pub(super) fn controller_config(mut config: InputConfig) -> InputConfig {
    // A profile can list arbitrary positions, including the system's Guide/FN.
    for positions in &mut config.gamepad {
        positions.retain(|&position| position != GUIDE);
    }
    config
}

const LEFT: u16 = 272;
const RIGHT: u16 = 273;
const ESC: u16 = 1;
const TAB: u16 = 15;
const CTRL: u16 = 29;
const SHIFT: u16 = 42;
const ALT: u16 = 56;
const SYN: &str = "EV 0 0 0\n";

/// One write per destination per frame. Keys always get separate SYN_REPORTs,
/// including both halves of a tap that happened entirely between two polls.
#[derive(Default)]
pub(super) struct Output {
    pub events: String,
    pub keyboard: Vec<u8>,
}

impl Output {
    fn key(&mut self, code: u16, down: bool) {
        let _ = write!(self.events, "EV 1 {code} {}\n{SYN}", u8::from(down));
    }

    fn chord(&mut self, codes: &[u16]) {
        for &code in codes {
            self.key(code, true);
        }
        for &code in codes.iter().rev() {
            self.key(code, false);
        }
    }

    fn motion(&mut self, x: i32, y: i32, horizontal: i32, vertical: i32) {
        // The broker advertises both legacy and high-resolution wheels. Send
        // a matched pair per detent so libinput doesn't discard the scroll.
        let start = self.events.len();
        for (code, value) in [
            (0, x),
            (1, y),
            (6, horizontal),
            (8, vertical),
            (12, horizontal * 120),
            (11, vertical * 120),
        ] {
            if value != 0 {
                let _ = writeln!(self.events, "EV 2 {code} {value}");
            }
        }
        if self.events.len() != start {
            self.events.push_str(SYN);
        }
    }
}

#[derive(Default)]
struct Axis(f32);

impl Axis {
    /// Retain sub-pixel motion at small deflections, but never carry it over
    /// the neutral position or into a reversal.
    fn step(&mut self, amount: f32) -> i32 {
        if amount == 0.0 || self.0 * amount < 0.0 {
            self.0 = 0.0;
        }
        self.0 += amount;
        let whole = self.0.trunc();
        self.0 -= whole;
        whole as i32
    }
}

#[derive(Default)]
pub(super) struct Controls {
    controllers: Vec<String>,
    held: u32,
    armed: bool,
    typing: bool,
    repeat: [Duration; BUTTONS],
    axes: [Axis; 4],
    await_center: [bool; 2],
}

impl Controls {
    pub fn reset(&mut self, out: &mut Output) {
        if self.typing {
            out.keyboard.push(b'-');
        } else {
            for (button, code) in [(A, LEFT), (B, RIGHT)] {
                if self.held & button.bit() != 0 {
                    out.key(code, false);
                }
            }
        }
        self.held = 0;
        self.armed = false;
        self.typing = false;
        self.repeat = Default::default();
        self.axes = Default::default();
        self.await_center = [true; 2];
    }

    pub fn frame(
        &mut self,
        frame: Frame,
        elapsed: Duration,
        keyboard_ready: bool,
        out: &mut Output,
    ) {
        let mut pad = frame.pads;
        if frame.controllers != self.controllers || (self.typing && !keyboard_ready) {
            self.reset(out);
            self.controllers = frame.controllers;
        }
        if self.controllers.is_empty() {
            return;
        }
        // Do not resume scrolling or carry keyboard navigation over to the
        // pointer when a stick was held across a mode or focus change.
        for (waiting, stick) in self.await_center.iter_mut().zip(&mut pad.sticks) {
            if *waiting {
                *waiting = stick.0.hypot(stick.1) > 0.2;
                *stick = (0.0, 0.0);
            }
        }
        // Suppress a launch click, held controls on re-entry and the same A
        // changing from drag to type (or vice versa) midway through a press.
        if !self.armed {
            self.armed = pad.bits() == 0;
            return;
        }
        let mut held = pad.bits();
        if self.typing {
            let (x, y) = pad.sticks[0];
            if x.abs().max(y.abs()) >= 0.45 {
                let direction = if x.abs() > y.abs() {
                    if x > 0.0 {
                        Right
                    } else {
                        Left
                    }
                } else if y > 0.0 {
                    Down
                } else {
                    Up
                };
                held |= direction.bit();
            }
        }
        let mut pressed = (held | bits(&frame.presses)) & !self.held;
        if pressed & X.bit() != 0 {
            let open = !self.typing && keyboard_ready;
            self.reset(out);
            if open {
                self.typing = true;
                out.keyboard.push(b'+');
            }
            return;
        }

        // Repeat navigation and editing only. An overloaded desktop must not
        // get a backlog of keystrokes when the bridge next gets scheduled.
        for button in [Up, Down, Left, Right, B, L1, R1] {
            if !self.typing && matches!(button, B | L1 | R1) {
                continue;
            }
            let bit = button.bit();
            let wait = &mut self.repeat[button as usize];
            if pressed & bit != 0 {
                *wait = Duration::from_millis(if self.typing { 360 } else { 220 });
            } else if held & bit != 0 {
                *wait = wait.saturating_sub(elapsed);
                if wait.is_zero() {
                    pressed |= bit;
                    *wait = Duration::from_millis(if self.typing { 90 } else { 25 });
                }
            }
        }
        let hit = |button: Button| pressed & button.bit() != 0;
        if self.typing {
            // One-byte commands for gizlet-keyboard. Nothing reaches the
            // broker while the controller is navigating the non-focusable UI.
            for (button, command) in [
                (Up, b'u'),
                (Down, b'd'),
                (Left, b'l'),
                (Right, b'r'),
                (L2, b's'),
                (R2, b'p'),
                (Select, b'i'),
                (L1, b'<'),
                (R1, b'>'),
                (A, b'a'),
                (B, b'b'),
                (Y, b'y'),
                (Start, b'e'),
                (R3, b'm'),
            ] {
                if hit(button) {
                    out.keyboard.push(command);
                }
            }
        } else {
            for (button, code) in [(A, LEFT), (B, RIGHT)] {
                if hit(button) {
                    out.key(code, true);
                }
                if (self.held | pressed) & !held & button.bit() != 0 {
                    out.key(code, false);
                }
            }
            if hit(Start) {
                out.chord(&[CTRL, ESC]);
            }
            if hit(Y) {
                out.chord(&[ESC]);
            }
            if hit(L1) {
                out.chord(&[ALT, SHIFT, TAB]);
            }
            if hit(R1) {
                out.chord(&[ALT, TAB]);
            }

            // Magnitude is already dead-zone corrected by device-input. A
            // quadratic response allows both precise aiming and crossing a
            // 1024-wide desktop in under two seconds at full tilt.
            let dt = elapsed.as_secs_f32().min(0.04);
            let (x, y) = pad.sticks[0];
            let (sx, sy) = pad.sticks[1];
            let speed = (42.0 + 558.0 * x.hypot(y)) * dt;
            let wheel = (3.0 + 10.0 * sx.hypot(sy)) * dt;
            let step = |pos, neg| i32::from(hit(pos)) - i32::from(hit(neg));
            out.motion(
                self.axes[0].step(x * speed) + step(Right, Left),
                self.axes[1].step(y * speed) + step(Down, Up),
                self.axes[2].step(sx * wheel),
                self.axes[3].step(-sy * wheel),
            );
        }
        self.held = held;
    }
}
