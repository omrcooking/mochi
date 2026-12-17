#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod dll;

use dll::{EngineMode, MochiDll, StatusSnapshot};
use eframe::egui;
use std::time::{Duration, Instant};

// Refined Mochi Dark Palette
const BG_WINDOW: egui::Color32 = egui::Color32::from_rgb(20, 22, 29);
const BG_TITLEBAR: egui::Color32 = egui::Color32::from_rgb(16, 18, 24);
const BG_CARD: egui::Color32 = egui::Color32::from_rgb(28, 31, 41);
const BG_INPUT: egui::Color32 = egui::Color32::from_rgb(18, 20, 27);
const BORDER_SUBTLE: egui::Color32 = egui::Color32::from_rgb(44, 49, 64);

const TEXT_PRIMARY: egui::Color32 = egui::Color32::from_rgb(241, 245, 249);
const TEXT_MUTED: egui::Color32 = egui::Color32::from_rgb(148, 163, 184);

const ACCENT_MINT: egui::Color32 = egui::Color32::from_rgb(74, 222, 128);
const ACCENT_ROSE: egui::Color32 = egui::Color32::from_rgb(251, 113, 133);
const ACCENT_AMBER: egui::Color32 = egui::Color32::from_rgb(251, 191, 36);
const TEXT_ON_ACCENT: egui::Color32 = egui::Color32::from_rgb(15, 23, 19);

#[derive(PartialEq, Eq, Clone, Copy)]
enum Tab {
    Host,
    Join,
}

struct MochiApp {
    dll: Result<MochiDll, String>,
    status: Option<StatusSnapshot>,
    last_poll: Instant,
    tab: Tab,
    player_name: String,
    port_text: String,
    invite_input: String,
    peer_code_input: String,
    notice: Option<(String, bool)>,
    is_maximized: bool,
}

impl MochiApp {
    fn new(cc: &eframe::CreationContext<'_>) -> Self {
        load_fonts(&cc.egui_ctx);
        configure_style(&cc.egui_ctx);
        let dll = MochiDll::load();
        let status = dll.as_ref().ok().and_then(|d| d.status());
        Self {
            dll,
            status,
            last_poll: Instant::now(),
            tab: Tab::Host,
            player_name: "Player".to_string(),
            port_text: "24642".to_string(),
            invite_input: String::new(),
            peer_code_input: String::new(),
            notice: None,
            is_maximized: false,
        }
    }

    fn parsed_port(&self) -> u16 {
        self.port_text.trim().parse::<u16>().unwrap_or(24642)
    }

    fn copy_text(&mut self, text: &str, label: &str) {
        if let Ok(mut cb) = arboard::Clipboard::new() {
            if cb.set_text(text.to_string()).is_ok() {
                self.notice = Some((format!("{label} copied to clipboard."), false));
                return;
            }
        }
        self.notice = Some(("Failed to copy to clipboard.".to_string(), true));
    }

    fn refresh_status(&mut self) {
        if let Ok(d) = &self.dll {
            self.status = d.status();
        }
        self.last_poll = Instant::now();
    }

    fn leave_room(&mut self) {
        if let Ok(d) = &self.dll {
            d.stop();
        }
        self.peer_code_input.clear();
        self.notice = Some(("Left room.".to_string(), false));
        self.refresh_status();
    }

    fn draw_title_bar(&mut self, ctx: &egui::Context) {
        egui::TopBottomPanel::top("custom_title_bar")
            .exact_height(42.0)
            .frame(
                egui::Frame::none()
                    .fill(BG_TITLEBAR)
                    .stroke(egui::Stroke::new(1.0, BORDER_SUBTLE))
                    .inner_margin(egui::Margin::symmetric(14.0, 0.0)),
            )
            .show(ctx, |ui| {
                let title_rect = ui.max_rect();
                let drag_resp = ui.interact(
                    title_rect,
                    ui.id().with("titlebar_drag"),
                    egui::Sense::click_and_drag(),
                );
                if drag_resp.drag_started_by(egui::PointerButton::Primary) {
                    ctx.send_viewport_cmd(egui::ViewportCommand::StartDrag);
                }
                if drag_resp.double_clicked() {
                    self.is_maximized = !self.is_maximized;
                    ctx.send_viewport_cmd(egui::ViewportCommand::Maximized(self.is_maximized));
                }

                ui.horizontal_centered(|ui| {
                    ui.label(
                        egui::RichText::new("●")
                            .size(14.0)
                            .color(ACCENT_MINT),
                    );
                    ui.label(
                        egui::RichText::new("Mochi")
                            .size(15.0)
                            .strong()
                            .color(TEXT_PRIMARY),
                    );

                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.spacing_mut().item_spacing.x = 4.0;
                        if window_control_button(ui, WindowControl::Close)
                            .on_hover_text("Close")
                            .clicked()
                        {
                            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                        }

                        let max_kind = if self.is_maximized {
                            WindowControl::Restore
                        } else {
                            WindowControl::Maximize
                        };
                        if window_control_button(ui, max_kind)
                            .on_hover_text("Maximize")
                            .clicked()
                        {
                            self.is_maximized = !self.is_maximized;
                            ctx.send_viewport_cmd(egui::ViewportCommand::Maximized(
                                self.is_maximized,
                            ));
                        }

                        if window_control_button(ui, WindowControl::Minimize)
                            .on_hover_text("Minimize")
                            .clicked()
                        {
                            ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(true));
                        }
                    });
                });
            });
    }
}

impl eframe::App for MochiApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        if self.last_poll.elapsed() >= Duration::from_millis(350) {
            self.refresh_status();
        }
        ctx.request_repaint_after(Duration::from_millis(350));

        self.draw_title_bar(ctx);

        egui::CentralPanel::default()
            .frame(
                egui::Frame::none()
                    .fill(BG_WINDOW)
                    .stroke(egui::Stroke::new(1.0, BORDER_SUBTLE))
                    .inner_margin(20.0),
            )
            .show(ctx, |ui| {
                if let Err(err) = &self.dll {
                    ui.vertical_centered(|ui| {
                        ui.add_space(80.0);
                        ui.label(
                            egui::RichText::new("MochiNetwork.dll Not Found")
                                .size(20.0)
                                .strong()
                                .color(ACCENT_ROSE),
                        );
                        ui.add_space(10.0);
                        ui.label(egui::RichText::new(err).size(13.5).color(TEXT_MUTED));
                    });
                    return;
                }

                let mode = self
                    .status
                    .as_ref()
                    .map(|s| s.mode.clone())
                    .unwrap_or(EngineMode::Idle);
                let is_active = mode != EngineMode::Idle;

                // Top Status & Profile Bar
                card_frame().show(ui, |ui| {
                    ui.horizontal(|ui| {
                        let btn_fill = if is_active {
                            ACCENT_MINT
                        } else {
                            egui::Color32::from_rgb(56, 62, 80)
                        };
                        let icon_color = if is_active {
                            TEXT_ON_ACCENT
                        } else {
                            TEXT_PRIMARY
                        };
                        let power_resp = power_circle_button(ui, btn_fill, icon_color)
                            .on_hover_text(if is_active {
                                "Leave Room"
                            } else {
                                "Offline"
                            });

                        if power_resp.clicked() && is_active {
                            self.leave_room();
                        }

                        ui.add_space(8.0);
                        ui.vertical(|ui| {
                            ui.horizontal(|ui| {
                                let (badge_txt, badge_col) = match mode {
                                    EngineMode::Idle => ("Offline", TEXT_MUTED),
                                    EngineMode::Host => ("Host Active", ACCENT_MINT),
                                    EngineMode::Client => ("Connected", ACCENT_MINT),
                                };
                                ui.label(
                                    egui::RichText::new(badge_txt)
                                        .size(16.0)
                                        .strong()
                                        .color(badge_col),
                                );
                            });

                            let vip = self
                                .status
                                .as_ref()
                                .map(|s| s.virtual_ip.clone())
                                .unwrap_or_else(|| "26.0.0.1".to_string());
                            ui.horizontal(|ui| {
                                ui.label(
                                    egui::RichText::new("Virtual IP:")
                                        .size(13.0)
                                        .color(TEXT_MUTED),
                                );
                                ui.label(
                                    egui::RichText::new(&vip)
                                        .monospace()
                                        .size(13.0)
                                        .color(TEXT_PRIMARY),
                                );
                                if subtle_button(ui, "Copy").clicked() {
                                    self.copy_text(&vip, "Virtual IP");
                                }
                            });
                        });

                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            ui.add_enabled(
                                !is_active,
                                egui::TextEdit::singleline(&mut self.port_text)
                                    .desired_width(68.0),
                            );
                            ui.label(egui::RichText::new("Port:").size(13.0).color(TEXT_MUTED));
                            ui.add_space(10.0);
                            ui.add_enabled(
                                !is_active,
                                egui::TextEdit::singleline(&mut self.player_name)
                                    .desired_width(150.0),
                            );
                            ui.label(egui::RichText::new("Name:").size(13.0).color(TEXT_MUTED));
                        });
                    });
                });

                ui.add_space(14.0);

                // 2-Column Main Workspace
                let avail_w = ui.available_width();
                let left_w = (avail_w * 0.57).floor();
                let right_w = avail_w - left_w - 14.0;
                let col_h = ui.available_height();

                ui.horizontal_top(|ui| {
                    // LEFT COLUMN: Host / Join & Instructions
                    ui.allocate_ui_with_layout(
                        egui::vec2(left_w, col_h),
                        egui::Layout::top_down(egui::Align::LEFT),
                        |ui| {
                            if !is_active {
                                ui.horizontal(|ui| {
                                    if tab_pill(ui, "Host Room", self.tab == Tab::Host)
                                        .clicked()
                                    {
                                        self.tab = Tab::Host;
                                    }
                                    ui.add_space(6.0);
                                    if tab_pill(ui, "Join Room", self.tab == Tab::Join)
                                        .clicked()
                                    {
                                        self.tab = Tab::Join;
                                    }
                                });
                                ui.add_space(10.0);

                                card_frame().show(ui, |ui| {
                                    ui.set_min_width(ui.available_width());
                                    if self.tab == Tab::Host {
                                        ui.label(
                                            egui::RichText::new("Create a New Room")
                                                .size(16.0)
                                                .strong()
                                                .color(TEXT_PRIMARY),
                                        );
                                        ui.add_space(8.0);
                                        ui.label(
                                            egui::RichText::new(
                                                "1. Start your game in Host / Co-op mode.",
                                            )
                                            .size(13.5)
                                            .color(TEXT_MUTED),
                                        );
                                        ui.label(
                                            egui::RichText::new(
                                                "2. Click Create Room below and send the invite code to your friend.",
                                            )
                                            .size(13.5)
                                            .color(TEXT_MUTED),
                                        );
                                        ui.add_space(16.0);

                                        if primary_button(ui, "Create Room", ACCENT_MINT, 170.0)
                                            .clicked()
                                        {
                                            let name = self.player_name.clone();
                                            let port = self.parsed_port();
                                            match self
                                                .dll
                                                .as_ref()
                                                .unwrap()
                                                .start_host(&name, port)
                                            {
                                                Ok(_) => {
                                                    self.notice = Some((
                                                        "Room created! Share the invite code with your friend."
                                                            .to_string(),
                                                        false,
                                                    ));
                                                }
                                                Err(e) => self.notice = Some((e, true)),
                                            }
                                            self.refresh_status();
                                        }
                                    } else {
                                        ui.label(
                                            egui::RichText::new("Join a Friend's Room")
                                                .size(16.0)
                                                .strong()
                                                .color(TEXT_PRIMARY),
                                        );
                                        ui.add_space(8.0);
                                        ui.label(
                                            egui::RichText::new(
                                                "Paste the Mochi invite code from your host below:",
                                            )
                                            .size(13.5)
                                            .color(TEXT_MUTED),
                                        );
                                        ui.add_space(8.0);
                                        ui.add(
                                            egui::TextEdit::singleline(&mut self.invite_input)
                                                .hint_text("MOCHI1:...")
                                                .desired_width(ui.available_width()),
                                        );
                                        ui.add_space(14.0);
                                        if primary_button(ui, "Join Room", ACCENT_ROSE, 170.0)
                                            .clicked()
                                        {
                                            let name = self.player_name.clone();
                                            let code = self.invite_input.clone();
                                            let port = self.parsed_port();
                                            match self
                                                .dll
                                                .as_ref()
                                                .unwrap()
                                                .join_room(&name, &code, port)
                                            {
                                                Ok(_) => {
                                                    self.notice = Some((
                                                        "Tunnel active! Connect to 127.0.0.1 in your game."
                                                            .to_string(),
                                                        false,
                                                    ));
                                                }
                                                Err(e) => self.notice = Some((e, true)),
                                            }
                                            self.refresh_status();
                                        }
                                    }
                                });
                            } else if let Some(st) = self.status.clone() {
                                card_frame().show(ui, |ui| {
                                    ui.set_min_width(ui.available_width());
                                    if st.mode == EngineMode::Host {
                                        ui.label(
                                            egui::RichText::new("Invite Code")
                                                .size(15.5)
                                                .strong()
                                                .color(ACCENT_MINT),
                                        );
                                        ui.label(
                                            egui::RichText::new(
                                                "Send this code to your friend:",
                                            )
                                            .size(13.0)
                                            .color(TEXT_MUTED),
                                        );
                                        ui.add_space(6.0);
                                        if let Some(code) = &st.invite_code {
                                            ui.horizontal(|ui| {
                                                let mut preview = code.clone();
                                                ui.add(
                                                    egui::TextEdit::singleline(&mut preview)
                                                        .font(egui::TextStyle::Monospace)
                                                        .desired_width(
                                                            ui.available_width() - 92.0,
                                                        ),
                                                );
                                                if subtle_button(ui, "Copy").clicked() {
                                                    self.copy_text(code, "Invite code");
                                                }
                                            });
                                        }

                                        ui.add_space(14.0);
                                        ui.separator();
                                        ui.add_space(10.0);

                                        ui.label(
                                            egui::RichText::new("Strict NAT Fallback (Optional)")
                                                .size(14.0)
                                                .strong()
                                                .color(TEXT_PRIMARY),
                                        );
                                        ui.label(
                                            egui::RichText::new(
                                                "If your friend can't connect directly, paste their Response Code here:",
                                            )
                                            .size(12.5)
                                            .color(TEXT_MUTED),
                                        );
                                        ui.add_space(6.0);
                                        ui.horizontal(|ui| {
                                            ui.add(
                                                egui::TextEdit::singleline(
                                                    &mut self.peer_code_input,
                                                )
                                                .hint_text("MOCHI1:...")
                                                .desired_width(ui.available_width() - 80.0),
                                            );
                                            if subtle_button(ui, "Add").clicked() {
                                                let code = self.peer_code_input.clone();
                                                match self
                                                    .dll
                                                    .as_ref()
                                                    .unwrap()
                                                    .add_peer_code(&code)
                                                {
                                                    Ok(n) => {
                                                        self.peer_code_input.clear();
                                                        self.notice = Some((
                                                            format!("Added {n}, punching NAT..."),
                                                            false,
                                                        ));
                                                    }
                                                    Err(e) => self.notice = Some((e, true)),
                                                }
                                                self.refresh_status();
                                            }
                                        });

                                        ui.add_space(16.0);
                                        if primary_button(ui, "Close Room", ACCENT_ROSE, 150.0)
                                            .clicked()
                                        {
                                            self.leave_room();
                                        }
                                    } else {
                                        let tunnel_ready = st.peers.iter().any(|p| p.connected);
                                        let (box_bg, box_border, title_col, title_txt) =
                                            if tunnel_ready {
                                                (
                                                    egui::Color32::from_rgb(24, 42, 34),
                                                    egui::Color32::from_rgb(46, 92, 68),
                                                    ACCENT_MINT,
                                                    "Tunnel Connected — Ready to Play",
                                                )
                                            } else {
                                                (
                                                    egui::Color32::from_rgb(44, 38, 22),
                                                    egui::Color32::from_rgb(100, 82, 36),
                                                    ACCENT_AMBER,
                                                    "Waiting for P2P Tunnel...",
                                                )
                                            };
                                        egui::Frame::none()
                                            .fill(box_bg)
                                            .stroke(egui::Stroke::new(1.0, box_border))
                                            .rounding(10.0)
                                            .inner_margin(14.0)
                                            .show(ui, |ui| {
                                                ui.label(
                                                    egui::RichText::new(title_txt)
                                                        .size(15.0)
                                                        .strong()
                                                        .color(title_col),
                                                );
                                                ui.add_space(4.0);
                                                if !tunnel_ready {
                                                    ui.label(
                                                        egui::RichText::new(
                                                            "Send your Response Code below to the Host so both sides can punch NAT, then join 127.0.0.1:",
                                                        )
                                                        .size(12.5)
                                                        .color(TEXT_PRIMARY),
                                                    );
                                                } else {
                                                    ui.label(
                                                        egui::RichText::new(
                                                            "In your game, go to Join LAN Game / Enter IP and use:",
                                                        )
                                                        .size(13.0)
                                                        .color(TEXT_PRIMARY),
                                                    );
                                                }
                                                ui.add_space(8.0);
                                                ui.horizontal(|ui| {
                                                    ui.label(
                                                        egui::RichText::new("127.0.0.1")
                                                            .monospace()
                                                            .size(18.0)
                                                            .strong()
                                                            .color(ACCENT_MINT),
                                                    );
                                                    ui.add_space(10.0);
                                                    if subtle_button(ui, "Copy 127.0.0.1")
                                                        .clicked()
                                                    {
                                                        self.copy_text("127.0.0.1", "Game IP");
                                                    }
                                                });
                                            });

                                        if let Some(resp) = &st.response_code {
                                            ui.add_space(12.0);
                                            ui.label(
                                                egui::RichText::new(
                                                    "Response Code (Send to Host if NAT blocks connection):",
                                                )
                                                .size(12.5)
                                                .color(TEXT_MUTED),
                                            );
                                            ui.add_space(4.0);
                                            ui.horizontal(|ui| {
                                                let mut preview = resp.clone();
                                                ui.add(
                                                    egui::TextEdit::singleline(&mut preview)
                                                        .font(egui::TextStyle::Monospace)
                                                        .desired_width(
                                                            ui.available_width() - 92.0,
                                                        ),
                                                );
                                                if subtle_button(ui, "Copy").clicked() {
                                                    self.copy_text(resp, "Response code");
                                                }
                                            });
                                        }

                                        ui.add_space(16.0);
                                        if primary_button(ui, "Leave Room", ACCENT_ROSE, 150.0)
                                            .clicked()
                                        {
                                            self.leave_room();
                                        }
                                    }
                                });
                            }

                            if let Some((msg, is_err)) = &self.notice {
                                ui.add_space(10.0);
                                let color = if *is_err { ACCENT_ROSE } else { ACCENT_MINT };
                                ui.label(egui::RichText::new(msg).size(13.0).color(color));
                            }
                        },
                    );

                    ui.add_space(14.0);

                    // RIGHT COLUMN: Peers & Live Logs
                    ui.allocate_ui_with_layout(
                        egui::vec2(right_w, col_h),
                        egui::Layout::top_down(egui::Align::LEFT),
                        |ui| {
                            card_frame().show(ui, |ui| {
                                ui.set_min_width(ui.available_width());
                                ui.horizontal(|ui| {
                                    ui.label(
                                        egui::RichText::new("Peers")
                                            .size(15.0)
                                            .strong()
                                            .color(TEXT_PRIMARY),
                                    );
                                    ui.with_layout(
                                        egui::Layout::right_to_left(egui::Align::Center),
                                        |ui| {
                                            if is_active && subtle_button(ui, "Ping").clicked() {
                                                if let Ok(d) = &self.dll {
                                                    d.ping_peers();
                                                }
                                            }
                                        },
                                    );
                                });
                                ui.add_space(4.0);
                                ui.separator();
                                ui.add_space(6.0);

                                let peers = self
                                    .status
                                    .as_ref()
                                    .map(|s| s.peers.clone())
                                    .unwrap_or_default();

                                if peers.is_empty() {
                                    ui.label(
                                        egui::RichText::new("No peers connected yet.")
                                            .size(13.0)
                                            .color(TEXT_MUTED),
                                    );
                                } else {
                                    for p in peers {
                                        ui.horizontal(|ui| {
                                            let dot_color = if p.connected {
                                                ACCENT_MINT
                                            } else {
                                                ACCENT_AMBER
                                            };
                                            ui.label(egui::RichText::new("●").color(dot_color));
                                            ui.label(
                                                egui::RichText::new(&p.name)
                                                    .size(13.5)
                                                    .strong()
                                                    .color(TEXT_PRIMARY),
                                            );
                                            ui.label(
                                                egui::RichText::new(&p.virtual_ip)
                                                    .monospace()
                                                    .size(12.0)
                                                    .color(TEXT_MUTED),
                                            );
                                            ui.with_layout(
                                                egui::Layout::right_to_left(egui::Align::Center),
                                                |ui| {
                                                    let ping_str = match (p.connected, p.rtt_ms) {
                                                        (true, Some(ms)) => format!("{ms} ms"),
                                                        (true, None) => "Connected".to_string(),
                                                        (false, _) => "Connecting...".to_string(),
                                                    };
                                                    ui.label(
                                                        egui::RichText::new(ping_str)
                                                            .size(12.5)
                                                            .color(dot_color),
                                                    );
                                                },
                                            );
                                        });
                                        ui.add_space(4.0);
                                    }
                                }
                            });

                            ui.add_space(12.0);

                            // Live Logs Card
                            if let Some(st) = &self.status {
                                card_frame().show(ui, |ui| {
                                    ui.set_min_width(ui.available_width());
                                    ui.horizontal(|ui| {
                                        ui.label(
                                            egui::RichText::new("Activity Log")
                                                .size(14.5)
                                                .strong()
                                                .color(TEXT_PRIMARY),
                                        );
                                        ui.with_layout(
                                            egui::Layout::right_to_left(egui::Align::Center),
                                            |ui| {
                                                let tx_kb = st.total_tx_bytes as f64 / 1024.0;
                                                let rx_kb = st.total_rx_bytes as f64 / 1024.0;
                                                ui.label(
                                                    egui::RichText::new(format!(
                                                        "↑ {tx_kb:.1} KB  ↓ {rx_kb:.1} KB"
                                                    ))
                                                    .monospace()
                                                    .size(11.5)
                                                    .color(TEXT_MUTED),
                                                );
                                            },
                                        );
                                    });
                                    ui.add_space(4.0);
                                    ui.separator();
                                    ui.add_space(4.0);

                                    egui::ScrollArea::vertical()
                                        .max_height(240.0)
                                        .stick_to_bottom(true)
                                        .show(ui, |ui| {
                                            for line in &st.logs {
                                                ui.label(
                                                    egui::RichText::new(line)
                                                        .size(12.0)
                                                        .color(TEXT_MUTED),
                                                );
                                            }
                                        });
                                });
                            }
                        },
                    );
                });
            });
    }
}

#[derive(Clone, Copy)]
enum WindowControl {
    Minimize,
    Maximize,
    Restore,
    Close,
}

fn window_control_button(ui: &mut egui::Ui, kind: WindowControl) -> egui::Response {
    let size = egui::vec2(38.0, 28.0);
    let (rect, resp) = ui.allocate_exact_size(size, egui::Sense::click());

    if ui.is_rect_visible(rect) {
        let hovered = resp.hovered();
        let active = resp.is_pointer_button_down_on();

        let bg = match (kind, active, hovered) {
            (WindowControl::Close, true, _) => egui::Color32::from_rgb(185, 28, 28),
            (WindowControl::Close, false, true) => egui::Color32::from_rgb(220, 38, 38),
            (_, true, _) => egui::Color32::from_rgb(55, 62, 82),
            (_, false, true) => egui::Color32::from_rgb(40, 45, 60),
            _ => egui::Color32::TRANSPARENT,
        };
        if bg != egui::Color32::TRANSPARENT {
            ui.painter().rect_filled(rect, 6.0, bg);
        }

        let icon_color = match (kind, hovered) {
            (WindowControl::Close, true) => egui::Color32::WHITE,
            (WindowControl::Close, false) => TEXT_PRIMARY,
            (_, true) => TEXT_PRIMARY,
            (_, false) => TEXT_MUTED,
        };
        let stroke = egui::Stroke::new(1.4, icon_color);
        let c = rect.center();

        match kind {
            WindowControl::Minimize => {
                ui.painter().line_segment(
                    [egui::pos2(c.x - 5.0, c.y + 0.5), egui::pos2(c.x + 5.0, c.y + 0.5)],
                    stroke,
                );
            }
            WindowControl::Maximize => {
                let box_rect = egui::Rect::from_center_size(c, egui::vec2(9.0, 9.0));
                ui.painter().rect_stroke(box_rect, 1.5, stroke);
            }
            WindowControl::Restore => {
                let back = egui::Rect::from_center_size(
                    egui::pos2(c.x + 1.5, c.y - 1.5),
                    egui::vec2(7.5, 7.5),
                );
                let front = egui::Rect::from_center_size(
                    egui::pos2(c.x - 1.5, c.y + 1.5),
                    egui::vec2(7.5, 7.5),
                );
                ui.painter().rect_stroke(back, 1.0, stroke);
                ui.painter().rect_filled(front, 1.0, if bg != egui::Color32::TRANSPARENT { bg } else { BG_TITLEBAR });
                ui.painter().rect_stroke(front, 1.0, stroke);
            }
            WindowControl::Close => {
                let d = 4.5;
                ui.painter().line_segment(
                    [egui::pos2(c.x - d, c.y - d), egui::pos2(c.x + d, c.y + d)],
                    stroke,
                );
                ui.painter().line_segment(
                    [egui::pos2(c.x + d, c.y - d), egui::pos2(c.x - d, c.y + d)],
                    stroke,
                );
            }
        }
    }

    resp
}

fn power_circle_button(
    ui: &mut egui::Ui,
    fill: egui::Color32,
    icon_color: egui::Color32,
) -> egui::Response {
    let size = egui::vec2(44.0, 44.0);
    let (rect, resp) = ui.allocate_exact_size(size, egui::Sense::click());
    if ui.is_rect_visible(rect) {
        let center = rect.center();
        let bg = if resp.hovered() {
            fill.gamma_multiply(1.08)
        } else {
            fill
        };
        ui.painter().circle_filled(center, 22.0, bg);

        let stroke = egui::Stroke::new(2.2, icon_color);
        let r = 8.0;
        let start_angle = -std::f32::consts::FRAC_PI_2 + 0.55;
        let end_angle = start_angle + std::f32::consts::TAU - 1.1;
        let steps = 24;
        let mut pts = Vec::with_capacity(steps + 1);
        for i in 0..=steps {
            let t = i as f32 / steps as f32;
            let a = start_angle + t * (end_angle - start_angle);
            pts.push(egui::pos2(center.x + r * a.cos(), center.y + r * a.sin()));
        }
        ui.painter().add(egui::Shape::line(pts, stroke));
        ui.painter().line_segment(
            [
                egui::pos2(center.x, center.y - r - 2.0),
                egui::pos2(center.x, center.y - 1.0),
            ],
            stroke,
        );
    }
    resp
}

fn card_frame() -> egui::Frame {
    egui::Frame::none()
        .fill(BG_CARD)
        .stroke(egui::Stroke::new(1.0, BORDER_SUBTLE))
        .rounding(12.0)
        .inner_margin(16.0)
}

fn tab_pill(ui: &mut egui::Ui, label: &str, selected: bool) -> egui::Response {
    let fill = if selected {
        egui::Color32::from_rgb(44, 50, 66)
    } else {
        BG_CARD
    };
    let text_col = if selected { TEXT_PRIMARY } else { TEXT_MUTED };
    let btn = egui::Button::new(egui::RichText::new(label).size(13.5).strong().color(text_col))
        .fill(fill)
        .stroke(egui::Stroke::new(1.0, BORDER_SUBTLE))
        .rounding(8.0)
        .min_size(egui::vec2(140.0, 34.0));
    ui.add(btn)
}

fn primary_button(
    ui: &mut egui::Ui,
    label: &str,
    fill: egui::Color32,
    width: f32,
) -> egui::Response {
    let btn = egui::Button::new(
        egui::RichText::new(label)
            .size(14.5)
            .strong()
            .color(TEXT_ON_ACCENT),
    )
    .fill(fill)
    .rounding(8.0)
    .min_size(egui::vec2(width, 38.0));
    ui.add(btn)
}

fn subtle_button(ui: &mut egui::Ui, label: &str) -> egui::Response {
    let btn = egui::Button::new(egui::RichText::new(label).size(12.5).color(TEXT_PRIMARY))
        .fill(egui::Color32::from_rgb(42, 47, 62))
        .stroke(egui::Stroke::new(1.0, BORDER_SUBTLE))
        .rounding(6.0)
        .min_size(egui::vec2(64.0, 26.0));
    ui.add(btn)
}

fn load_fonts(ctx: &egui::Context) {
    let mut fonts = egui::FontDefinitions::default();
    if let Ok(bytes) = std::fs::read(r"C:\Windows\Fonts\segoeui.ttf") {
        fonts
            .font_data
            .insert("segoe_ui".to_owned(), egui::FontData::from_owned(bytes));
        if let Some(fam) = fonts.families.get_mut(&egui::FontFamily::Proportional) {
            fam.insert(0, "segoe_ui".to_owned());
        }
    }
    if let Ok(bytes) = std::fs::read(r"C:\Windows\Fonts\consola.ttf") {
        fonts
            .font_data
            .insert("consolas".to_owned(), egui::FontData::from_owned(bytes));
        if let Some(fam) = fonts.families.get_mut(&egui::FontFamily::Monospace) {
            fam.insert(0, "consolas".to_owned());
        }
    }
    ctx.set_fonts(fonts);
}

fn configure_style(ctx: &egui::Context) {
    let mut style = (*ctx.style()).clone();
    style.visuals = egui::Visuals::dark();
    style.visuals.widgets.inactive.bg_fill = BG_INPUT;
    style.visuals.widgets.inactive.bg_stroke = egui::Stroke::new(1.0, BORDER_SUBTLE);
    style.visuals.widgets.hovered.bg_stroke = egui::Stroke::new(1.0, ACCENT_MINT);
    style.visuals.widgets.active.bg_stroke = egui::Stroke::new(1.5, ACCENT_MINT);
    style.spacing.item_spacing = egui::vec2(8.0, 8.0);
    style.spacing.button_padding = egui::vec2(12.0, 6.0);
    ctx.set_style(style);
}

fn main() -> eframe::Result<()> {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([1080.0, 720.0])
            .with_min_inner_size([720.0, 520.0])
            .with_decorations(false)
            .with_title("Mochi"),
        ..Default::default()
    };
    eframe::run_native(
        "Mochi",
        options,
        Box::new(|cc| Ok(Box::new(MochiApp::new(cc)))),
    )
}
