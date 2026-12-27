//! A small file dialog (no native dialog crate: fewer dependencies, the same look everywhere).

use std::path::{Path, PathBuf};

use crate::bg::Bg;
use crate::theme;

#[derive(Clone, Debug)]
pub struct Entry {
    pub name: String,
    pub is_dir: bool,
    pub size: u64,
}

#[derive(PartialEq, Eq, Clone, Copy)]
pub enum Mode {
    Open,
    SaveAs,
    /// Choose a folder: the one shown.
    Folder,
}

pub enum Done {
    Open(Vec<PathBuf>),
    Save(PathBuf),
    Folder(PathBuf),
}

pub struct Picker {
    pub mode: Mode,
    pub dir: PathBuf,
    pub entries: Vec<Entry>,
    pub listing: Option<Bg<Result<Vec<Entry>, String>>>,
    pub error: Option<String>,
    pub name: String,
    pub path_text: String,
    pub filter: String,
    pub show_hidden: bool,
    pub selected: Option<String>,
    pub confirm_overwrite: bool,
    pub focus_name: bool,
}

pub fn list(dir: &Path) -> Result<Vec<Entry>, String> {
    let rd = std::fs::read_dir(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let mut v: Vec<Entry> = rd
        .flatten()
        .map(|e| {
            let meta = e.metadata().ok();
            // a symlink to a folder is a folder
            let is_dir = e.path().is_dir();
            Entry {
                name: e.file_name().to_string_lossy().into_owned(),
                is_dir,
                size: meta.map(|m| m.len()).unwrap_or(0),
            }
        })
        .collect();
    v.sort_by(|a, b| b.is_dir.cmp(&a.is_dir).then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase())));
    Ok(v)
}

impl Picker {
    pub fn new(ctx: &egui::Context, mode: Mode, dir: PathBuf, name: String) -> Picker {
        let mut p = Picker {
            mode,
            dir: dir.clone(),
            entries: vec![],
            listing: None,
            error: None,
            name,
            path_text: dir.display().to_string(),
            filter: String::new(),
            show_hidden: false,
            selected: None,
            confirm_overwrite: false,
            focus_name: true,
        };
        p.go(ctx, dir);
        p
    }

    pub fn go(&mut self, ctx: &egui::Context, dir: PathBuf) {
        self.path_text = dir.display().to_string();
        self.dir = dir.clone();
        self.selected = None;
        self.error = None;
        self.entries.clear();
        self.listing = Some(Bg::spawn(ctx, "list", move |_| list(&dir)));
    }

    pub fn poll(&mut self) {
        if let Some(j) = self.listing.as_mut() {
            if let Some(r) = j.poll() {
                self.listing = None;
                match r {
                    Ok(v) => self.entries = v,
                    Err(e) => self.error = Some(e),
                }
            }
        }
    }

    /// Draw; `Some` when the user chose.
    pub fn ui(&mut self, ui: &mut egui::Ui, dark: bool) -> Option<Option<Done>> {
        let p = if dark { &theme::DARK } else { &theme::LIGHT };
        self.poll();
        let mut result: Option<Option<Done>> = None;
        let mut go: Option<PathBuf> = None;
        ui.horizontal(|ui| {
            if ui.button(t!("picker.up")).clicked() {
                if let Some(parent) = self.dir.parent() {
                    go = Some(parent.to_path_buf());
                }
            }
            if ui.button(t!("picker.home")).clicked() {
                go = std::env::var_os("HOME").map(PathBuf::from);
            }
            let r = ui.add(
                egui::TextEdit::singleline(&mut self.path_text)
                    .desired_width(f32::INFINITY)
                    .font(egui::TextStyle::Monospace),
            );
            if r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                let q = PathBuf::from(self.path_text.trim());
                if q.is_dir() {
                    go = Some(q);
                } else if q.is_file() && self.mode == Mode::Open {
                    result = Some(Some(Done::Open(vec![q])));
                }
            }
        });
        ui.horizontal(|ui| {
            ui.label(egui::RichText::new(t!("picker.filter")).color(p.muted));
            ui.add(egui::TextEdit::singleline(&mut self.filter).desired_width(180.0));
            ui.checkbox(&mut self.show_hidden, t!("picker.hidden_files"));
        });
        if let Some(e) = &self.error {
            ui.colored_label(p.bad, e);
        }
        let filter = self.filter.to_lowercase();
        let mut chosen_file: Option<String> = None;
        egui::Frame::new().fill(p.paper3).corner_radius(egui::CornerRadius::same(6)).inner_margin(4).show(ui, |ui| {
            egui::ScrollArea::vertical().max_height(300.0).min_scrolled_height(300.0).auto_shrink([false, false]).show(
                ui,
                |ui| {
                    if self.listing.is_some() {
                        ui.label(egui::RichText::new(t!("picker.reading")).color(p.muted));
                    }
                    for e in self.entries.iter().filter(|e| {
                        (self.show_hidden || !e.name.starts_with('.'))
                            && (filter.is_empty() || e.is_dir || e.name.to_lowercase().contains(&filter))
                    }) {
                        let sel = self.selected.as_deref() == Some(e.name.as_str());
                        let label = if e.is_dir { format!("{}/", e.name) } else { e.name.clone() };
                        let size = if e.is_dir { String::new() } else { human(e.size) };
                        let (rect, r) =
                            ui.allocate_exact_size(egui::vec2(ui.available_width(), 24.0), egui::Sense::click());
                        if sel {
                            ui.painter().rect_filled(rect, 4.0, p.accent_soft);
                        } else if r.hovered() {
                            ui.painter().rect_filled(rect, 4.0, p.paper2);
                        }
                        let col = if e.is_dir { p.cool } else { p.ink };
                        ui.painter().text(
                            rect.left_center() + egui::vec2(8.0, 0.0),
                            egui::Align2::LEFT_CENTER,
                            label,
                            egui::FontId::proportional(14.0),
                            col,
                        );
                        ui.painter().text(
                            rect.right_center() - egui::vec2(8.0, 0.0),
                            egui::Align2::RIGHT_CENTER,
                            size,
                            egui::FontId::proportional(12.0),
                            p.muted,
                        );
                        if r.clicked() {
                            self.selected = Some(e.name.clone());
                            self.confirm_overwrite = false;
                            if !e.is_dir {
                                self.name = e.name.clone();
                            }
                        }
                        if r.double_clicked() {
                            if e.is_dir {
                                go = Some(self.dir.join(&e.name));
                            } else {
                                chosen_file = Some(e.name.clone());
                            }
                        }
                    }
                },
            );
        });
        if self.mode == Mode::SaveAs {
            ui.horizontal(|ui| {
                ui.label(egui::RichText::new(t!("picker.name")).color(p.muted));
                let r = ui.add(egui::TextEdit::singleline(&mut self.name).desired_width(f32::INFINITY));
                if self.focus_name {
                    r.request_focus();
                    self.focus_name = false;
                }
                if r.changed() {
                    self.confirm_overwrite = false;
                }
                if r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                    chosen_file = Some(self.name.clone());
                }
            });
        }
        ui.horizontal(|ui| {
            let label = match self.mode {
                Mode::Open => t!("picker.open"),
                Mode::Folder => t!("picker.use_folder"),
                Mode::SaveAs if self.confirm_overwrite => t!("picker.overwrite"),
                Mode::SaveAs => t!("picker.save"),
            };
            let can = match self.mode {
                Mode::Open => {
                    self.selected.as_ref().is_some_and(|n| self.entries.iter().any(|e| &e.name == n && !e.is_dir))
                }
                Mode::SaveAs => !self.name.trim().is_empty(),
                Mode::Folder => true,
            };
            if ui
                .add_enabled(
                    can,
                    egui::Button::new(label).fill(p.accent).stroke(egui::Stroke::NONE).min_size(egui::vec2(96.0, 32.0)),
                )
                .clicked()
            {
                if self.mode == Mode::Folder {
                    result = Some(Some(Done::Folder(self.dir.clone())));
                } else {
                    chosen_file = Some(match self.mode {
                        Mode::Open => self.selected.clone().unwrap_or_default(),
                        _ => self.name.clone(),
                    });
                }
            }
            if ui.button(t!("button.cancel")).clicked() {
                result = Some(None);
            }
            if self.confirm_overwrite {
                ui.colored_label(p.bad, t!("picker.exists"));
            }
        });
        if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
            result = Some(None);
        }
        if let Some(name) = chosen_file {
            let path = self.dir.join(&name);
            // (from the listing the worker made: no file-system call on the window's thread)
            let known = self.entries.iter().find(|e| e.name == name);
            let (is_dir, exists) = (known.is_some_and(|e| e.is_dir), known.is_some());
            match self.mode {
                Mode::Open => {
                    if is_dir {
                        go = Some(path);
                    } else {
                        result = Some(Some(Done::Open(vec![path])));
                    }
                }
                Mode::Folder => go = Some(path),
                Mode::SaveAs => {
                    if is_dir {
                        go = Some(path);
                    } else if exists && !self.confirm_overwrite {
                        self.confirm_overwrite = true;
                    } else {
                        result = Some(Some(Done::Save(path)));
                    }
                }
            }
        }
        if let Some(d) = go {
            self.go(ui.ctx(), d);
        }
        result
    }
}

pub fn human(n: u64) -> String {
    const U: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    let (mut v, mut i) = (n as f64, 0);
    while v >= 1000.0 && i < 4 {
        v /= 1000.0;
        i += 1;
    }
    if i == 0 { format!("{n} B") } else { format!("{v:.1} {}", U[i]) }
}
