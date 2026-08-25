//! Cross-platform egui GUI for Famicom Dumper.

use eframe::egui;
use famicom_dumper::detect::Detection;
use famicom_dumper::dumper::{connect_with_log, Dumper};
use famicom_dumper::ops;
use famicom_dumper::preview::{self, ContactReport, RgbaImage};
use famicom_dumper::serial;
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, Sender, TryRecvError};
use std::thread;

fn main() -> eframe::Result<()> {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([900.0, 640.0])
            .with_min_inner_size([720.0, 480.0])
            .with_title("Famicom Dumper"),
        ..Default::default()
    };
    eframe::run_native(
        "Famicom Dumper",
        options,
        Box::new(|cc| Ok(Box::new(DumperApp::new(cc)))),
    )
}

enum WorkerCmd {
    Connect { port: Option<String> },
    Disconnect,
    Reset,
    Detect,
    CheckContacts,
    /// Detect first; UI will open save dialog, then DumpWithDetection.
    DumpAutoPrepare,
    DumpWithDetection { file: PathBuf },
    RefreshPorts,
}

enum WorkerEvent {
    Log(String),
    Ports(Vec<String>),
    Connected {
        port_label: String,
        hw: String,
        fw: String,
        protocol: u8,
    },
    Disconnected,
    DetectionInfo {
        summary: String,
        game_label: String,
        suggested_filename: String,
    },
    /// Open native save dialog with this default name, then dump.
    AskSavePath {
        suggested_filename: String,
    },
    Contact(ContactReport),
    Idle,
    Error(String),
}

struct WorkerHandle {
    cmd_tx: Sender<WorkerCmd>,
    event_rx: Receiver<WorkerEvent>,
}

impl WorkerHandle {
    fn spawn() -> Self {
        let (cmd_tx, cmd_rx) = mpsc::channel::<WorkerCmd>();
        let (event_tx, event_rx) = mpsc::channel::<WorkerEvent>();
        thread::spawn(move || worker_loop(cmd_rx, event_tx));
        Self { cmd_tx, event_rx }
    }

    fn send(&self, cmd: WorkerCmd) {
        let _ = self.cmd_tx.send(cmd);
    }
}

fn worker_loop(cmd_rx: Receiver<WorkerCmd>, event_tx: Sender<WorkerEvent>) {
    let mut dumper: Option<Dumper> = None;
    let mut pending_det: Option<Detection> = None;
    let log_tx = event_tx.clone();
    let mut push_log = move |msg: String| {
        let _ = log_tx.send(WorkerEvent::Log(msg));
    };

    while let Ok(cmd) = cmd_rx.recv() {
        match cmd {
            WorkerCmd::RefreshPorts => {
                let ports = serial::list_candidate_ports();
                let _ = event_tx.send(WorkerEvent::Ports(ports));
            }
            WorkerCmd::Connect { port } => {
                dumper = None;
                pending_det = None;
                let port_ref = port.as_deref();
                match connect_with_log(port_ref, &mut push_log) {
                    Ok(d) => {
                        let hw = d
                            .hardware_version
                            .as_ref()
                            .map(|v| v.to_string())
                            .unwrap_or_else(|| "?".into());
                        let fw = d
                            .firmware_version
                            .as_ref()
                            .map(|v| v.to_string())
                            .unwrap_or_else(|| "?".into());
                        let protocol = d.protocol_version;
                        let port_label = port.unwrap_or_else(|| "auto".into());
                        dumper = Some(d);
                        let _ = event_tx.send(WorkerEvent::Connected {
                            port_label,
                            hw,
                            fw,
                            protocol,
                        });
                    }
                    Err(err) => {
                        let _ = event_tx.send(WorkerEvent::Error(format!("{err:#}")));
                        let _ = event_tx.send(WorkerEvent::Disconnected);
                    }
                }
                let _ = event_tx.send(WorkerEvent::Idle);
            }
            WorkerCmd::Disconnect => {
                dumper = None;
                pending_det = None;
                push_log("Disconnected".into());
                let _ = event_tx.send(WorkerEvent::Disconnected);
                let _ = event_tx.send(WorkerEvent::Idle);
            }
            WorkerCmd::Reset => {
                if let Some(d) = dumper.as_mut() {
                    if let Err(err) = ops::reset(d, &mut push_log) {
                        let _ = event_tx.send(WorkerEvent::Error(format!("{err:#}")));
                    }
                } else {
                    let _ = event_tx.send(WorkerEvent::Error("Not connected".into()));
                }
                let _ = event_tx.send(WorkerEvent::Idle);
            }
            WorkerCmd::Detect => {
                if let Some(d) = dumper.as_mut() {
                    match ops::detect_cart(d, &mut push_log) {
                        Ok(det) => {
                            pending_det = Some(det.clone());
                            let _ = event_tx.send(WorkerEvent::DetectionInfo {
                                summary: ops::detection_lines(&det).join("\n"),
                                game_label: ops::game_label(&det),
                                suggested_filename: ops::suggested_filename(&det),
                            });
                        }
                        Err(err) => {
                            let _ = event_tx.send(WorkerEvent::Error(format!("{err:#}")));
                        }
                    }
                } else {
                    let _ = event_tx.send(WorkerEvent::Error("Not connected".into()));
                }
                let _ = event_tx.send(WorkerEvent::Idle);
            }
            WorkerCmd::CheckContacts => {
                if let Some(d) = dumper.as_mut() {
                    push_log("Checking cartridge contacts / CHR preview...".into());
                    match preview::check_contacts(d) {
                        Ok(report) => {
                            for line in report.summary_lines() {
                                push_log(line);
                            }
                            let _ = event_tx.send(WorkerEvent::Contact(report));
                        }
                        Err(err) => {
                            let _ = event_tx.send(WorkerEvent::Error(format!("{err:#}")));
                        }
                    }
                } else {
                    let _ = event_tx.send(WorkerEvent::Error("Not connected".into()));
                }
                let _ = event_tx.send(WorkerEvent::Idle);
            }
            WorkerCmd::DumpAutoPrepare => {
                if let Some(d) = dumper.as_mut() {
                    match ops::detect_cart(d, &mut push_log) {
                        Ok(det) => {
                            let suggested = ops::suggested_filename(&det);
                            let game_label = ops::game_label(&det);
                            push_log(format!("Detected: {game_label}"));
                            push_log(format!("Suggested file: {suggested}"));
                            let _ = event_tx.send(WorkerEvent::DetectionInfo {
                                summary: ops::detection_lines(&det).join("\n"),
                                game_label,
                                suggested_filename: suggested.clone(),
                            });
                            pending_det = Some(det);
                            let _ = event_tx.send(WorkerEvent::AskSavePath {
                                suggested_filename: suggested,
                            });
                        }
                        Err(err) => {
                            let _ = event_tx.send(WorkerEvent::Error(format!("{err:#}")));
                        }
                    }
                } else {
                    let _ = event_tx.send(WorkerEvent::Error("Not connected".into()));
                }
                let _ = event_tx.send(WorkerEvent::Idle);
            }
            WorkerCmd::DumpWithDetection { file } => {
                if let Some(d) = dumper.as_mut() {
                    if let Some(det) = pending_det.clone() {
                        match ops::dump_from_detection(d, &det, &file, &mut push_log) {
                            Ok(()) => {
                                push_log(format!("Dump finished: {}", file.display()));
                                match preview::check_nes_file(&file) {
                                    Ok(report) => {
                                        for line in report.summary_lines() {
                                            push_log(line);
                                        }
                                        let _ = event_tx.send(WorkerEvent::Contact(report));
                                    }
                                    Err(err) => {
                                        push_log(format!("Post-dump check failed: {err:#}"))
                                    }
                                }
                            }
                            Err(err) => {
                                let _ = event_tx.send(WorkerEvent::Error(format!("{err:#}")));
                            }
                        }
                    } else {
                        // Fallback: full dump-auto if prepare was skipped.
                        match ops::dump_auto(d, &file, &mut push_log) {
                            Ok(det) => {
                                pending_det = Some(det.clone());
                                let _ = event_tx.send(WorkerEvent::DetectionInfo {
                                    summary: ops::detection_lines(&det).join("\n"),
                                    game_label: ops::game_label(&det),
                                    suggested_filename: ops::suggested_filename(&det),
                                });
                                push_log(format!("Dump finished: {}", file.display()));
                                if let Ok(report) = preview::check_nes_file(&file) {
                                    let _ = event_tx.send(WorkerEvent::Contact(report));
                                }
                            }
                            Err(err) => {
                                let _ = event_tx.send(WorkerEvent::Error(format!("{err:#}")));
                            }
                        }
                    }
                } else {
                    let _ = event_tx.send(WorkerEvent::Error("Not connected".into()));
                }
                let _ = event_tx.send(WorkerEvent::Idle);
            }
        }
    }
}

struct DumperApp {
    worker: WorkerHandle,
    ports: Vec<String>,
    selected_port: String,
    use_auto_port: bool,
    connected: bool,
    busy: bool,
    status: String,
    game_title: String,
    detection: String,
    log: String,
    quality_items: Vec<(bool, String)>,
    quality_ok: Option<bool>,
    pending_chr: Option<RgbaImage>,
    chr_texture: Option<egui::TextureHandle>,
    /// When set, open save dialog once on the UI thread.
    pending_save_dialog: Option<String>,
}

impl DumperApp {
    fn new(_cc: &eframe::CreationContext<'_>) -> Self {
        let worker = WorkerHandle::spawn();
        worker.send(WorkerCmd::RefreshPorts);
        Self {
            worker,
            ports: Vec::new(),
            selected_port: String::new(),
            use_auto_port: true,
            connected: false,
            busy: false,
            status: "Disconnected".into(),
            game_title: String::new(),
            detection: String::new(),
            log: String::new(),
            quality_items: Vec::new(),
            quality_ok: None,
            pending_chr: None,
            chr_texture: None,
            pending_save_dialog: None,
        }
    }

    fn append_log(&mut self, line: impl AsRef<str>) {
        if !self.log.is_empty() {
            self.log.push('\n');
        }
        self.log.push_str(line.as_ref());
    }

    fn apply_contact_report(&mut self, report: ContactReport) {
        self.quality_ok = Some(report.ok);
        self.quality_items = report
            .items
            .into_iter()
            .map(|i| (i.ok, i.label))
            .collect();
        self.pending_chr = report.chr_preview;
        if self.pending_chr.is_none() {
            self.chr_texture = None;
        }
    }

    fn poll_events(&mut self) {
        loop {
            match self.worker.event_rx.try_recv() {
                Ok(ev) => match ev {
                    WorkerEvent::Log(msg) => self.append_log(msg),
                    WorkerEvent::Ports(ports) => {
                        if self.selected_port.is_empty() {
                            if let Some(first) = ports.first() {
                                self.selected_port = first.clone();
                            }
                        }
                        self.ports = ports;
                    }
                    WorkerEvent::Connected {
                        port_label,
                        hw,
                        fw,
                        protocol,
                    } => {
                        self.connected = true;
                        self.status = format!(
                            "Connected · {port_label} · HW {hw} · FW {fw} · proto v{protocol}"
                        );
                    }
                    WorkerEvent::Disconnected => {
                        self.connected = false;
                        self.status = "Disconnected".into();
                        self.game_title.clear();
                    }
                    WorkerEvent::DetectionInfo {
                        summary,
                        game_label,
                        suggested_filename,
                    } => {
                        self.detection = summary;
                        self.game_title = game_label;
                        self.append_log(format!("Save name hint: {suggested_filename}"));
                    }
                    WorkerEvent::AskSavePath {
                        suggested_filename,
                    } => {
                        self.pending_save_dialog = Some(suggested_filename);
                    }
                    WorkerEvent::Contact(report) => self.apply_contact_report(report),
                    WorkerEvent::Idle => self.busy = false,
                    WorkerEvent::Error(err) => {
                        self.append_log(format!("ERROR: {err}"));
                        self.status = format!("Error: {err}");
                    }
                },
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    self.append_log("Worker thread died");
                    self.busy = false;
                    break;
                }
            }
        }
    }

    fn handle_pending_save_dialog(&mut self) {
        let Some(suggested) = self.pending_save_dialog.take() else {
            return;
        };
        if let Some(path) = rfd::FileDialog::new()
            .add_filter("NES ROM", &["nes"])
            .set_file_name(&suggested)
            .save_file()
        {
            self.start_job(WorkerCmd::DumpWithDetection { file: path });
        } else {
            self.append_log("Dump cancelled (no file chosen)");
        }
    }

    fn start_job(&mut self, cmd: WorkerCmd) {
        if self.busy {
            return;
        }
        self.busy = true;
        self.worker.send(cmd);
    }

    fn ensure_chr_texture(&mut self, ctx: &egui::Context) {
        if let Some(img) = self.pending_chr.take() {
            let color = egui::ColorImage::from_rgba_unmultiplied(
                [img.width as usize, img.height as usize],
                &img.pixels,
            );
            match &mut self.chr_texture {
                Some(tex) => {
                    tex.set(color, egui::TextureOptions::NEAREST);
                }
                None => {
                    self.chr_texture = Some(ctx.load_texture(
                        "chr_preview",
                        color,
                        egui::TextureOptions::NEAREST,
                    ));
                }
            }
        }
    }
}

impl eframe::App for DumperApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.poll_events();
        self.handle_pending_save_dialog();
        self.ensure_chr_texture(ctx);
        if self.busy {
            ctx.request_repaint();
        }

        egui::TopBottomPanel::top("top").show(ctx, |ui| {
            ui.horizontal(|ui| {
                ui.heading("Famicom Dumper");
                ui.label(egui::RichText::new("egui").weak().small());
            });
            ui.label(&self.status);
            if !self.game_title.is_empty() {
                ui.label(
                    egui::RichText::new(format!("Game: {}", self.game_title))
                        .strong()
                        .size(16.0),
                );
            }
        });

        egui::SidePanel::left("controls")
            .resizable(true)
            .default_width(220.0)
            .show(ctx, |ui| {
                ui.heading("Connection");
                ui.checkbox(&mut self.use_auto_port, "Auto port");
                ui.add_enabled_ui(!self.use_auto_port, |ui| {
                    egui::ComboBox::from_id_salt("port")
                        .selected_text(if self.selected_port.is_empty() {
                            "(none)"
                        } else {
                            &self.selected_port
                        })
                        .show_ui(ui, |ui| {
                            for p in &self.ports {
                                ui.selectable_value(&mut self.selected_port, p.clone(), p);
                            }
                        });
                });
                ui.horizontal(|ui| {
                    if ui
                        .add_enabled(!self.busy, egui::Button::new("Refresh ports"))
                        .clicked()
                    {
                        self.worker.send(WorkerCmd::RefreshPorts);
                    }
                    if self.connected {
                        if ui
                            .add_enabled(!self.busy, egui::Button::new("Disconnect"))
                            .clicked()
                        {
                            self.start_job(WorkerCmd::Disconnect);
                        }
                    } else if ui
                        .add_enabled(!self.busy, egui::Button::new("Connect"))
                        .clicked()
                    {
                        let port = if self.use_auto_port {
                            None
                        } else if self.selected_port.is_empty() {
                            None
                        } else {
                            Some(self.selected_port.clone())
                        };
                        self.start_job(WorkerCmd::Connect { port });
                    }
                });

                ui.separator();
                ui.heading("Cartridge");
                ui.add_enabled_ui(self.connected && !self.busy, |ui| {
                    if ui.button("Reset").clicked() {
                        self.start_job(WorkerCmd::Reset);
                    }
                    if ui.button("Check contacts").clicked() {
                        self.start_job(WorkerCmd::CheckContacts);
                    }
                    if ui.button("Detect").clicked() {
                        self.start_job(WorkerCmd::Detect);
                    }
                    if ui
                        .button(egui::RichText::new("Dump Auto").strong())
                        .clicked()
                    {
                        self.start_job(WorkerCmd::DumpAutoPrepare);
                    }
                });

                if self.busy {
                    ui.separator();
                    ui.horizontal(|ui| {
                        ui.spinner();
                        ui.label("Working…");
                    });
                }
            });

        egui::SidePanel::right("preview")
            .resizable(true)
            .default_width(300.0)
            .show(ctx, |ui| {
                ui.heading("CHR preview");
                ui.label(
                    egui::RichText::new("Pattern table (like a FlashGBX logo check)")
                        .weak()
                        .small(),
                );
                if let Some(tex) = &self.chr_texture {
                    let max_w = ui.available_width().min(256.0);
                    let size =
                        egui::vec2(max_w, max_w * (tex.size()[1] as f32 / tex.size()[0] as f32));
                    ui.add(egui::Image::new(tex).fit_to_exact_size(size));
                } else {
                    ui.label(
                        egui::RichText::new(
                            "Run Check contacts or Dump Auto.\nReadable tiles ⇒ good contacts.\nNoise / stripes / mirrors ⇒ reseat.",
                        )
                        .weak(),
                    );
                }

                ui.separator();
                ui.heading("Quality");
                match self.quality_ok {
                    Some(true) => {
                        ui.colored_label(egui::Color32::from_rgb(40, 160, 70), "Looks OK");
                    }
                    Some(false) => {
                        ui.colored_label(
                            egui::Color32::from_rgb(200, 60, 60),
                            "Problems — gray screen likely",
                        );
                    }
                    None => {
                        ui.label(egui::RichText::new("No check yet").weak());
                    }
                }
                egui::ScrollArea::vertical().show(ui, |ui| {
                    for (ok, label) in &self.quality_items {
                        let (mark, color) = if *ok {
                            ("✓", egui::Color32::from_rgb(40, 140, 60))
                        } else {
                            ("✗", egui::Color32::from_rgb(190, 50, 50))
                        };
                        ui.horizontal(|ui| {
                            ui.colored_label(color, mark);
                            ui.label(label);
                        });
                    }
                });
            });

        egui::CentralPanel::default().show(ctx, |ui| {
            ui.heading("Detection");
            egui::ScrollArea::vertical()
                .id_salt("detection")
                .max_height(140.0)
                .show(ui, |ui| {
                    if self.detection.is_empty() {
                        ui.label(egui::RichText::new("Run Detect or Dump Auto.").weak());
                    } else {
                        ui.monospace(&self.detection);
                    }
                });

            ui.separator();
            ui.horizontal(|ui| {
                ui.heading("Log");
                if ui.button("Clear").clicked() {
                    self.log.clear();
                }
            });
            egui::ScrollArea::vertical()
                .id_salt("log")
                .stick_to_bottom(true)
                .show(ui, |ui| {
                    ui.monospace(&self.log);
                });
        });
    }
}
