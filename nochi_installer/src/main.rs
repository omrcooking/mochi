#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use eframe::egui;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;

const NOCHI_EXE: &[u8] = include_bytes!("../../target/release/Nochi.exe");
const MOCHI_DLL: &[u8] = include_bytes!("../../target/release/MochiNetwork.dll");

const CREATE_NO_WINDOW: u32 = 0x0800_0000;

const BG_WINDOW: egui::Color32 = egui::Color32::from_rgb(20, 22, 29);
const BG_TITLEBAR: egui::Color32 = egui::Color32::from_rgb(16, 18, 24);
const BG_CARD: egui::Color32 = egui::Color32::from_rgb(28, 31, 41);
const BG_INPUT: egui::Color32 = egui::Color32::from_rgb(18, 20, 27);
const BORDER_SUBTLE: egui::Color32 = egui::Color32::from_rgb(44, 49, 64);

const TEXT_PRIMARY: egui::Color32 = egui::Color32::from_rgb(241, 245, 249);
const TEXT_MUTED: egui::Color32 = egui::Color32::from_rgb(148, 163, 184);
const ACCENT_MINT: egui::Color32 = egui::Color32::from_rgb(74, 222, 128);
const ACCENT_ROSE: egui::Color32 = egui::Color32::from_rgb(251, 113, 133);
const TEXT_ON_ACCENT: egui::Color32 = egui::Color32::from_rgb(15, 23, 19);

#[derive(PartialEq, Eq)]
enum InstallState {
    Ready,
    Done,
    Error(String),
}

struct InstallerApp {
    install_dir: String,
    desktop_shortcut: bool,
    start_menu_shortcut: bool,
    launch_after: bool,
    state: InstallState,
}

impl InstallerApp {
    fn new(cc: &eframe::CreationContext<'_>) -> Self {
        load_fonts(&cc.egui_ctx);
        configure_style(&cc.egui_ctx);

        let default_dir = std::env::var("LOCALAPPDATA")
            .map(|p| PathBuf::from(p).join("Programs").join("Mochi"))
            .unwrap_or_else(|_| PathBuf::from(r"C:\Mochi"));

        Self {
            install_dir: default_dir.to_string_lossy().into_owned(),
            desktop_shortcut: true,
            start_menu_shortcut: true,
            launch_after: true,
            state: InstallState::Ready,
        }
    }

    fn run_install(&mut self, ctx: &egui::Context) {
        let dir = PathBuf::from(self.install_dir.trim());
        if dir.as_os_str().is_empty() {
            self.state = InstallState::Error("Please enter a valid installation folder.".into());
            return;
        }

        if let Err(e) = std::fs::create_dir_all(&dir) {
            self.state = InstallState::Error(format!("Failed to create folder: {e}"));
            return;
        }

        let exe_path = dir.join("Nochi.exe");
        let dll_path = dir.join("MochiNetwork.dll");

        if let Err(e) = std::fs::write(&exe_path, NOCHI_EXE) {
            self.state = InstallState::Error(format!("Failed to write Nochi.exe: {e}"));
            return;
        }
        if let Err(e) = std::fs::write(&dll_path, MOCHI_DLL) {
            self.state = InstallState::Error(format!("Failed to write MochiNetwork.dll: {e}"));
            return;
        }

        if self.desktop_shortcut {
            if let Ok(user_profile) = std::env::var("USERPROFILE") {
                let lnk = PathBuf::from(user_profile).join("Desktop").join("Mochi.lnk");
                let _ = create_shortcut(&lnk, &exe_path, &dir);
            }
        }

        if self.start_menu_shortcut {
            if let Ok(appdata) = std::env::var("APPDATA") {
                let programs = PathBuf::from(appdata)
                    .join("Microsoft")
                    .join("Windows")
                    .join("Start Menu")
                    .join("Programs");
                let lnk = programs.join("Mochi.lnk");
                let _ = create_shortcut(&lnk, &exe_path, &dir);
            }
        }

        if self.launch_after {
            let _ = Command::new(&exe_path).current_dir(&dir).spawn();
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            return;
        }

        self.state = InstallState::Done;
    }

    fn draw_title_bar(&self, ctx: &egui::Context) {
        egui::TopBottomPanel::top("installer_titlebar")
            .exact_height(40.0)
            .frame(
                egui::Frame::none()
                    .fill(BG_TITLEBAR)
                    .stroke(egui::Stroke::new(1.0, BORDER_SUBTLE))
                    .inner_margin(egui::Margin::symmetric(14.0, 0.0)),
            )
            .show(ctx, |ui| {
                let rect = ui.max_rect();
                let drag = ui.interact(
                    rect,
                    ui.id().with("drag"),
                    egui::Sense::click_and_drag(),
                );
                if drag.drag_started_by(egui::PointerButton::Primary) {
                    ctx.send_viewport_cmd(egui::ViewportCommand::StartDrag);
                }

                ui.horizontal_centered(|ui| {
                    ui.label(egui::RichText::new("●").size(13.0).color(ACCENT_MINT));
                    ui.label(
                        egui::RichText::new("Mochi Setup")
                            .size(14.5)
                            .strong()
                            .color(TEXT_PRIMARY),
                    );

                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.spacing_mut().item_spacing.x = 4.0;
                        if window_control_button(ui, true)
                            .on_hover_text("Close")
                            .clicked()
                        {
                            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                        }
                        if window_control_button(ui, false)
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

impl eframe::App for InstallerApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.draw_title_bar(ctx);

        egui::CentralPanel::default()
            .frame(
                egui::Frame::none()
                    .fill(BG_WINDOW)
                    .stroke(egui::Stroke::new(1.0, BORDER_SUBTLE))
                    .inner_margin(22.0),
            )
            .show(ctx, |ui| {
                ui.label(
                    egui::RichText::new("Install Mochi")
                        .size(22.0)
                        .strong()
                        .color(TEXT_PRIMARY),
                );
                ui.label(
                    egui::RichText::new("P2P LAN Tunnel for Windows (Nochi.exe + MochiNetwork.dll)")
                        .size(13.0)
                        .color(TEXT_MUTED),
                );
                ui.add_space(16.0);

                egui::Frame::none()
                    .fill(BG_CARD)
                    .stroke(egui::Stroke::new(1.0, BORDER_SUBTLE))
                    .rounding(12.0)
                    .inner_margin(16.0)
                    .show(ui, |ui| {
                        ui.set_min_width(ui.available_width());

                        match &self.state {
                            InstallState::Ready | InstallState::Error(_) => {
                                ui.label(
                                    egui::RichText::new("Destination Folder")
                                        .size(13.5)
                                        .strong()
                                        .color(TEXT_PRIMARY),
                                );
                                ui.add_space(6.0);
                                ui.add(
                                    egui::TextEdit::singleline(&mut self.install_dir)
                                        .font(egui::TextStyle::Monospace)
                                        .desired_width(ui.available_width()),
                                );
                                ui.add_space(14.0);

                                ui.checkbox(&mut self.desktop_shortcut, "Create Desktop shortcut");
                                ui.checkbox(
                                    &mut self.start_menu_shortcut,
                                    "Create Start Menu shortcut",
                                );
                                ui.checkbox(&mut self.launch_after, "Launch Mochi after install");

                                if let InstallState::Error(err) = &self.state {
                                    ui.add_space(10.0);
                                    ui.label(
                                        egui::RichText::new(err).size(13.0).color(ACCENT_ROSE),
                                    );
                                }
                            }
                            InstallState::Done => {
                                ui.label(
                                    egui::RichText::new("Installation Complete!")
                                        .size(16.0)
                                        .strong()
                                        .color(ACCENT_MINT),
                                );
                                ui.add_space(6.0);
                                ui.label(
                                    egui::RichText::new(format!(
                                        "Mochi was installed to:\n{}",
                                        self.install_dir
                                    ))
                                    .size(13.0)
                                    .color(TEXT_MUTED),
                                );
                            }
                        }
                    });

                ui.with_layout(egui::Layout::bottom_up(egui::Align::RIGHT), |ui| {
                    ui.horizontal(|ui| {
                        match self.state {
                            InstallState::Ready | InstallState::Error(_) => {
                                let install_btn = egui::Button::new(
                                    egui::RichText::new("Install")
                                        .size(14.5)
                                        .strong()
                                        .color(TEXT_ON_ACCENT),
                                )
                                .fill(ACCENT_MINT)
                                .rounding(8.0)
                                .min_size(egui::vec2(130.0, 38.0));
                                if ui.add(install_btn).clicked() {
                                    self.run_install(ctx);
                                }

                                let cancel_btn = egui::Button::new(
                                    egui::RichText::new("Cancel")
                                        .size(13.5)
                                        .color(TEXT_PRIMARY),
                                )
                                .fill(BG_CARD)
                                .stroke(egui::Stroke::new(1.0, BORDER_SUBTLE))
                                .rounding(8.0)
                                .min_size(egui::vec2(96.0, 38.0));
                                if ui.add(cancel_btn).clicked() {
                                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                                }
                            }
                            InstallState::Done => {
                                let finish_btn = egui::Button::new(
                                    egui::RichText::new("Launch Mochi")
                                        .size(14.0)
                                        .strong()
                                        .color(TEXT_ON_ACCENT),
                                )
                                .fill(ACCENT_MINT)
                                .rounding(8.0)
                                .min_size(egui::vec2(140.0, 38.0));
                                if ui.add(finish_btn).clicked() {
                                    let dir = PathBuf::from(self.install_dir.trim());
                                    let _ = Command::new(dir.join("Nochi.exe"))
                                        .current_dir(&dir)
                                        .spawn();
                                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                                }

                                let close_btn = egui::Button::new(
                                    egui::RichText::new("Close")
                                        .size(13.5)
                                        .color(TEXT_PRIMARY),
                                )
                                .fill(BG_CARD)
                                .stroke(egui::Stroke::new(1.0, BORDER_SUBTLE))
                                .rounding(8.0)
                                .min_size(egui::vec2(90.0, 38.0));
                                if ui.add(close_btn).clicked() {
                                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                                }
                            }
                        }
                    });
                });
            });
    }
}

fn create_shortcut(lnk: &Path, target: &Path, work_dir: &Path) -> std::io::Result<()> {
    let ps = format!(
        "$s=(New-Object -COM WScript.Shell).CreateShortcut('{}');$s.TargetPath='{}';$s.WorkingDirectory='{}';$s.Save()",
        lnk.to_string_lossy().replace('\'', "''"),
        target.to_string_lossy().replace('\'', "''"),
        work_dir.to_string_lossy().replace('\'', "''"),
    );
    let _ = Command::new("powershell")
        .args(["-NoProfile", "-WindowStyle", "Hidden", "-Command", &ps])
        .creation_flags(CREATE_NO_WINDOW)
        .output()?;
    Ok(())
}

fn window_control_button(ui: &mut egui::Ui, is_close: bool) -> egui::Response {
    let size = egui::vec2(38.0, 28.0);
    let (rect, resp) = ui.allocate_exact_size(size, egui::Sense::click());
    if ui.is_rect_visible(rect) {
        let hovered = resp.hovered();
        let active = resp.is_pointer_button_down_on();
        let bg = match (is_close, active, hovered) {
            (true, true, _) => egui::Color32::from_rgb(185, 28, 28),
            (true, false, true) => egui::Color32::from_rgb(220, 38, 38),
            (false, true, _) => egui::Color32::from_rgb(55, 62, 82),
            (false, false, true) => egui::Color32::from_rgb(40, 45, 60),
            _ => egui::Color32::TRANSPARENT,
        };
        if bg != egui::Color32::TRANSPARENT {
            ui.painter().rect_filled(rect, 6.0, bg);
        }
        let icon_col = if is_close && hovered {
            egui::Color32::WHITE
        } else if is_close || hovered {
            TEXT_PRIMARY
        } else {
            TEXT_MUTED
        };
        let stroke = egui::Stroke::new(1.4, icon_col);
        let c = rect.center();
        if is_close {
            let d = 4.5;
            ui.painter().line_segment(
                [egui::pos2(c.x - d, c.y - d), egui::pos2(c.x + d, c.y + d)],
                stroke,
            );
            ui.painter().line_segment(
                [egui::pos2(c.x + d, c.y - d), egui::pos2(c.x - d, c.y + d)],
                stroke,
            );
        } else {
            ui.painter().line_segment(
                [egui::pos2(c.x - 5.0, c.y + 0.5), egui::pos2(c.x + 5.0, c.y + 0.5)],
                stroke,
            );
        }
    }
    resp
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
    style.spacing.item_spacing = egui::vec2(8.0, 8.0);
    ctx.set_style(style);
}

fn main() -> eframe::Result<()> {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([560.0, 410.0])
            .with_resizable(false)
            .with_decorations(false)
            .with_title("Mochi Setup"),
        ..Default::default()
    };
    eframe::run_native(
        "Mochi Setup",
        options,
        Box::new(|cc| Ok(Box::new(InstallerApp::new(cc)))),
    )
}
