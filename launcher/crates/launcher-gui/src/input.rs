//! winit events to `egui::RawInput` (spec 11.2).

use std::time::Instant;

use egui::{
    Event, ImeEvent, Key, Modifiers, MouseWheelUnit, PointerButton, Pos2, RawInput, Rect,
    TouchPhase, Vec2,
};
use winit::dpi::{PhysicalPosition, PhysicalSize};
use winit::event::{ElementState, Ime, MouseButton, MouseScrollDelta, WindowEvent};
use winit::keyboard::{Key as WinitKey, KeyCode, ModifiersState, NamedKey, PhysicalKey};

/// Accumulates winit events between frames.
#[derive(Debug)]
pub struct InputState {
    raw: RawInput,
    start: Instant,
    pixels_per_point: f32,
    size_px: [u32; 2],
    pointer: Option<Pos2>,
    modifiers: Modifiers,
    /// Text a Ctrl+V pastes; the host mirrors egui's copy commands into it.
    pub clipboard: String,
}

impl InputState {
    pub fn new(pixels_per_point: f32, size_px: [u32; 2]) -> Self {
        Self {
            raw: RawInput::default(),
            start: Instant::now(),
            pixels_per_point: sanitize_scale(pixels_per_point),
            size_px,
            pointer: None,
            modifiers: Modifiers::NONE,
            clipboard: String::new(),
        }
    }

    pub fn pixels_per_point(&self) -> f32 {
        self.pixels_per_point
    }

    pub fn size_px(&self) -> [u32; 2] {
        self.size_px
    }

    pub fn set_scale_factor(&mut self, scale_factor: f64) {
        self.pixels_per_point = sanitize_scale(scale_factor as f32);
    }

    pub fn set_size(&mut self, size: PhysicalSize<u32>) {
        self.size_px = [size.width, size.height];
    }

    pub fn set_focused(&mut self, focused: bool) {
        self.raw.focused = focused;
        self.raw.events.push(Event::WindowFocused(focused));
        if !focused {
            self.modifiers = Modifiers::NONE;
            self.raw
                .events
                .push(Event::ModifiersChanged(Modifiers::NONE));
        }
    }

    pub fn set_modifiers(&mut self, state: ModifiersState) {
        self.modifiers = to_egui_modifiers(state);
        self.raw
            .events
            .push(Event::ModifiersChanged(self.modifiers));
    }

    pub fn cursor_moved(&mut self, position: PhysicalPosition<f64>) {
        let pos = self.to_points(position);
        self.pointer = Some(pos);
        self.raw.events.push(Event::PointerMoved(pos));
    }

    pub fn cursor_left(&mut self) {
        self.pointer = None;
        self.raw.events.push(Event::PointerGone);
    }

    pub fn mouse_button(&mut self, state: ElementState, button: MouseButton) {
        let (Some(pos), Some(button)) = (self.pointer, to_pointer_button(button)) else {
            return;
        };
        self.raw.events.push(Event::PointerButton {
            pos,
            button,
            pressed: state == ElementState::Pressed,
            modifiers: self.modifiers,
        });
    }

    pub fn mouse_wheel(&mut self, delta: MouseScrollDelta) {
        let (unit, delta) = match delta {
            MouseScrollDelta::LineDelta(x, y) => (MouseWheelUnit::Line, Vec2::new(x, y)),
            MouseScrollDelta::PixelDelta(p) => (
                MouseWheelUnit::Point,
                Vec2::new(p.x as f32, p.y as f32) / self.pixels_per_point,
            ),
        };
        self.raw.events.push(Event::MouseWheel {
            unit,
            delta,
            phase: TouchPhase::Move,
            modifiers: self.modifiers,
        });
    }

    /// `logical` and `physical` come from the winit `KeyEvent`; `text` is what the key types, if anything.
    pub fn key(
        &mut self,
        logical: &WinitKey,
        physical: PhysicalKey,
        state: ElementState,
        repeat: bool,
        text: Option<&str>,
    ) {
        let pressed = state == ElementState::Pressed;
        let physical_key = match physical {
            PhysicalKey::Code(code) => key_from_code(code),
            PhysicalKey::Unidentified(_) => None,
        };
        let key = key_from_logical(logical).or(physical_key);
        if let Some(key) = key {
            if pressed && self.modifiers.command {
                match key {
                    Key::C => self.raw.events.push(Event::Copy),
                    Key::X => self.raw.events.push(Event::Cut),
                    Key::V if !self.clipboard.is_empty() => {
                        self.raw.events.push(Event::Paste(self.clipboard.clone()))
                    }
                    _ => {}
                }
            }
            self.raw.events.push(Event::Key {
                key,
                physical_key,
                pressed,
                repeat,
                modifiers: self.modifiers,
            });
        }
        if pressed && !self.modifiers.command && !self.modifiers.ctrl {
            if let Some(text) = text.filter(|t| !t.is_empty() && t.chars().all(is_printable)) {
                self.raw.events.push(Event::Text(text.to_owned()));
            }
        }
    }

    pub fn ime(&mut self, ime: &Ime) {
        let event = match ime {
            Ime::Enabled => return,
            Ime::Preedit(text, cursor) => ImeEvent::Preedit {
                text: text.clone(),
                active_range_chars: cursor
                    .map(|(start, end)| byte_range_to_chars(text, start, end)),
            },
            Ime::Commit(text) => ImeEvent::Commit(text.clone()),
            Ime::Disabled => ImeEvent::Preedit {
                text: String::new(),
                active_range_chars: None,
            },
        };
        self.raw.events.push(Event::Ime(event));
    }

    /// Feed one winit window event; returns true when it can change what is on screen.
    pub fn on_window_event(&mut self, event: &WindowEvent) -> bool {
        match event {
            WindowEvent::Resized(size) => self.set_size(*size),
            WindowEvent::ScaleFactorChanged { scale_factor, .. } => {
                self.set_scale_factor(*scale_factor)
            }
            WindowEvent::Focused(focused) => self.set_focused(*focused),
            WindowEvent::ModifiersChanged(modifiers) => self.set_modifiers(modifiers.state()),
            WindowEvent::CursorMoved { position, .. } => self.cursor_moved(*position),
            WindowEvent::CursorLeft { .. } => self.cursor_left(),
            WindowEvent::MouseInput { state, button, .. } => self.mouse_button(*state, *button),
            WindowEvent::MouseWheel { delta, .. } => self.mouse_wheel(*delta),
            WindowEvent::KeyboardInput { event, .. } => {
                self.key(
                    &event.logical_key,
                    event.physical_key,
                    event.state,
                    event.repeat,
                    event.text.as_deref(),
                );
            }
            WindowEvent::Ime(ime) => self.ime(ime),
            WindowEvent::ThemeChanged(theme) => {
                self.raw.system_theme = Some(match theme {
                    winit::window::Theme::Light => egui::Theme::Light,
                    winit::window::Theme::Dark => egui::Theme::Dark,
                });
            }
            WindowEvent::RedrawRequested | WindowEvent::Occluded(_) => return true,
            _ => return false,
        }
        true
    }

    /// The input for the next frame: events since the last call plus size, scale and time.
    pub fn take_raw_input(&mut self) -> RawInput {
        let size =
            Vec2::new(self.size_px[0] as f32, self.size_px[1] as f32) / self.pixels_per_point;
        self.raw.screen_rect = Some(Rect::from_min_size(Pos2::ZERO, size));
        self.raw.time = Some(self.start.elapsed().as_secs_f64());
        let ppp = self.pixels_per_point;
        let focused = self.raw.focused;
        let info = self.raw.viewports.entry(self.raw.viewport_id).or_default();
        info.native_pixels_per_point = Some(ppp);
        info.inner_rect = Some(Rect::from_min_size(Pos2::ZERO, size));
        info.focused = Some(focused);
        self.raw.take()
    }

    fn to_points(&self, position: PhysicalPosition<f64>) -> Pos2 {
        Pos2::new(
            position.x as f32 / self.pixels_per_point,
            position.y as f32 / self.pixels_per_point,
        )
    }
}

fn sanitize_scale(scale: f32) -> f32 {
    if scale.is_finite() && scale > 0.0 {
        scale
    } else {
        1.0
    }
}

fn is_printable(c: char) -> bool {
    let private_use = ('\u{e000}'..='\u{f8ff}').contains(&c)
        || ('\u{f0000}'..='\u{ffffd}').contains(&c)
        || ('\u{100000}'..='\u{10fffd}').contains(&c);
    !private_use && !c.is_ascii_control()
}

fn byte_range_to_chars(text: &str, start: usize, end: usize) -> std::ops::Range<usize> {
    let chars = |byte: usize| text.char_indices().take_while(|(i, _)| *i < byte).count();
    chars(start)..chars(end)
}

pub fn to_egui_modifiers(state: ModifiersState) -> Modifiers {
    let mac = cfg!(target_os = "macos");
    Modifiers {
        alt: state.alt_key(),
        ctrl: state.control_key(),
        shift: state.shift_key(),
        mac_cmd: mac && state.super_key(),
        command: if mac {
            state.super_key()
        } else {
            state.control_key()
        },
    }
}

pub fn to_pointer_button(button: MouseButton) -> Option<PointerButton> {
    match button {
        MouseButton::Left => Some(PointerButton::Primary),
        MouseButton::Right => Some(PointerButton::Secondary),
        MouseButton::Middle => Some(PointerButton::Middle),
        MouseButton::Back => Some(PointerButton::Extra1),
        MouseButton::Forward => Some(PointerButton::Extra2),
        MouseButton::Other(_) => None,
    }
}

pub fn key_from_logical(key: &WinitKey) -> Option<Key> {
    match key {
        WinitKey::Named(named) => match named {
            NamedKey::ArrowDown => Some(Key::ArrowDown),
            NamedKey::ArrowLeft => Some(Key::ArrowLeft),
            NamedKey::ArrowRight => Some(Key::ArrowRight),
            NamedKey::ArrowUp => Some(Key::ArrowUp),
            NamedKey::Escape => Some(Key::Escape),
            NamedKey::Tab => Some(Key::Tab),
            NamedKey::Backspace => Some(Key::Backspace),
            NamedKey::Enter => Some(Key::Enter),
            NamedKey::Space => Some(Key::Space),
            NamedKey::Insert => Some(Key::Insert),
            NamedKey::Delete => Some(Key::Delete),
            NamedKey::Home => Some(Key::Home),
            NamedKey::End => Some(Key::End),
            NamedKey::PageUp => Some(Key::PageUp),
            NamedKey::PageDown => Some(Key::PageDown),
            NamedKey::Copy => Some(Key::Copy),
            NamedKey::Cut => Some(Key::Cut),
            NamedKey::Paste => Some(Key::Paste),
            other => Key::from_name(&format!("{other:?}")),
        },
        WinitKey::Character(text) => Key::from_name(text),
        WinitKey::Unidentified(_) | WinitKey::Dead(_) => None,
    }
}

pub fn key_from_code(code: KeyCode) -> Option<Key> {
    Key::from_name(&format!("{code:?}"))
}

#[cfg(test)]
mod tests {
    use winit::keyboard::SmolStr;

    use super::*;

    fn input() -> InputState {
        InputState::new(2.0, [1920, 1080])
    }

    fn events(input: &mut InputState) -> Vec<Event> {
        input.take_raw_input().events
    }

    #[test]
    fn cursor_position_is_converted_to_points() {
        let mut input = input();
        input.cursor_moved(PhysicalPosition::new(200.0, 100.0));
        assert_eq!(
            events(&mut input),
            vec![Event::PointerMoved(Pos2::new(100.0, 50.0))]
        );
    }

    #[test]
    fn leaving_the_window_drops_the_pointer_and_ignores_buttons() {
        let mut input = input();
        input.cursor_moved(PhysicalPosition::new(20.0, 20.0));
        input.cursor_left();
        input.mouse_button(ElementState::Pressed, MouseButton::Left);
        assert_eq!(
            events(&mut input),
            vec![
                Event::PointerMoved(Pos2::new(10.0, 10.0)),
                Event::PointerGone
            ]
        );
    }

    #[test]
    fn mouse_buttons_carry_the_pointer_position_and_modifiers() {
        let mut input = input();
        input.cursor_moved(PhysicalPosition::new(40.0, 60.0));
        input.set_modifiers(ModifiersState::SHIFT);
        input.mouse_button(ElementState::Pressed, MouseButton::Right);
        input.mouse_button(ElementState::Released, MouseButton::Right);
        input.mouse_button(ElementState::Pressed, MouseButton::Other(9));
        let events = events(&mut input);
        let shift = Modifiers {
            shift: true,
            ..Modifiers::NONE
        };
        assert_eq!(
            &events[2..],
            &[
                Event::PointerButton {
                    pos: Pos2::new(20.0, 30.0),
                    button: PointerButton::Secondary,
                    pressed: true,
                    modifiers: shift
                },
                Event::PointerButton {
                    pos: Pos2::new(20.0, 30.0),
                    button: PointerButton::Secondary,
                    pressed: false,
                    modifiers: shift
                },
            ]
        );
    }

    #[test]
    fn button_mapping_covers_every_winit_button() {
        assert_eq!(
            to_pointer_button(MouseButton::Left),
            Some(PointerButton::Primary)
        );
        assert_eq!(
            to_pointer_button(MouseButton::Middle),
            Some(PointerButton::Middle)
        );
        assert_eq!(
            to_pointer_button(MouseButton::Back),
            Some(PointerButton::Extra1)
        );
        assert_eq!(
            to_pointer_button(MouseButton::Forward),
            Some(PointerButton::Extra2)
        );
        assert_eq!(to_pointer_button(MouseButton::Other(7)), None);
    }

    #[test]
    fn wheel_lines_stay_lines_and_pixels_become_points() {
        let mut input = input();
        input.mouse_wheel(MouseScrollDelta::LineDelta(0.0, -3.0));
        input.mouse_wheel(MouseScrollDelta::PixelDelta(PhysicalPosition::new(
            8.0, 40.0,
        )));
        assert_eq!(
            events(&mut input),
            vec![
                Event::MouseWheel {
                    unit: MouseWheelUnit::Line,
                    delta: Vec2::new(0.0, -3.0),
                    phase: TouchPhase::Move,
                    modifiers: Modifiers::NONE
                },
                Event::MouseWheel {
                    unit: MouseWheelUnit::Point,
                    delta: Vec2::new(4.0, 20.0),
                    phase: TouchPhase::Move,
                    modifiers: Modifiers::NONE
                },
            ]
        );
    }

    #[test]
    fn named_and_character_keys_map_to_egui_keys() {
        assert_eq!(
            key_from_logical(&WinitKey::Named(NamedKey::Enter)),
            Some(Key::Enter)
        );
        assert_eq!(
            key_from_logical(&WinitKey::Named(NamedKey::ArrowLeft)),
            Some(Key::ArrowLeft)
        );
        assert_eq!(
            key_from_logical(&WinitKey::Named(NamedKey::F5)),
            Some(Key::F5)
        );
        assert_eq!(key_from_logical(&WinitKey::Named(NamedKey::Shift)), None);
        assert_eq!(
            key_from_logical(&WinitKey::Character(SmolStr::new("a"))),
            Some(Key::A)
        );
        assert_eq!(
            key_from_logical(&WinitKey::Character(SmolStr::new("-"))),
            Some(Key::Minus)
        );
        assert_eq!(key_from_code(KeyCode::KeyZ), Some(Key::Z));
        assert_eq!(key_from_code(KeyCode::Digit4), Some(Key::Num4));
        assert_eq!(key_from_code(KeyCode::AudioVolumeUp), None);
    }

    #[test]
    fn key_press_emits_key_and_text_events() {
        let mut input = input();
        input.key(
            &WinitKey::Character(SmolStr::new("q")),
            PhysicalKey::Code(KeyCode::KeyQ),
            ElementState::Pressed,
            false,
            Some("q"),
        );
        input.key(
            &WinitKey::Character(SmolStr::new("q")),
            PhysicalKey::Code(KeyCode::KeyQ),
            ElementState::Released,
            false,
            None,
        );
        assert_eq!(
            events(&mut input),
            vec![
                Event::Key {
                    key: Key::Q,
                    physical_key: Some(Key::Q),
                    pressed: true,
                    repeat: false,
                    modifiers: Modifiers::NONE
                },
                Event::Text("q".into()),
                Event::Key {
                    key: Key::Q,
                    physical_key: Some(Key::Q),
                    pressed: false,
                    repeat: false,
                    modifiers: Modifiers::NONE
                },
            ]
        );
    }

    #[test]
    fn control_characters_and_ctrl_chords_type_no_text() {
        let mut input = input();
        input.key(
            &WinitKey::Named(NamedKey::Enter),
            PhysicalKey::Code(KeyCode::Enter),
            ElementState::Pressed,
            false,
            Some("\r"),
        );
        input.set_modifiers(ModifiersState::CONTROL);
        input.key(
            &WinitKey::Character(SmolStr::new("a")),
            PhysicalKey::Code(KeyCode::KeyA),
            ElementState::Pressed,
            false,
            Some("\u{1}"),
        );
        let events = events(&mut input);
        assert!(
            events.iter().all(|e| !matches!(e, Event::Text(_))),
            "{events:?}"
        );
        assert!(events.iter().any(|e| matches!(
            e,
            Event::Key {
                key: Key::A,
                pressed: true,
                ..
            }
        )));
    }

    #[test]
    fn ctrl_c_ctrl_x_and_ctrl_v_use_the_internal_clipboard() {
        let mut input = input();
        input.clipboard = "pasted".into();
        input.set_modifiers(ModifiersState::CONTROL);
        for (name, code) in [
            ("c", KeyCode::KeyC),
            ("x", KeyCode::KeyX),
            ("v", KeyCode::KeyV),
        ] {
            input.key(
                &WinitKey::Character(SmolStr::new(name)),
                PhysicalKey::Code(code),
                ElementState::Pressed,
                false,
                None,
            );
        }
        let events = events(&mut input);
        assert!(events.contains(&Event::Copy));
        assert!(events.contains(&Event::Cut));
        assert!(events.contains(&Event::Paste("pasted".into())));
    }

    #[test]
    fn modifiers_map_ctrl_to_command_off_macos() {
        let state = ModifiersState::CONTROL | ModifiersState::SHIFT | ModifiersState::ALT;
        let modifiers = to_egui_modifiers(state);
        assert!(modifiers.ctrl && modifiers.shift && modifiers.alt);
        assert_eq!(modifiers.command, !cfg!(target_os = "macos"));
        let mut input = input();
        input.set_modifiers(state);
        assert_eq!(events(&mut input), vec![Event::ModifiersChanged(modifiers)]);
    }

    #[test]
    fn scale_factor_and_size_set_screen_rect_and_native_scale() {
        let mut input = input();
        input.set_scale_factor(1.5);
        input.set_size(PhysicalSize::new(1200, 900));
        let raw = input.take_raw_input();
        assert_eq!(
            raw.screen_rect,
            Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(800.0, 600.0)))
        );
        assert_eq!(raw.viewport().native_pixels_per_point, Some(1.5));
        assert_eq!(input.pixels_per_point(), 1.5);
        assert_eq!(input.size_px(), [1200, 900]);
        input.set_scale_factor(0.0);
        assert_eq!(input.pixels_per_point(), 1.0);
        input.set_scale_factor(f64::NAN);
        assert_eq!(input.pixels_per_point(), 1.0);
    }

    #[test]
    fn focus_loss_clears_modifiers() {
        let mut input = input();
        input.set_modifiers(ModifiersState::SHIFT);
        input.set_focused(false);
        let raw = input.take_raw_input();
        assert!(!raw.focused);
        assert_eq!(
            raw.events.last(),
            Some(&Event::ModifiersChanged(Modifiers::NONE))
        );
        assert!(raw.events.contains(&Event::WindowFocused(false)));
    }

    #[test]
    fn ime_commit_and_preedit_reach_egui() {
        let mut input = input();
        input.ime(&Ime::Enabled);
        input.ime(&Ime::Preedit("häl".into(), Some((0, 3))));
        input.ime(&Ime::Commit("hällo".into()));
        assert_eq!(
            events(&mut input),
            vec![
                Event::Ime(ImeEvent::Preedit {
                    text: "häl".into(),
                    active_range_chars: Some(0..2)
                }),
                Event::Ime(ImeEvent::Commit("hällo".into())),
            ]
        );
    }

    #[test]
    fn taking_input_drains_events_but_keeps_state() {
        let mut input = input();
        input.cursor_moved(PhysicalPosition::new(2.0, 2.0));
        assert_eq!(input.take_raw_input().events.len(), 1);
        assert!(input.take_raw_input().events.is_empty());
        input.mouse_button(ElementState::Pressed, MouseButton::Left);
        assert_eq!(input.take_raw_input().events.len(), 1);
    }

    #[test]
    fn printable_text_filter_rejects_private_use_and_controls() {
        assert!(is_printable('a') && is_printable('ß') && is_printable(' '));
        assert!(!is_printable('\u{e000}') && !is_printable('\u{7f}') && !is_printable('\n'));
    }
}
