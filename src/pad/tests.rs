use super::*;
use gizlet_device_input::{position_index, Button, Frame, Pad, Raw};
use Button::*;

fn frame(buttons: &[Button]) -> Frame {
    let mut f = Frame {
        controllers: vec!["R36".into()],
        ..Frame::default()
    };
    for button in buttons {
        f.pads.buttons[*button as usize] = true;
    }
    f
}

fn tick(controls: &mut Controls, frame: Frame) -> Output {
    let mut out = Output::default();
    controls.frame(frame, TICK, true, &mut out);
    out
}

fn ready() -> Controls {
    let mut controls = Controls::default();
    tick(&mut controls, frame(&[]));
    controls
}

#[test]
fn profile_and_system_swap_apply_only_to_pad_and_never_to_guide() {
    let mut source = Pad::default();
    source.buttons[position_index("south").unwrap()] = true;
    let raw = Raw {
        keys: 0,
        pads: vec![source],
    };
    let mut system = InputConfig::default();
    system.swap_ab(true);
    assert!(controller_config(system).resolve(&raw).down(A));
    let mut profile =
        InputConfig::parse(r#"{"version":1,"gamepad":{"a":["guide"],"x":["south"]}}"#).unwrap();
    profile.swap_ab(true);
    let mapped = controller_config(profile);
    assert!(mapped.resolve(&raw).down(X));
    source.buttons.fill(false);
    source.buttons[position_index("guide").unwrap()] = true;
    assert!(!mapped.resolve_presses(&source).iter().any(|b| *b));

    let mut physical_keyboard = frame(&[]);
    physical_keyboard.keys.buttons[A as usize] = true;
    physical_keyboard.mapped.buttons[A as usize] = true;
    physical_keyboard.guide = true;
    let out = tick(&mut ready(), physical_keyboard);
    assert!(out.events.is_empty() && out.keyboard.is_empty());
}

#[test]
fn drag_releases_once_on_disconnect_and_reconnect_ignores_initial_hold() {
    let mut pad = ready();
    assert_eq!(tick(&mut pad, frame(&[A])).events, "EV 1 272 1\nEV 0 0 0\n");
    assert_eq!(
        tick(&mut pad, frame(&[A, Right])).events,
        "EV 2 0 1\nEV 0 0 0\n"
    );
    assert!(tick(&mut pad, frame(&[A, Right])).events.is_empty());
    assert_eq!(
        tick(&mut pad, Frame::default()).events,
        "EV 1 272 0\nEV 0 0 0\n"
    );
    assert!(tick(&mut pad, Frame::default()).events.is_empty());
    assert!(tick(&mut pad, frame(&[B])).events.is_empty());
    assert!(tick(&mut pad, frame(&[])).events.is_empty());
    assert_eq!(tick(&mut pad, frame(&[B])).events, "EV 1 273 1\nEV 0 0 0\n");
    assert_eq!(tick(&mut pad, frame(&[])).events, "EV 1 273 0\nEV 0 0 0\n");
}

#[test]
fn taps_between_polls_and_shortcuts_are_balanced() {
    let mut pad = ready();
    let mut tap = frame(&[]);
    tap.presses[A as usize] = true;
    assert_eq!(
        tick(&mut pad, tap).events,
        "EV 1 272 1\nEV 0 0 0\nEV 1 272 0\nEV 0 0 0\n"
    );
    for (button, keys) in [
        (Start, vec![29, 1]),
        (Y, vec![1]),
        (L1, vec![56, 42, 15]),
        (R1, vec![56, 15]),
    ] {
        let down = keys
            .iter()
            .map(|k| format!("EV 1 {k} 1\nEV 0 0 0\n"))
            .collect::<String>();
        let up = keys
            .iter()
            .rev()
            .map(|k| format!("EV 1 {k} 0\nEV 0 0 0\n"))
            .collect::<String>();
        assert_eq!(tick(&mut pad, frame(&[button])).events, down + &up);
        assert!(tick(&mut pad, frame(&[button])).events.is_empty());
        tick(&mut pad, frame(&[]));
    }
}

#[test]
fn small_motion_accumulates_and_a_stall_cannot_jump_across_the_screen() {
    let mut pad = ready();
    let mut f = frame(&[]);
    f.pads.sticks[0] = (0.1, 0.0);
    assert!(tick(&mut pad, f.clone()).events.is_empty());
    let total = (0..10)
        .map(|_| tick(&mut pad, f.clone()).events)
        .collect::<String>();
    assert_eq!(total, "EV 2 0 1\nEV 0 0 0\n");
    f.pads.sticks[0] = (1.0, 0.0);
    assert_eq!(tick(&mut pad, f.clone()).events, "EV 2 0 6\nEV 0 0 0\n");
    let mut out = Output::default();
    pad.frame(f, Duration::from_secs(5), true, &mut out);
    assert_eq!(out.events, "EV 2 0 24\nEV 0 0 0\n");
}

#[test]
fn right_stick_scroll_has_correct_sign_and_matching_high_resolution_detents() {
    for (stick, expected) in [
        ((0.0, 1.0), "EV 2 8 -1\nEV 2 11 -120\nEV 0 0 0\n"),
        ((1.0, 0.0), "EV 2 6 1\nEV 2 12 120\nEV 0 0 0\n"),
    ] {
        let mut pad = ready();
        let mut f = frame(&[]);
        f.pads.sticks[1] = stick;
        let scroll = (0..8)
            .map(|_| tick(&mut pad, f.clone()).events)
            .collect::<String>();
        assert_eq!(scroll, expected);
    }
}

#[test]
fn keyboard_exclusively_routes_its_controls_and_resets_on_loss() {
    let mut pad = ready();
    tick(&mut pad, frame(&[A]));
    let open = tick(&mut pad, frame(&[A, X]));
    assert_eq!(open.events, "EV 1 272 0\nEV 0 0 0\n");
    assert_eq!(open.keyboard, b"+");
    assert!(tick(&mut pad, frame(&[A])).keyboard.is_empty());
    tick(&mut pad, frame(&[]));
    for (button, cmd) in [
        (A, b'a'),
        (B, b'b'),
        (Start, b'e'),
        (Select, b'i'),
        (Y, b'y'),
        (L1, b'<'),
        (R1, b'>'),
        (L2, b's'),
        (R2, b'p'),
        (R3, b'm'),
        (Left, b'l'),
        (Up, b'u'),
        (Right, b'r'),
        (Down, b'd'),
    ] {
        let out = tick(&mut pad, frame(&[button]));
        assert_eq!(out.keyboard, [cmd]);
        assert!(out.events.is_empty());
        tick(&mut pad, frame(&[]));
    }
    let mut f = frame(&[]);
    f.pads.sticks = [(-0.9, 0.15), (0.0, 1.0)];
    let out = tick(&mut pad, f.clone());
    assert_eq!(out.keyboard, b"l");
    assert!(out.events.is_empty());
    let mut lost = Output::default();
    pad.frame(f.clone(), TICK, false, &mut lost);
    assert_eq!(lost.keyboard, b"-");
    assert!(tick(&mut pad, f).events.is_empty());
    tick(&mut pad, frame(&[]));
    assert!(tick(&mut pad, frame(&[A])).events.contains("EV 1 272 1"));
}

#[test]
fn system_menu_resets_even_when_notices_are_split_or_coalesced() {
    let (mut system, stream) = UnixStream::pair().unwrap();
    stream.set_nonblocking(true).unwrap();
    let mut focus = Focus {
        socket: Some(stream),
        ..Focus::default()
    };
    let mut pad = ready();
    tick(&mut pad, frame(&[A, B]));
    let path = Path::new("unused");
    system.write_all(b"volume 0.10\nfocu").unwrap();
    assert!(!focus.poll(path, TICK));
    system.write_all(b"s off\n").unwrap();
    assert!(focus.poll(path, TICK) && focus.suspended);
    let mut release = Output::default();
    pad.reset(&mut release);
    assert_eq!(
        release.events,
        "EV 1 272 0\nEV 0 0 0\nEV 1 273 0\nEV 0 0 0\n"
    );
    system
        .write_all(b"focus on\nfocus off\nfocus on\n")
        .unwrap();
    assert!(focus.poll(path, TICK) && !focus.suspended);
    assert!(tick(&mut pad, frame(&[A])).events.is_empty());
    tick(&mut pad, frame(&[]));
    tick(&mut pad, frame(&[X]));
    pad.reset(&mut release);
    assert_eq!(release.keyboard, b"-");
    drop(system);
    assert!(focus.poll(path, TICK) && focus.socket.is_none());
}

#[test]
fn broker_creation_is_acknowledged_and_denial_fails_closed() {
    for (ack, accepted) in [("OK\n", true), ("ERR denied\n", false), ("OK", false)] {
        let (mut broker, stream) = UnixStream::pair().unwrap();
        broker.write_all(ack.as_bytes()).unwrap();
        broker.shutdown(std::net::Shutdown::Write).unwrap();
        let result = create_device(stream);
        assert_eq!(result.is_ok(), accepted);
        let mut line = String::new();
        BufReader::new(broker).read_line(&mut line).unwrap();
        assert_eq!(line, "CREATE combo Gizlet XFCE\n");
    }
}
