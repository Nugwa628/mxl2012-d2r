//! One-click Host Game Node tab: live status, reachability, metrics, configuration, and log stream.

use std::time::{SystemTime, UNIX_EPOCH};

use egui::{
    Align, Color32, CornerRadius, CursorIcon, Frame, Layout, Margin, RichText, ScrollArea, Sense,
    Slider, Stroke, TextEdit, Ui,
};
use node_supervisor::supervisor::format_lease_countdown;
use node_supervisor::{
    EnrollmentMode, LinkState, LogStream, NodeConfig, NodeState, ReachabilityStatus,
    MAX_GAME_SLOTS, MAX_SEATS, MIN_GAME_SLOTS, MIN_SEATS,
};

use super::{card, gated, Action, Model};
use crate::theme::{self, Tone};

fn node_state_tone(state: &NodeState) -> Tone {
    match state {
        NodeState::Stopped => Tone::Muted,
        NodeState::Starting => Tone::Info,
        NodeState::Running => Tone::Ok,
        NodeState::Draining => Tone::Warn,
        NodeState::Error(_) => Tone::Error,
    }
}

fn reachability_tone(status: ReachabilityStatus) -> Tone {
    match status {
        ReachabilityStatus::Checking => Tone::Info,
        ReachabilityStatus::Ipv6DirectReady | ReachabilityStatus::Ipv4NatPunchReady => Tone::Ok,
        ReachabilityStatus::NoGlobalIpv6Udp4000 => Tone::Warn,
    }
}

fn link_state_tone(state: &LinkState) -> Tone {
    match state {
        LinkState::Disconnected => Tone::Muted,
        LinkState::Connecting | LinkState::Listening => Tone::Info,
        LinkState::Linked => Tone::Ok,
        LinkState::Draining => Tone::Warn,
        LinkState::Refused(_) => Tone::Error,
    }
}

fn log_stream_color(stream: LogStream) -> Color32 {
    match stream {
        LogStream::System => theme::GOLD,
        LogStream::Stdout => theme::PARCHMENT,
        LogStream::Stderr => theme::ERR,
    }
}

fn format_fingerprint(fp: Option<&str>) -> String {
    match fp {
        Some(full) if full.len() > 24 => format!("{}...{}", &full[..12], &full[full.len() - 8..]),
        Some(full) if !full.is_empty() => full.to_owned(),
        _ => "\u{2014}".to_owned(),
    }
}

fn unix_now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

fn format_lease_status(expires_at_unix: u64, now_unix: u64, lease_renewals: u32) -> (String, Tone) {
    let countdown = format_lease_countdown(expires_at_unix, now_unix);
    let tone = if expires_at_unix <= now_unix {
        Tone::Error
    } else if expires_at_unix.saturating_sub(now_unix) < 3600 {
        Tone::Warn
    } else {
        Tone::Ok
    };
    let base = if countdown == "Expired" {
        "Expired".to_owned()
    } else {
        format!("Expires in {countdown}")
    };
    let text = if lease_renewals > 0 {
        let suffix = if lease_renewals == 1 {
            "renewal"
        } else {
            "renewals"
        };
        format!("{base} ({lease_renewals} {suffix})")
    } else {
        base
    };
    (text, tone)
}

fn metric_tile(ui: &mut Ui, label: &str, value: &str, tone: Tone, hover: Option<&str>) {
    Frame::new()
        .fill(theme::SURFACE)
        .stroke(Stroke::new(1.0, theme::BORDER))
        .corner_radius(CornerRadius::same(6))
        .inner_margin(Margin::symmetric(12, 8))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(RichText::new(label).color(theme::MUTED).small());
            let resp = ui.add(
                egui::Label::new(RichText::new(value).color(tone.color()).strong()).truncate(),
            );
            if let Some(tip) = hover {
                resp.on_hover_text(tip);
            }
        });
}

fn status_card(ui: &mut Ui, m: &Model, out: &mut Vec<Action>) {
    let st = &m.host.status;
    let start_blocked = m.host_start_blocked();
    card(ui, "Host Game Node", |ui| {
        ui.horizontal(|ui| {
            theme::badge(ui, st.state.label(), node_state_tone(&st.state));
            theme::badge(
                ui,
                st.reachability.status.label(),
                reachability_tone(st.reachability.status),
            )
            .on_hover_text(&st.reachability.detail);

            let recheck_enabled = !m.host.reachability_probing
                && st.reachability.status != ReachabilityStatus::Checking;
            if ui
                .add_enabled(recheck_enabled, egui::Button::new("Re-check"))
                .clicked()
            {
                out.push(Action::HostProbeReachability);
            }

            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                match &st.state {
                    NodeState::Starting | NodeState::Running => {
                        if ui.add(theme::danger_button("Drain & Stop")).clicked() {
                            out.push(Action::HostDrainAndStop);
                        }
                    }
                    NodeState::Draining => {
                        ui.add_enabled(false, theme::danger_button("Draining..."));
                    }
                    NodeState::Stopped | NodeState::Error(_) => {
                        if gated(
                            ui,
                            theme::primary_button("Start Hosting"),
                            start_blocked.as_deref(),
                            "Start Hosting",
                        ) {
                            out.push(Action::HostStart);
                        }
                    }
                }
            });
        });

        ui.add_space(4.0);
        ui.label(
            RichText::new(&st.reachability.detail)
                .color(theme::MUTED)
                .small(),
        );
        ui.add_space(6.0);

        egui::Grid::new("host_status_meta_grid")
            .num_columns(4)
            .spacing([18.0, 4.0])
            .show(ui, |ui| {
                ui.label(RichText::new("Node ID").color(theme::MUTED).small());
                ui.label(
                    RichText::new(st.node_id.as_deref().unwrap_or("\u{2014}"))
                        .color(theme::PARCHMENT)
                        .monospace(),
                );
                ui.label(RichText::new("GSID").color(theme::MUTED).small());
                ui.label(
                    RichText::new(
                        st.gsid
                            .map(|g| g.to_string())
                            .unwrap_or_else(|| "\u{2014}".to_owned()),
                    )
                    .color(theme::PARCHMENT)
                    .monospace(),
                );
                ui.end_row();

                ui.label(RichText::new("PID").color(theme::MUTED).small());
                ui.label(
                    RichText::new(
                        st.pid
                            .map(|p| p.to_string())
                            .unwrap_or_else(|| "\u{2014}".to_owned()),
                    )
                    .color(theme::PARCHMENT)
                    .monospace(),
                );
                ui.label(RichText::new("Fingerprint").color(theme::MUTED).small());
                let fp_resp = ui.label(
                    RichText::new(format_fingerprint(st.identity_fp.as_deref()))
                        .color(theme::PARCHMENT)
                        .monospace(),
                );
                if let Some(full) = &st.identity_fp {
                    fp_resp.on_hover_text(full);
                }
                ui.end_row();

                if st.lease_expires_at_unix.is_some() || st.enrolled_account.is_some() {
                    ui.label(RichText::new("Lease").color(theme::MUTED).small());
                    if let Some(expires_at) = st.lease_expires_at_unix {
                        let (lease_text, lease_tone) =
                            format_lease_status(expires_at, unix_now_secs(), st.lease_renewals);
                        ui.label(
                            RichText::new(lease_text)
                                .color(lease_tone.color())
                                .monospace(),
                        );
                    } else if st.never_expires() {
                        ui.label(
                            RichText::new("No expiry")
                                .color(Tone::Ok.color())
                                .monospace(),
                        );
                    } else {
                        ui.label(RichText::new("\u{2014}").color(theme::MUTED).monospace());
                    }
                    ui.label(RichText::new("Account").color(theme::MUTED).small());
                    ui.label(
                        RichText::new(st.enrolled_account.as_deref().unwrap_or("\u{2014}"))
                            .color(theme::PARCHMENT)
                            .monospace(),
                    );
                    ui.end_row();
                }
            });

        ui.add_space(6.0);
        let (install_text, install_tone) = match &m.status {
            None => ("Mod install: loading...".to_owned(), Tone::Muted),
            Some(s) if s.foreign_install => (
                "Mod install: folder belongs to another product".to_owned(),
                Tone::Error,
            ),
            Some(s) => match &s.installed_version {
                Some(ver) => (format!("Mod install: {ver}"), Tone::Ok),
                None => ("Mod install: not installed".to_owned(), Tone::Warn),
            },
        };
        let d2r_tone = if m.status.as_ref().is_some_and(|s| s.d2r.is_some()) {
            Tone::Ok
        } else {
            Tone::Warn
        };
        ui.horizontal_wrapped(|ui| {
            theme::status_line(ui, &install_text, install_tone);
            ui.label(RichText::new("\u{00b7}").color(theme::DIM_GOLD));
            theme::status_line(ui, &m.d2r_summary(), d2r_tone);
        });

        let error_text = match &st.state {
            NodeState::Error(msg) => Some(msg.as_str()),
            _ => st.last_error.as_deref(),
        };
        if let Some(err) = error_text {
            ui.add_space(4.0);
            theme::status_line(ui, &format!("Error: {err}"), Tone::Error);
        }
    });
}

fn metrics_strip(ui: &mut Ui, m: &Model) {
    let st = &m.host.status;
    let active_games = st.active_games.to_string();
    let active_players = st.active_players.to_string();
    let link_label = st.link_state.label();
    let flush_text = st.last_save_flush.as_deref().unwrap_or("None");

    ui.columns(4, |cols| {
        metric_tile(&mut cols[0], "Active Games", &active_games, Tone::Info, None);
        metric_tile(
            &mut cols[1],
            "Active Players",
            &active_players,
            Tone::Info,
            None,
        );
        metric_tile(
            &mut cols[2],
            "Link State",
            &link_label,
            link_state_tone(&st.link_state),
            Some(&link_label),
        );
        metric_tile(
            &mut cols[3],
            "Last Save Flush",
            flush_text,
            if st.last_save_flush.is_some() {
                Tone::Ok
            } else {
                Tone::Muted
            },
            Some(flush_text),
        );
    });
}

fn config_card(ui: &mut Ui, m: &mut Model, out: &mut Vec<Action>) {
    let active = m.host.status.state.is_active();
    let port_valid = m.host.parsed_listen_port().is_some();
    let draft_result = m.host.draft_settings(&m.settings.host_node);
    let unsaved = draft_result
        .as_ref()
        .is_ok_and(|draft| *draft != m.settings.host_node);

    card(ui, "Node Configuration", |ui| {
        ui.add_enabled_ui(!active, |ui| {
            egui::Grid::new("host_config_grid")
                .num_columns(2)
                .spacing([14.0, 8.0])
                .show(ui, |ui| {
                    ui.label("Enrollment");
                    ui.horizontal(|ui| {
                        for (mode, label) in [
                            (
                                EnrollmentMode::CommunityAutoEnroll,
                                "Community Auto-Enroll (Account)",
                            ),
                            (EnrollmentMode::BundleFile, "Operator Bundle File"),
                        ] {
                            if ui.radio(m.host.enrollment_mode == mode, label).clicked() {
                                m.host.set_enrollment_mode(mode);
                            }
                        }
                    });
                    ui.end_row();

                    match m.host.enrollment_mode {
                        EnrollmentMode::CommunityAutoEnroll => {
                            ui.label("Account Name");
                            ui.add(
                                TextEdit::singleline(&mut m.host.account)
                                    .hint_text("Realm account name")
                                    .desired_width(260.0),
                            );
                            ui.end_row();

                            ui.label("Password");
                            ui.vertical(|ui| {
                                ui.add(
                                    TextEdit::singleline(&mut *m.host.password)
                                        .password(true)
                                        .hint_text("Realm account password")
                                        .desired_width(260.0),
                                );
                                ui.label(
                                    RichText::new("In-memory only \u{2014} never saved to disk")
                                        .color(theme::MUTED)
                                        .small(),
                                );
                                if !active
                                    && (m.host.account.trim().is_empty()
                                        || m.host.password.is_empty())
                                {
                                    ui.label(
                                        RichText::new(
                                            "Enter your realm account and password to enroll.",
                                        )
                                        .color(theme::WARN)
                                        .small(),
                                    );
                                }
                            });
                            ui.end_row();
                        }
                        EnrollmentMode::BundleFile => {
                            ui.label("Link bundle");
                            ui.horizontal(|ui| {
                                ui.add(
                                    TextEdit::singleline(&mut m.host.bundle_path_text)
                                        .hint_text("Path to .bundle enrollment file")
                                        .desired_width(380.0),
                                );
                                if ui.button("Browse...").clicked() {
                                    out.push(Action::HostPickBundle);
                                }
                                if !m.host.bundle_path_text.is_empty()
                                    && ui.button("Clear").clicked()
                                {
                                    m.host.bundle_path_text.clear();
                                }
                            });
                            ui.end_row();
                        }
                    }

                    ui.label("Region");
                    ui.add(
                        TextEdit::singleline(&mut m.host.region)
                            .hint_text("e.g. us-west, eu-west")
                            .desired_width(260.0),
                    );
                    ui.end_row();

                    ui.label("Label");
                    ui.add(
                        TextEdit::singleline(&mut m.host.label)
                            .hint_text("e.g. My Home Server")
                            .desired_width(260.0),
                    );
                    ui.end_row();

                    ui.label("Max Games");
                    ui.add(Slider::new(
                        &mut m.host.game_slots,
                        MIN_GAME_SLOTS..=MAX_GAME_SLOTS,
                    ));
                    ui.end_row();

                    ui.label("Max Seats");
                    ui.horizontal(|ui| {
                        ui.add(Slider::new(&mut m.host.max_seats, MIN_SEATS..=MAX_SEATS));
                        let preview = NodeConfig {
                            max_seats: m.host.max_seats,
                            game_slots: m.host.game_slots,
                            ..NodeConfig::default()
                        };
                        let (eff_slots, seats_per_game) = preview.effective_slots_and_seats();
                        ui.label(
                            RichText::new(format!(
                                "({eff_slots} slots \u{00d7} {seats_per_game} seats/game)"
                            ))
                            .color(theme::MUTED)
                            .small(),
                        );
                    });
                    ui.end_row();

                    ui.label("UDP Port");
                    ui.horizontal(|ui| {
                        ui.add(
                            TextEdit::singleline(&mut m.host.listen_port_text)
                                .hint_text("4000")
                                .desired_width(90.0),
                        );
                        if !port_valid {
                            theme::status_line(ui, "Enter a port between 1 and 65535.", Tone::Error);
                        }
                    });
                    ui.end_row();

                    ui.label("Auto-start");
                    ui.horizontal(|ui| {
                        let toggle = theme::toggle_switch(ui, &mut m.host.auto_start, !active);
                        let label = ui.add_enabled(
                            !active,
                            egui::Label::new("Start hosting when the launcher opens").sense(
                                if !active { Sense::click() } else { Sense::hover() },
                            ),
                        );
                        let label = if !active {
                            label.on_hover_cursor(CursorIcon::PointingHand)
                        } else {
                            label
                        };
                        if !active && label.clicked() {
                            m.host.auto_start = !m.host.auto_start;
                        }
                        let _ = toggle;
                    });
                    ui.end_row();
                });
        });

        ui.add_space(8.0);
        ui.horizontal(|ui| {
            let save_blocked = if active {
                Some("stop the hosted node before changing settings".to_owned())
            } else if let Some(op) = m.busy {
                Some(format!("{} is in progress", op.label()))
            } else if !port_valid {
                Some("UDP port must be between 1 and 65535".to_owned())
            } else {
                None
            };
            if gated(
                ui,
                theme::primary_button("Save Settings"),
                save_blocked.as_deref(),
                "Save Settings",
            ) {
                if let Ok(settings) = m.host.draft_settings(&m.settings.host_node) {
                    out.push(Action::HostSaveSettings(settings));
                }
            }
            if active {
                ui.label(
                    RichText::new("Stop the hosted node to edit configuration.")
                        .color(theme::MUTED)
                        .small(),
                );
            } else if unsaved {
                ui.label(RichText::new("Unsaved changes").color(theme::WARN).small());
            }
        });
    });
}

fn log_card(ui: &mut Ui, m: &Model) {
    card(ui, "Node Log", |ui| {
        Frame::new()
            .fill(theme::BG)
            .stroke(Stroke::new(1.0, theme::BORDER))
            .corner_radius(CornerRadius::same(6))
            .inner_margin(Margin::same(10))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ScrollArea::vertical()
                    .id_salt("host_node_log_scroll")
                    .max_height(180.0)
                    .min_scrolled_height(110.0)
                    .stick_to_bottom(true)
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        if m.host.status.logs.is_empty() {
                            ui.label(
                                RichText::new("No node output yet.")
                                    .color(theme::MUTED)
                                    .monospace(),
                            );
                            return;
                        }
                        for entry in &m.host.status.logs {
                            ui.label(
                                RichText::new(&entry.line)
                                    .color(log_stream_color(entry.stream))
                                    .monospace(),
                            );
                        }
                    });
            });
    });
}

pub fn show(ui: &mut Ui, m: &mut Model, out: &mut Vec<Action>) {
    if let Some(notice) = &m.host.notice {
        let tone = if m.host.closing_after_drain || m.host.pending_after_drain.is_some() {
            Tone::Warn
        } else {
            Tone::Info
        };
        let color = tone.color();
        Frame::new()
            .fill(color.gamma_multiply(0.14))
            .stroke(Stroke::new(1.0, color))
            .corner_radius(CornerRadius::same(6))
            .inner_margin(Margin::symmetric(10, 6))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                theme::status_line(ui, notice, tone);
            });
        ui.add_space(10.0);
    }

    ScrollArea::vertical()
        .id_salt("host_node_tab_scroll")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            status_card(ui, m, out);
            ui.add_space(10.0);
            metrics_strip(ui, m);
            ui.add_space(10.0);
            config_card(ui, m, out);
            ui.add_space(10.0);
            log_card(ui, m);
        });
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;
    use std::time::Instant;

    use egui::{Pos2, Rect, Shape};
    use launcher_core::brand::Brand;
    use launcher_core::types::{D2rInstall, Status};
    use node_supervisor::ReachabilityReport;

    use super::*;

    fn test_brand() -> Brand {
        Brand::from_str(
            r#"{
                "schemaVersion": 1, "productId": "example-mod", "displayName": "Example Mod",
                "launcherName": "Example Mod Launcher", "exeBaseName": "Example-Mod-Launcher",
                "userAgent": "Example-Mod-Launcher", "site": "https://example.invalid/example-mod/",
                "defaultChannel": "stable", "channels": ["stable"], "dataFolder": "example-mod-launcher",
                "installFolder": "Example Mod", "archiveBase": "example-mod", "requiredMods": ["example-mod"],
                "links": { "homepage": "https://example.invalid/", "issues": "", "source": "" }
            }"#,
        )
        .unwrap()
    }

    fn collect_texts(shape: &Shape, out: &mut Vec<String>) {
        match shape {
            Shape::Text(t) => out.push(t.galley.job.text.clone()),
            Shape::Vec(shapes) => {
                for child in shapes {
                    collect_texts(child, out);
                }
            }
            _ => {}
        }
    }

    fn render(model: &mut Model) -> Vec<String> {
        let ctx = egui::Context::default();
        theme::apply(&ctx);
        let raw = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(960.0, 960.0))),
            ..Default::default()
        };
        let mut actions = Vec::new();
        let output = ctx.run_ui(raw, |ui| {
            egui::CentralPanel::default()
                .frame(Frame::NONE.fill(theme::BG).inner_margin(Margin::symmetric(18, 12)))
                .show(ui, |ui| show(ui, model, &mut actions));
        });
        let mut texts = Vec::new();
        for clipped in &output.shapes {
            collect_texts(&clipped.shape, &mut texts);
        }
        output.drop_without_applying_deltas();
        texts
    }

    #[test]
    fn host_node_screen_renders_all_states_and_metrics() {
        let mut model = Model::new(test_brand(), PathBuf::from("/data"), Instant::now());
        model.status = Some(Status {
            launcher_version: "1.0.0".into(),
            product_id: "example-mod".into(),
            display_name: "Example Mod".into(),
            site: "https://example.invalid/example-mod/".into(),
            channel: "stable".into(),
            install_dir: PathBuf::from("/install"),
            installed_version: Some("1.0.0".into()),
            foreign_install: false,
            available: None,
            offline_reason: None,
            launcher_update: None,
            d2r: Some(D2rInstall {
                path: PathBuf::from("/d2r"),
                source: "settings".into(),
                build_info: None,
            }),
            sign_in: None,
            game_running: false,
            d2r_error: None,
        });
        model.host.status.reachability = ReachabilityReport {
            status: ReachabilityStatus::Ipv6DirectReady,
            global_ipv6_addrs: vec!["2001:db8::1".parse().unwrap()],
            listen_port: 4000,
            detail: "Global IPv6 ready on UDP 4000 (2001:db8::1).".into(),
        };
        model.host.status.push_log(LogStream::Stdout, "Realm QUIC listening");

        let stopped_texts = render(&mut model);
        for expected in [
            "Host Game Node",
            "Stopped",
            "IPv6 Direct Ready",
            "Start Hosting",
            "Active Games",
            "Active Players",
            "Link State",
            "Last Save Flush",
            "Node Configuration",
            "Save Settings",
            "Realm QUIC listening",
        ] {
            assert!(
                stopped_texts.iter().any(|t| t.contains(expected)),
                "missing {expected:?} in {stopped_texts:?}"
            );
        }

        model.host.status.state = NodeState::Running;
        model.host.status.pid = Some(4242);
        model.host.status.node_id = Some("node-alpha".into());
        model.host.status.gsid = Some(7);
        model.host.status.link_state = LinkState::Linked;
        let running_texts = render(&mut model);
        assert!(running_texts.iter().any(|t| t.contains("Drain & Stop")));
        assert!(running_texts.iter().any(|t| t.contains("node-alpha")));
        assert!(running_texts.iter().any(|t| t.contains("Linked")));

        model.host.status.state = NodeState::Draining;
        let draining_texts = render(&mut model);
        assert!(draining_texts.iter().any(|t| t.contains("Draining...")));

        model.host.status.state = NodeState::Error("hub refused".into());
        let error_texts = render(&mut model);
        assert!(error_texts.iter().any(|t| t.contains("hub refused")));
    }

    #[test]
    fn enrollment_modes_and_community_lease_status_render_cleanly() {
        let mut model = Model::new(test_brand(), PathBuf::from("/data"), Instant::now());
        model.host.password = node_supervisor::Zeroizing::new("TopSecretPassword42!".into());

        let community_texts = render(&mut model);
        for expected in [
            "Community Auto-Enroll (Account)",
            "Operator Bundle File",
            "Account Name",
            "Password",
            "In-memory only",
            "Enter your realm account and password to enroll.",
        ] {
            assert!(
                community_texts.iter().any(|t| t.contains(expected)),
                "missing {expected:?} in {community_texts:?}"
            );
        }
        assert!(
            !community_texts.iter().any(|t| t.contains("Link bundle")),
            "community mode should hide bundle path input"
        );
        assert!(
            !community_texts
                .iter()
                .any(|t| t.contains("TopSecretPassword42!")),
            "password must be masked and never rendered in plaintext"
        );

        model.host.set_enrollment_mode(EnrollmentMode::BundleFile);
        let bundle_texts = render(&mut model);
        assert!(bundle_texts.iter().any(|t| t.contains("Link bundle")));
        assert!(bundle_texts.iter().any(|t| t.contains("Browse...")));
        assert!(!bundle_texts.iter().any(|t| t.contains("Account Name")));

        model.host.status.state = NodeState::Running;
        model.host.status.node_id = Some("community-us-west-1".into());
        model.host.status.gsid = Some(42);
        model.host.status.enrolled_account = Some("player-one".into());
        model.host.status.lease_expires_at_unix = Some(unix_now_secs() + 23 * 3600 + 45 * 60 + 30);
        model.host.status.lease_renewals = 2;
        let active_texts = render(&mut model);
        for expected in [
            "community-us-west-1",
            "42",
            "Expires in 23h 45m (2 renewals)",
            "player-one",
        ] {
            assert!(
                active_texts.iter().any(|t| t.contains(expected)),
                "missing {expected:?} in {active_texts:?}"
            );
        }

        model.host.status.enrollment_source =
            Some(node_supervisor::EnrollmentSource::CommunityEnrollment);
        model.host.status.lease_expires_at_unix = None;
        model.host.status.lease_renewals = 0;
        let never_texts = render(&mut model);
        assert!(never_texts.iter().any(|t| t == "No expiry"), "{never_texts:?}");
        assert!(!never_texts.iter().any(|t| t.contains("Expires in")), "{never_texts:?}");
    }

    #[test]
    fn format_lease_status_formats_countdown_renewals_and_expiry() {
        let now = 1_800_000_000;
        assert_eq!(
            format_lease_status(now + 23 * 3600 + 45 * 60 + 10, now, 0),
            ("Expires in 23h 45m".to_owned(), Tone::Ok)
        );
        assert_eq!(
            format_lease_status(now + 30 * 60, now, 1),
            ("Expires in 30m (1 renewal)".to_owned(), Tone::Warn)
        );
        assert_eq!(
            format_lease_status(now, now, 3),
            ("Expired (3 renewals)".to_owned(), Tone::Error)
        );
    }
}
