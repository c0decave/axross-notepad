//! Everything around the text: menus, the tab strip, the find bar, the status bar, dialogs.

use axross_notepad_core::encoding::{Encoding, LineEnding};
use axross_notepad_core::lang::Lang;
use axross_notepad_core::session::Theme;
use egui::{Align, Align2, Color32, CornerRadius, FontId, Layout, Margin, RichText, Sense, Stroke, Ui, vec2};

use axross_notepad_core::macros::Repeat;

use crate::app::{App, Modal};
use crate::picker::{Mode, Picker};
use crate::tab::Body;
use crate::theme;

fn pal(dark: bool) -> &'static theme::Palette {
    if dark { &theme::DARK } else { &theme::LIGHT }
}

pub fn menu_bar(app: &mut App, ui: &mut Ui) {
    let p = pal(app.dark());
    egui::Panel::top("menubar")
        .show_separator_line(false)
        .frame(egui::Frame::new().fill(p.paper2).inner_margin(Margin::symmetric(10, 2)))
        .show(ui, |ui| {
            egui::MenuBar::new().ui(ui, |ui| {
                ui.spacing_mut().button_padding = vec2(10.0, 4.0);
                ui.menu_button("File", |ui| {
                    if ui.button("New          Ctrl+N").clicked() {
                        app.new_tab();
                        ui.close();
                    }
                    if ui.button("Open...      Ctrl+O").clicked() {
                        let dir = std::env::current_dir().unwrap_or_else(|_| "/".into());
                        app.picker = Some(Picker::new(&app.ctx, Mode::Open, dir, String::new()));
                        ui.close();
                    }
                    ui.separator();
                    if ui.button("Save         Ctrl+S").clicked() {
                        let i = app.active;
                        app.save(i, None);
                        ui.close();
                    }
                    if ui.button("Save as...   Ctrl+Shift+S").clicked() {
                        let dir = app
                            .tab()
                            .and_then(|t| t.path.as_deref().and_then(|p| p.parent()).map(|p| p.to_path_buf()))
                            .unwrap_or_else(|| std::env::current_dir().unwrap_or_default());
                        let name = app.tab().map(|t| t.title.clone()).unwrap_or_default();
                        app.picker = Some(Picker::new(&app.ctx, Mode::SaveAs, dir, name));
                        ui.close();
                    }
                    if ui
                        .add_enabled(app.tab().is_some_and(|t| t.path.is_some()), egui::Button::new("Reload from disk"))
                        .clicked()
                    {
                        let i = app.active;
                        app.reload(i, None);
                        ui.close();
                    }
                    ui.separator();
                    if ui.button("Close tab    Ctrl+W").clicked() {
                        let i = app.active;
                        app.close_tab(i, false);
                        ui.close();
                    }
                    if ui.button("Quit").clicked() {
                        app.quit = true;
                        ui.close();
                    }
                });
                ui.menu_button("Edit", |ui| {
                    let (can_undo, can_redo) = match app.tab().map(|t| &t.body) {
                        Some(Body::Text(t)) => (t.doc.can_undo(), t.doc.can_redo()),
                        _ => (false, false),
                    };
                    if ui.add_enabled(can_undo, egui::Button::new("Undo   Ctrl+Z")).clicked() {
                        if let Some(t) = app.text() {
                            t.doc.undo_sliced(std::time::Duration::from_millis(8));
                            t.after_edit();
                        }
                        ui.close();
                    }
                    if ui.add_enabled(can_redo, egui::Button::new("Redo   Ctrl+Y")).clicked() {
                        if let Some(t) = app.text() {
                            t.doc.redo_sliced(std::time::Duration::from_millis(8));
                            t.after_edit();
                        }
                        ui.close();
                    }
                    ui.separator();
                    let (can_cut, can_copy) = match app.tab().map(|t| &t.body) {
                        Some(Body::Text(t)) => (!t.read_only, true),
                        _ => (false, false),
                    };
                    if ui.add_enabled(can_cut, egui::Button::new("Cut               Ctrl+X")).clicked() {
                        clip_request(app, ui, egui::ViewportCommand::RequestCut);
                    }
                    if ui.add_enabled(can_copy, egui::Button::new("Copy              Ctrl+C")).clicked() {
                        clip_request(app, ui, egui::ViewportCommand::RequestCopy);
                    }
                    if ui.add_enabled(can_cut, egui::Button::new("Paste             Ctrl+V")).clicked() {
                        clip_request(app, ui, egui::ViewportCommand::RequestPaste);
                    }
                    ui.separator();
                    if ui.button("Select all          Ctrl+A").clicked() {
                        if let Some(t) = app.text() {
                            t.doc.select_all();
                        }
                        ui.close();
                    }
                    if ui.button("Duplicate line      Ctrl+Shift+D").clicked() {
                        if let Some(t) = app.text() {
                            t.doc.duplicate_line();
                            t.after_edit();
                        }
                        ui.close();
                    }
                    if ui.button("Delete line         Ctrl+Shift+K").clicked() {
                        if let Some(t) = app.text() {
                            t.doc.delete_line();
                            t.after_edit();
                        }
                        ui.close();
                    }
                    if ui.button("Move line up        Alt+Up").clicked() {
                        if let Some(t) = app.text() {
                            t.doc.move_lines(-1);
                            t.after_edit();
                        }
                        ui.close();
                    }
                    if ui.button("Move line down      Alt+Down").clicked() {
                        if let Some(t) = app.text() {
                            t.doc.move_lines(1);
                            t.after_edit();
                        }
                        ui.close();
                    }
                    if ui.button("Toggle comment      Ctrl+/").clicked() {
                        if let Some(t) = app.text() {
                            if let Some(c) = t.lang().and_then(|l| l.line_comment()) {
                                t.doc.toggle_comment(c);
                                t.after_edit();
                            }
                        }
                        ui.close();
                    }
                    ui.separator();
                    if ui.button("Add next occurrence        Ctrl+D").clicked() {
                        app.add_next_occurrence();
                        ui.close();
                    }
                    if ui.button("Select all occurrences     Ctrl+Shift+L").clicked() {
                        app.select_all_occurrences();
                        ui.close();
                    }
                    if ui.button("Column selection           Alt+Shift+drag, middle drag, Alt+Shift+arrows").clicked() {
                        app.say("Hold Alt and drag, or Alt+Shift+arrow keys, to select a block");
                        ui.close();
                    }
                    if ui.button("Cursor above / below       Ctrl+Shift+Alt+Up / Down").clicked() {
                        if let Some(t) = app.text() {
                            t.doc.add_caret_vertical(1);
                        }
                        ui.close();
                    }
                });
                ui.menu_button("Search", |ui| {
                    if ui.button("Find...          Ctrl+F").clicked() {
                        app.open_find(false);
                        ui.close();
                    }
                    if ui.button("Replace...       Ctrl+H").clicked() {
                        app.open_find(true);
                        ui.close();
                    }
                    if ui.button("Find next        F3").clicked() {
                        app.find_step(true);
                        ui.close();
                    }
                    if ui.button("Find previous    Shift+F3").clicked() {
                        app.find_step(false);
                        ui.close();
                    }
                    ui.separator();
                    if ui.button("Find in files...      Ctrl+Shift+F").clicked() {
                        app.open_fif();
                        ui.close();
                    }
                    ui.separator();
                    if ui.button("Mark all matches      Ctrl+M").clicked() {
                        app.mark_all();
                        ui.close();
                    }
                    if ui.button("Clear marks           Ctrl+Shift+M").clicked() {
                        app.clear_marks();
                        ui.close();
                    }
                    ui.separator();
                    if ui.button("Toggle bookmark       Ctrl+F2").clicked() {
                        app.toggle_bookmark();
                        ui.close();
                    }
                    if ui.button("Next bookmark         F2").clicked() {
                        app.goto_bookmark(true);
                        ui.close();
                    }
                    if ui.button("Previous bookmark     Shift+F2").clicked() {
                        app.goto_bookmark(false);
                        ui.close();
                    }
                    if ui.button("Clear bookmarks       Ctrl+Shift+F2").clicked() {
                        app.clear_bookmarks_here();
                        ui.close();
                    }
                    if ui.button("List bookmarks").clicked() {
                        app.results.open = true;
                        app.results.tab = crate::results::ResTab::Bookmarks;
                        ui.close();
                    }
                    ui.separator();
                    if ui.button("Go to line...    Ctrl+G").clicked() {
                        app.modal = Some(Modal::Goto(String::new()));
                        ui.close();
                    }
                });
                ui.menu_button("View", |ui| {
                    ui.checkbox(&mut app.settings.line_numbers, "Line numbers");
                    ui.checkbox(&mut app.settings.show_whitespace, "Show whitespace");
                    ui.checkbox(&mut app.settings.wm_safe_keys, "Keep Alt+drag and Ctrl+Alt+arrows free");
                    ui.checkbox(&mut app.settings.highlight_current_line, "Highlight current line");
                    ui.checkbox(&mut app.settings.caret_blink, "Blinking cursor");
                    ui.checkbox(&mut app.settings.minimap, "Minimap");
                    ui.separator();
                    if ui.button("Fold all            Alt+0").clicked() {
                        app.fold_all(true);
                        ui.close();
                    }
                    if ui.button("Unfold all          Alt+Shift+0").clicked() {
                        app.fold_all(false);
                        ui.close();
                    }
                    if ui.button("Fold / unfold here").clicked() {
                        app.toggle_fold_here();
                        ui.close();
                    }
                    ui.separator();
                    let split_on = app.split.is_some();
                    if ui
                        .button(if split_on { "Close split         Ctrl+\\" } else { "Split right         Ctrl+\\" })
                        .clicked()
                    {
                        if split_on {
                            app.split = None;
                        } else {
                            app.split_same(true);
                        }
                        ui.close();
                    }
                    if ui.add_enabled(!split_on, egui::Button::new("Split down")).clicked() {
                        app.split_same(false);
                        ui.close();
                    }
                    ui.menu_button("Show another file beside", |ui| {
                        let others: Vec<(u64, String)> = app
                            .tabs
                            .iter()
                            .enumerate()
                            .filter(|(i, t)| *i != app.active && matches!(t.body, Body::Text(_)))
                            .map(|(_, t)| (t.id, t.title.clone()))
                            .collect();
                        if others.is_empty() {
                            ui.label("No other text tab is open");
                        }
                        for (id, title) in others {
                            if ui.button(title).clicked() {
                                app.split_with(id, true);
                                ui.close();
                            }
                        }
                    });
                    if let Some(sp) = app.split.as_mut() {
                        ui.checkbox(&mut sp.sync, "Synchronised scrolling");
                    }
                    ui.separator();
                    if ui.button("Larger text    Ctrl++").clicked() {
                        app.settings.font_size = (app.settings.font_size + 1.0).min(40.0);
                    }
                    if ui.button("Smaller text   Ctrl+-").clicked() {
                        app.settings.font_size = (app.settings.font_size - 1.0).max(8.0);
                    }
                    if ui.button("Reset size     Ctrl+0").clicked() {
                        app.settings.font_size = 14.0;
                    }
                });
                ui.menu_button("Macro", |ui| {
                    let rec = app.recorder.is_some();
                    if ui
                        .button(if rec {
                            "Stop recording        Ctrl+Shift+R"
                        } else {
                            "Start recording       Ctrl+Shift+R"
                        })
                        .clicked()
                    {
                        app.toggle_recording();
                        ui.close();
                    }
                    let have = app.last_macro.is_some();
                    if ui.add_enabled(have && !rec, egui::Button::new("Play back             Ctrl+Shift+P")).clicked() {
                        app.play_last_macro(Repeat::Times(1));
                        ui.close();
                    }
                    if ui.add_enabled(have && !rec, egui::Button::new("Run multiple times...")).clicked() {
                        app.modal = Some(Modal::MacroRepeat { times: "10".into(), to_end: false });
                        ui.close();
                    }
                    if ui.add_enabled(have && !rec, egui::Button::new("Run to the end of the file")).clicked() {
                        app.play_last_macro(Repeat::ToEnd);
                        ui.close();
                    }
                    if ui.add_enabled(have && !rec, egui::Button::new("Save the recorded macro...")).clicked() {
                        app.modal = Some(Modal::MacroName(String::new()));
                        ui.close();
                    }
                    if app.macro_run.is_some() && ui.button("Stop the running macro   Esc").clicked() {
                        app.cancel_macro();
                        ui.close();
                    }
                    ui.separator();
                    if app.macros.is_empty() {
                        ui.label(RichText::new("No saved macros").color(p.muted));
                    }
                    let mut run = None;
                    let mut delete = None;
                    for (i, m) in app.macros.iter().enumerate() {
                        ui.horizontal(|ui| {
                            if ui.button(format!("{}  ({} steps)", m.name, m.commands.len())).clicked() {
                                run = Some(i);
                            }
                            if ui.small_button("x").on_hover_text("Delete this macro").clicked() {
                                delete = Some(i);
                            }
                        });
                    }
                    if let Some(i) = run {
                        let c = app.macros[i].commands.clone();
                        app.last_macro = Some(c.clone());
                        app.play_macro(c, Repeat::Times(1));
                        ui.close();
                    }
                    if let Some(i) = delete {
                        app.delete_macro(i);
                    }
                });
                ui.menu_button("Compare", |ui| {
                    let text_tab = matches!(app.tab().map(|t| &t.body), Some(Body::Text(_)));
                    if ui
                        .add_enabled(
                            text_tab && app.tab().is_some_and(|t| t.path.is_some()),
                            egui::Button::new("With the file on disk"),
                        )
                        .clicked()
                    {
                        app.compare_with_disk();
                        ui.close();
                    }
                    ui.add_enabled_ui(text_tab, |ui| {
                        ui.menu_button("With another tab", |ui| {
                            let others: Vec<(usize, String)> = app
                                .tabs
                                .iter()
                                .enumerate()
                                .filter(|(i, t)| *i != app.active && matches!(t.body, Body::Text(_)))
                                .map(|(i, t)| (i, t.title.clone()))
                                .collect();
                            if others.is_empty() {
                                ui.label("No other text tab is open");
                            }
                            for (i, title) in others {
                                if ui.button(title).clicked() {
                                    app.compare_with_tab(i);
                                    ui.close();
                                }
                            }
                        });
                    });
                    if ui.add_enabled(text_tab, egui::Button::new("With a file...")).clicked() {
                        app.compare_pick_file();
                        ui.close();
                    }
                    ui.separator();
                    let diff = matches!(app.tab().map(|t| &t.body), Some(Body::Diff(_)));
                    if ui.add_enabled(diff, egui::Button::new("Next change        Alt+Down")).clicked() {
                        app.diff_step(true);
                        ui.close();
                    }
                    if ui.add_enabled(diff, egui::Button::new("Previous change    Alt+Up")).clicked() {
                        app.diff_step(false);
                        ui.close();
                    }
                });
                ui.menu_button("Help", |ui| {
                    if ui.button("Keyboard shortcuts   F1").clicked() {
                        app.modal = Some(Modal::Shortcuts);
                        ui.close();
                    }
                    ui.separator();
                    if ui.button("Preferences...").clicked() {
                        app.modal = Some(Modal::Prefs);
                        ui.close();
                    }
                    if ui.button("About").clicked() {
                        app.modal = Some(Modal::About);
                        ui.close();
                    }
                });
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    // dark / light switch
                    let dark = app.dark();
                    for (label, t) in [("Light", Theme::Light), ("Dark", Theme::Dark)] {
                        let on = (t == Theme::Dark) == dark;
                        let b = egui::Button::new(RichText::new(label).color(if on { p.accent_ink } else { p.muted }))
                            .fill(if on { p.accent } else { Color32::TRANSPARENT })
                            .stroke(Stroke::NONE)
                            .corner_radius(CornerRadius::same(theme::RADIUS_CONTROL))
                            .min_size(vec2(0.0, 24.0));
                        if ui.add(b).clicked() && !on {
                            app.set_theme(t);
                        }
                    }
                });
            });
        });
}

pub fn tab_strip(app: &mut App, ui: &mut Ui) {
    let dark = app.dark();
    let p = pal(dark);
    let mut activate = None;
    let mut close = None;
    let mut new_tab = false;
    egui::Panel::top("tabs")
        .show_separator_line(false)
        .frame(egui::Frame::new().fill(p.paper3).inner_margin(Margin { left: 8, right: 8, top: 6, bottom: 0 }))
        .show(ui, |ui| {
            egui::ScrollArea::horizontal()
                .id_salt("tabscroll")
                .auto_shrink([false, true])
                .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 2.0;
                        for (i, t) in app.tabs.iter().enumerate() {
                            let dirty = match &t.body {
                                Body::Text(x) => x.doc.is_dirty(),
                                Body::Diff(d) => d.left.doc.is_dirty() || d.right.doc.is_dirty(),
                                _ => false,
                            };
                            let active = i == app.active;
                            let font = FontId::proportional(13.5);
                            let galley = ui.painter().layout_no_wrap(
                                t.title.clone(),
                                font.clone(),
                                if active { p.ink } else { p.muted },
                            );
                            let w = (galley.size().x + 18.0 + 26.0).clamp(90.0, 260.0);
                            let (rect, r) = ui.allocate_exact_size(vec2(w, 32.0), Sense::click());
                            let hovered = r.hovered();
                            let bg = if active {
                                theme::editor_bg(dark)
                            } else if hovered {
                                p.paper2
                            } else {
                                Color32::TRANSPARENT
                            };
                            ui.painter().rect_filled(rect, CornerRadius { nw: 8, ne: 8, sw: 0, se: 0 }, bg);
                            if active {
                                ui.painter().rect_filled(
                                    egui::Rect::from_min_size(rect.left_top(), vec2(rect.width(), 2.0)),
                                    CornerRadius { nw: 8, ne: 8, sw: 0, se: 0 },
                                    p.accent,
                                );
                            }
                            let clip = egui::Rect::from_min_max(
                                rect.left_top() + vec2(0.0, 0.0),
                                rect.right_bottom() - vec2(26.0, 0.0),
                            );
                            ui.painter().with_clip_rect(clip).galley(
                                egui::pos2(rect.left() + 12.0, rect.center().y - galley.size().y / 2.0),
                                galley,
                                p.ink,
                            );
                            // close / dirty mark
                            let cr = egui::Rect::from_center_size(
                                egui::pos2(rect.right() - 14.0, rect.center().y),
                                vec2(18.0, 18.0),
                            );
                            let ch = ui.interact(cr, r.id.with("x"), Sense::click());
                            if dirty && !(hovered || ch.hovered()) {
                                ui.painter().circle_filled(cr.center(), 4.0, p.accent);
                            } else if active || hovered {
                                if ch.hovered() {
                                    ui.painter().rect_filled(cr, CornerRadius::same(4), p.rule);
                                }
                                let c = cr.center();
                                let col = if ch.hovered() { p.ink } else { p.muted };
                                ui.painter()
                                    .line_segment([c + vec2(-3.5, -3.5), c + vec2(3.5, 3.5)], Stroke::new(1.4, col));
                                ui.painter()
                                    .line_segment([c + vec2(-3.5, 3.5), c + vec2(3.5, -3.5)], Stroke::new(1.4, col));
                            }
                            if ch.clicked() || r.middle_clicked() {
                                close = Some(i);
                            } else if r.clicked() {
                                activate = Some(i);
                            }
                            r.on_hover_text(
                                t.path.as_ref().map(|p| p.display().to_string()).unwrap_or_else(|| t.title.clone()),
                            );
                        }
                        let (rect, r) = ui.allocate_exact_size(vec2(32.0, 32.0), Sense::click());
                        if r.hovered() {
                            ui.painter().rect_filled(rect.shrink2(vec2(2.0, 4.0)), CornerRadius::same(6), p.paper2);
                        }
                        let c = rect.center();
                        let col = if r.hovered() { p.ink } else { p.muted };
                        ui.painter().line_segment([c + vec2(-5.0, 0.0), c + vec2(5.0, 0.0)], Stroke::new(1.5, col));
                        ui.painter().line_segment([c + vec2(0.0, -5.0), c + vec2(0.0, 5.0)], Stroke::new(1.5, col));
                        if r.on_hover_text("New (Ctrl+N)").clicked() {
                            new_tab = true;
                        }
                    });
                });
        });
    if let Some(i) = activate {
        app.active = i;
        if let Some(Body::Text(t)) = app.tabs.get_mut(i).map(|t| &mut t.body) {
            t.view.want_focus = true;
        }
    }
    if let Some(i) = close {
        app.close_tab(i, false);
    }
    if new_tab {
        app.new_tab();
    }
}

pub fn status_bar(app: &mut App, ui: &mut Ui) {
    let p = pal(app.dark());
    let mut enc = None;
    let mut eol = None;
    let mut lang_set: Option<Option<Lang>> = None;
    let mut reopen = None;
    let mut stop_macro = false;
    egui::Panel::bottom("status")
        .show_separator_line(false)
        .frame(egui::Frame::new().fill(p.paper2).inner_margin(Margin::symmetric(12, 3)))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().button_padding = vec2(8.0, 2.0);
                ui.spacing_mut().interact_size.y = 24.0;
                {
                    // flat chips: a quiet bar, a hover fill, no frames
                    let w = &mut ui.visuals_mut().widgets;
                    w.inactive.weak_bg_fill = Color32::TRANSPARENT;
                    w.inactive.bg_stroke = Stroke::NONE;
                    w.hovered.weak_bg_fill = p.paper3;
                    w.hovered.bg_stroke = Stroke::NONE;
                    w.active.weak_bg_fill = p.paper3;
                    w.open.weak_bg_fill = p.paper3;
                    w.open.bg_stroke = Stroke::NONE;
                }
                let small = |s: String| RichText::new(s).size(12.5).color(p.ink2);
                match app.tabs.get(app.active).map(|t| &t.body) {
                    Some(Body::Text(t)) => {
                        let s = t.doc.primary();
                        let (l, c) = t.doc.line_col(s.head);
                        let mut pos = format!("Ln {}, Col {}", l + 1, c + 1);
                        if t.doc.sels.len() > 1 {
                            pos.push_str(&format!("   {} cursors", t.doc.sels.len()));
                        } else if !s.is_empty() {
                            pos.push_str(&format!("   {} selected", s.end() - s.start()));
                        }
                        ui.label(small(pos));
                        ui.label(
                            RichText::new(format!("{} lines   {} chars", t.doc.line_count(), t.doc.len_chars()))
                                .size(12.5)
                                .color(p.muted),
                        );
                        if let Some(why) = t.hl.failed() {
                            ui.label(RichText::new(format!("Plain text: {why}")).size(12.5).color(p.bad));
                        }
                        if let Some(j) = &t.save {
                            let _ = j;
                            ui.add(
                                egui::ProgressBar::new(t.save_progress.fraction()).desired_width(90.0).fill(p.accent),
                            );
                        }
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            // language
                            let lang_name = t.lang().map(|l| l.name()).unwrap_or("Plain text");
                            ui.menu_button(small(lang_name.into()), |ui| {
                                if ui.selectable_label(t.lang().is_none(), "Plain text").clicked() {
                                    lang_set = Some(None);
                                    ui.close();
                                }
                                for l in Lang::ALL {
                                    if ui.selectable_label(t.lang() == Some(l), l.name()).clicked() {
                                        lang_set = Some(Some(l));
                                        ui.close();
                                    }
                                }
                            });
                            ui.menu_button(small(t.encoding.label().into()), |ui| {
                                ui.label(RichText::new("Save as").color(p.muted).size(12.0));
                                for e in Encoding::ALL {
                                    if ui.selectable_label(t.encoding == e, e.label()).clicked() {
                                        enc = Some(e);
                                        ui.close();
                                    }
                                }
                                ui.separator();
                                ui.label(RichText::new("Reopen with").color(p.muted).size(12.0));
                                for e in Encoding::ALL {
                                    if ui.add_enabled(!t.doc.is_dirty(), egui::Button::new(e.label())).clicked() {
                                        reopen = Some(e);
                                        ui.close();
                                    }
                                }
                            });
                            let eol_label =
                                if t.mixed_eol { format!("{}*", t.eol.label()) } else { t.eol.label().to_string() };
                            ui.menu_button(small(eol_label), |ui| {
                                for e in LineEnding::ALL {
                                    if ui.selectable_label(t.eol == e && !t.mixed_eol, e.label()).clicked() {
                                        eol = Some(e);
                                        ui.close();
                                    }
                                }
                            });
                            ui.label(small(match t.doc.indent {
                                axross_notepad_core::doc::Indent::Tab => "Tabs".into(),
                                axross_notepad_core::doc::Indent::Spaces(n) => format!("Spaces: {n}"),
                            }));
                        });
                    }
                    Some(Body::Diff(d)) => {
                        ui.label(small(format!("{} changes", d.change_count())));
                        ui.label(
                            RichText::new(format!(
                                "{} lines   {} lines",
                                d.left.doc.line_count(),
                                d.right.doc.line_count()
                            ))
                            .size(12.5)
                            .color(p.muted),
                        );
                    }
                    Some(Body::Large(l)) => {
                        ui.label(small(format!(
                            "{} lines{}",
                            l.file.line_count(),
                            if l.file.index_done() { "" } else { "+" }
                        )));
                        ui.label(RichText::new(crate::picker::human(l.file.len)).size(12.5).color(p.muted));
                        if let Some(j) = &app.large_find {
                            ui.label(
                                RichText::new(format!("searching {:.0}s", j.started.elapsed().as_secs_f32()))
                                    .color(p.accent)
                                    .size(12.5),
                            );
                            if ui.small_button("Cancel").clicked() {
                                j.cancel.store(true, std::sync::atomic::Ordering::Relaxed);
                            }
                        }
                    }
                    _ => {
                        ui.label(RichText::new("axross-notepad").color(p.muted).size(12.5));
                    }
                }
                if app.recorder.is_some() {
                    let (r, _) = ui.allocate_exact_size(vec2(10.0, 10.0), Sense::hover());
                    ui.painter().circle_filled(r.center(), 5.0, p.bad);
                    ui.label(RichText::new("REC").color(p.bad).size(12.5));
                }
                if let Some(j) = &app.macro_run {
                    let t = match (j.run.progress(), j.total) {
                        (Some(f), Some(n)) => format!("macro {} / {n}", (f * n as f32).round() as usize),
                        _ => format!("macro: pass {}", j.run.passes + 1),
                    };
                    ui.label(RichText::new(t).color(p.accent).size(12.5));
                    if ui.small_button("Stop").clicked() {
                        stop_macro = true;
                    }
                }
                if let Some((done, total)) = app.edit_progress() {
                    ui.add(
                        egui::ProgressBar::new(done as f32 / total.max(1) as f32).desired_width(90.0).fill(p.accent),
                    );
                    ui.label(RichText::new(format!("replacing {done} / {total}")).color(p.accent).size(12.5));
                }
                if let Some((m, _)) = &app.toast {
                    ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                        ui.add_space(12.0);
                        ui.label(RichText::new(m).color(p.accent).size(12.5));
                    });
                }
            });
        });
    if stop_macro {
        app.cancel_macro();
    }
    if let Some(l) = lang_set {
        if let Some(t) = app.text() {
            t.set_lang(l);
        }
    }
    if let Some(e) = enc {
        app.set_encoding(e);
    }
    if let Some(e) = eol {
        app.set_eol(e);
    }
    if let Some(e) = reopen {
        let i = app.active;
        app.reload(i, Some(e));
    }
}

pub fn find_bar(app: &mut App, ui: &mut Ui) {
    let p = pal(app.dark());
    let mut next = None;
    let mut changed = false;
    let mut replace_one = false;
    let mut replace_all = false;
    let mut mark = false;
    let mut in_files = false;
    let mut close = false;
    let large = matches!(app.tabs.get(app.active).map(|t| &t.body), Some(Body::Large(_)));
    egui::Panel::bottom("find")
        .show_separator_line(false)
        .frame(
            egui::Frame::new().fill(p.paper2).stroke(Stroke::new(1.0, p.rule)).inner_margin(Margin::symmetric(12, 5)),
        )
        .show(ui, |ui| {
            // a compact bar: the text is what matters
            ui.spacing_mut().interact_size.y = 26.0;
            ui.spacing_mut().item_spacing.y = 4.0;
            ui.spacing_mut().button_padding = vec2(10.0, 3.0);
            ui.horizontal(|ui| {
                let r = ui.add(
                    egui::TextEdit::singleline(&mut app.find.opts.pattern)
                        .hint_text("Find")
                        .desired_width(300.0)
                        .align(Align2::LEFT_CENTER)
                        .font(egui::TextStyle::Monospace),
                );
                if app.find.focus {
                    r.request_focus();
                    app.find.focus = false;
                }
                changed |= r.changed();
                if r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                    next = Some(!ui.input(|i| i.modifiers.shift));
                    r.request_focus();
                }
                for (label, tip, flag) in
                    [("Aa", "Match case", 0), (".*", "Regular expression", 1), ("W", "Whole word", 2)]
                {
                    let on = match flag {
                        0 => app.find.opts.case_sensitive,
                        1 => app.find.opts.regex,
                        _ => app.find.opts.whole_word,
                    };
                    let b = egui::Button::new(RichText::new(label).size(12.5).color(if on {
                        p.accent_ink
                    } else {
                        p.ink2
                    }))
                    .fill(if on { p.accent } else { p.paper3 })
                    .min_size(vec2(30.0, 26.0));
                    if ui.add(b).on_hover_text(tip).clicked() {
                        match flag {
                            0 => app.find.opts.case_sensitive ^= true,
                            1 => app.find.opts.regex ^= true,
                            _ => app.find.opts.whole_word ^= true,
                        }
                        changed = true;
                    }
                }
                if ui.button("Prev").clicked() {
                    next = Some(false);
                }
                if ui.button("Next").clicked() {
                    next = Some(true);
                }
                if ui
                    .add_enabled(!large, egui::Button::new("Mark all"))
                    .on_hover_text("Paint every match (Ctrl+M)")
                    .clicked()
                {
                    mark = true;
                }
                if ui.button("In files").on_hover_text("Search the same text in a folder (Ctrl+Shift+F)").clicked() {
                    in_files = true;
                }
                if app.find.busy() || app.large_find.is_some() {
                    if ui.button("Cancel").clicked() {
                        app.find.step = None;
                        app.find.replace_all = None;
                        app.large_find = None;
                        app.find.status.clear();
                    }
                    ui.spinner();
                }
                let info = if let Some(e) = &app.find.error {
                    RichText::new(e.clone()).color(p.bad).size(12.5)
                } else if app.find.opts.pattern.is_empty() {
                    RichText::new("").size(12.5)
                } else if large {
                    RichText::new(app.find.status.clone()).color(p.muted).size(12.5)
                } else {
                    let count = match app.find.total {
                        Some(0) => "no match".to_string(),
                        Some(n) => format!("{n} matches"),
                        None => "counting...".to_string(),
                    };
                    let s = if app.find.status.is_empty() { count } else { format!("{count}   {}", app.find.status) };
                    RichText::new(s).color(p.muted).size(12.5)
                };
                ui.label(info);
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui.button("Close").clicked() {
                        close = true;
                    }
                    ui.checkbox(&mut app.find.replace_mode, "Replace");
                });
            });
            if app.find.replace_mode {
                ui.horizontal(|ui| {
                    let r = ui.add(
                        egui::TextEdit::singleline(&mut app.find.replace)
                            .hint_text("Replace with ($1, ${name} with regex)")
                            .desired_width(300.0)
                            .align(Align2::LEFT_CENTER)
                            .font(egui::TextStyle::Monospace),
                    );
                    if r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                        replace_one = true;
                    }
                    if ui.button("Replace").clicked() {
                        replace_one = true;
                    }
                    if ui.button("Replace all").clicked() {
                        replace_all = true;
                    }
                });
            }
        });
    if close {
        app.find.open = false;
        if let Some(Body::Text(t)) = app.tabs.get_mut(app.active).map(|t| &mut t.body) {
            t.view.want_focus = true;
        }
    }
    if changed {
        // (compiled on a worker after a pause; the incremental jump follows in `App::poll_compile`)
        app.find.on_changed();
    }
    if let Some(f) = next {
        app.find_step(f);
    }
    if replace_one {
        app.replace_current();
    }
    if replace_all {
        app.replace_all();
    }
    if mark {
        app.mark_all();
    }
    if in_files {
        let p = app.find.opts.clone();
        app.open_fif();
        if !p.pattern.is_empty() {
            app.results.fif.opts = p;
        }
    }
}

pub fn welcome(app: &mut App, ui: &mut Ui) {
    let p = pal(app.dark());
    ui.vertical_centered(|ui| {
        ui.add_space((ui.available_height() / 2.0 - 90.0).max(20.0));
        ui.label(RichText::new("axross notepad").size(30.0).color(p.ink));
        ui.add_space(4.0);
        ui.label(RichText::new("A pretty, fast text editor.").size(15.0).color(p.muted));
        ui.add_space(22.0);
        if ui
            .add(
                egui::Button::new(RichText::new("New file").color(p.accent_ink))
                    .fill(p.accent)
                    .min_size(vec2(140.0, 36.0)),
            )
            .clicked()
        {
            app.new_tab();
        }
        ui.add_space(8.0);
        if ui.add(egui::Button::new("Open file...").min_size(vec2(140.0, 36.0))).clicked() {
            let dir = std::env::current_dir().unwrap_or_else(|_| "/".into());
            app.picker = Some(Picker::new(&app.ctx, Mode::Open, dir, String::new()));
        }
        ui.add_space(18.0);
        ui.label(RichText::new("Ctrl+N new    Ctrl+O open    Ctrl+F find").size(12.5).color(p.muted));
    });
}

pub fn modals(app: &mut App, ui: &mut Ui) {
    let p = pal(app.dark());
    let Some(m) = app.modal.take() else { return };
    let ctx = ui.ctx().clone();
    let mut keep = Some(m);
    let mut goto: Option<String> = None;
    let mut close_action: Option<(u64, u8)> = None;
    match keep.as_mut().unwrap() {
        Modal::Goto(text) => {
            let mut open = true;
            egui::Window::new("Go to line")
                .collapsible(false)
                .resizable(false)
                .anchor(Align2::CENTER_CENTER, [0.0, 0.0])
                .open(&mut open)
                .show(&ctx, |ui| {
                    ui.label(RichText::new("line or line:column").color(p.muted));
                    let r = ui.add(egui::TextEdit::singleline(text).desired_width(220.0));
                    // (asked before the field takes the focus back: Enter makes a one-line field let go of it)
                    let enter = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                    r.request_focus();
                    if enter {
                        goto = Some(text.clone());
                    }
                    if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                        goto = Some(String::new());
                    }
                });
            if !open {
                goto = Some(String::new());
            }
        }
        Modal::ConfirmClose(id) => {
            let id = *id;
            let title = app.tabs.iter().find(|t| t.id == id).map(|t| t.title.clone()).unwrap_or_default();
            egui::Window::new("Unsaved changes")
                .collapsible(false)
                .resizable(false)
                .anchor(Align2::CENTER_CENTER, [0.0, 0.0])
                .show(&ctx, |ui| {
                    ui.label(format!("Save the changes to {title}?"));
                    ui.add_space(8.0);
                    ui.horizontal(|ui| {
                        if ui
                            .add(
                                egui::Button::new(RichText::new("Save").color(p.accent_ink))
                                    .fill(p.accent)
                                    .min_size(vec2(90.0, 30.0)),
                            )
                            .clicked()
                        {
                            close_action = Some((id, 0));
                        }
                        if ui.add(egui::Button::new("Don't save").min_size(vec2(90.0, 30.0))).clicked() {
                            close_action = Some((id, 1));
                        }
                        if ui.add(egui::Button::new("Cancel").min_size(vec2(90.0, 30.0))).clicked()
                            || ui.input(|i| i.key_pressed(egui::Key::Escape))
                        {
                            close_action = Some((id, 2));
                        }
                    });
                });
        }
        Modal::Shortcuts => {
            let mut open = true;
            egui::Window::new("Keyboard shortcuts")
                .collapsible(false)
                .resizable(false)
                .anchor(Align2::CENTER_CENTER, [0.0, 0.0])
                .open(&mut open)
                .show(&ctx, |ui| shortcuts_table(ui, p));
            if !open || ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
                keep = None;
            }
        }
        Modal::MacroRepeat { times, to_end } => {
            let mut run: Option<Repeat> = None;
            let mut cancel = false;
            egui::Window::new("Run the macro")
                .collapsible(false)
                .resizable(false)
                .anchor(Align2::CENTER_CENTER, [0.0, 0.0])
                .show(&ctx, |ui| {
                    ui.horizontal(|ui| {
                        ui.label("Run it");
                        let r = ui.add(egui::TextEdit::singleline(times).desired_width(70.0));
                        ui.label("times");
                        if r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                            run = Some(Repeat::Times(times.trim().parse().unwrap_or(1)));
                        }
                    });
                    ui.checkbox(to_end, "until the end of the file");
                    ui.add_space(6.0);
                    ui.horizontal(|ui| {
                        if ui
                            .add(
                                egui::Button::new(RichText::new("Run").color(p.accent_ink))
                                    .fill(p.accent)
                                    .min_size(vec2(90.0, 30.0)),
                            )
                            .clicked()
                        {
                            run = Some(if *to_end {
                                Repeat::ToEnd
                            } else {
                                Repeat::Times(times.trim().parse().unwrap_or(1))
                            });
                        }
                        if ui.add(egui::Button::new("Cancel").min_size(vec2(90.0, 30.0))).clicked() {
                            cancel = true;
                        }
                    });
                });
            if let Some(r) = run {
                keep = None;
                app.play_last_macro(r);
            } else if cancel || ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
                keep = None;
            }
        }
        Modal::MacroName(name) => {
            let mut save = false;
            let mut open = true;
            egui::Window::new("Save the macro")
                .collapsible(false)
                .resizable(false)
                .anchor(Align2::CENTER_CENTER, [0.0, 0.0])
                .open(&mut open)
                .show(&ctx, |ui| {
                    ui.label(RichText::new("Name").color(p.muted));
                    let r = ui.add(egui::TextEdit::singleline(name).desired_width(240.0));
                    r.request_focus();
                    if r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                        save = true;
                    }
                    ui.add_space(6.0);
                    if ui
                        .add(
                            egui::Button::new(RichText::new("Save").color(p.accent_ink))
                                .fill(p.accent)
                                .min_size(vec2(90.0, 30.0)),
                        )
                        .clicked()
                    {
                        save = true;
                    }
                });
            if save {
                let n = std::mem::take(name);
                keep = None;
                app.save_last_macro(n);
            } else if !open {
                keep = None;
            }
        }
        Modal::ConfirmCloseDiff(id) => {
            let id = *id;
            let mut act = 2u8;
            egui::Window::new("Unsaved changes")
                .collapsible(false)
                .resizable(false)
                .anchor(Align2::CENTER_CENTER, [0.0, 0.0])
                .show(&ctx, |ui| {
                    ui.label("This comparison has changes that are not saved to the files.");
                    ui.add_space(8.0);
                    ui.horizontal(|ui| {
                        if ui
                            .add(
                                egui::Button::new(RichText::new("Close and discard").color(p.accent_ink))
                                    .fill(p.bad)
                                    .min_size(vec2(130.0, 30.0)),
                            )
                            .clicked()
                        {
                            act = 0;
                        }
                        if ui.add(egui::Button::new("Keep it open").min_size(vec2(110.0, 30.0))).clicked()
                            || ui.input(|i| i.key_pressed(egui::Key::Escape))
                        {
                            act = 1;
                        }
                    });
                });
            if act < 2 {
                keep = None;
                if act == 0 {
                    if let Some(i) = app.tabs.iter().position(|t| t.id == id) {
                        app.close_tab(i, true);
                    }
                }
            }
        }
        Modal::Prefs => {
            let mut open = true;
            {
                let wake = {
                    let c = ctx.clone();
                    move || c.request_repaint()
                };
                if app.desk_state.is_none() && app.desk_task.is_none() {
                    app.desk_task = Some(crate::ENTRY.state_task(wake));
                }
                if let Some(s) = app.desk_task.as_mut().and_then(|t| t.take()) {
                    app.desk_state = Some(s);
                    app.desk_task = None;
                }
                if let Some((r, s)) = app.desk_op.as_mut().and_then(|t| t.take()) {
                    app.desk_state = Some(s);
                    app.desk_op = None;
                    app.toast = Some((r.map(|r| r.summary("Done")).unwrap_or_else(|e| e), std::time::Instant::now()));
                }
            }
            egui::Window::new("Preferences")
                .collapsible(false)
                .resizable(false)
                .anchor(Align2::CENTER_CENTER, [0.0, 0.0])
                .open(&mut open)
                .show(&ctx, |ui| {
                    egui::Grid::new("prefs").num_columns(2).spacing([16.0, 10.0]).show(ui, |ui| {
                        ui.label("Text size");
                        ui.add(egui::Slider::new(&mut app.settings.font_size, 9.0..=32.0));
                        ui.end_row();
                        ui.label("Tab width");
                        ui.add(egui::Slider::new(&mut app.settings.tab_width, 1..=8));
                        ui.end_row();
                        ui.label("Indent with");
                        ui.horizontal(|ui| {
                            ui.radio_value(&mut app.settings.use_tabs, false, "spaces");
                            ui.radio_value(&mut app.settings.use_tabs, true, "tabs");
                        });
                        ui.end_row();
                        ui.label("Auto-indent");
                        ui.checkbox(&mut app.settings.auto_indent, "");
                        ui.end_row();
                        ui.label("Restore the session");
                        ui.checkbox(
                            &mut app.settings.restore_session,
                            "open files, cursors and unsaved text come back",
                        );
                        ui.end_row();
                        ui.label("Large file from");
                        let mut mb = (app.settings.large_file_bytes >> 20) as u32;
                        ui.add(egui::DragValue::new(&mut mb).range(8..=4096).suffix(" MB"));
                        app.settings.large_file_bytes = (mb as u64) << 20;
                        ui.end_row();
                    });
                });
            if !open {
                let s = app.settings.clone();
                for t in &mut app.tabs {
                    if let Body::Text(x) = &mut t.body {
                        x.doc.indent = if s.use_tabs {
                            axross_notepad_core::doc::Indent::Tab
                        } else {
                            axross_notepad_core::doc::Indent::Spaces(s.tab_width)
                        };
                        x.doc.auto_indent = s.auto_indent;
                    }
                }
                let _ = app.store.save_settings(&app.settings);
                keep = None;
            }
        }
        Modal::About => {
            let mut open = true;
            egui::Window::new("About")
                .collapsible(false)
                .resizable(false)
                .anchor(Align2::CENTER_CENTER, [0.0, 0.0])
                .open(&mut open)
                .show(&ctx, |ui| {
                    ui.label(RichText::new("axross notepad").size(20.0));
                    ui.label(RichText::new(format!("version {}", env!("CARGO_PKG_VERSION"))).color(p.muted));
                    ui.add_space(6.0);
                    ui.label("A text editor in Rust: own rope core, tree-sitter highlighting.");
                    ui.label(RichText::new("Apache-2.0").color(p.muted));
                });
            if !open {
                keep = None;
            }
        }
    }
    if let Some(t) = goto {
        if !t.is_empty() {
            app.goto_line(&t);
        }
        keep = None;
        if let Some(Body::Text(x)) = app.tabs.get_mut(app.active).map(|t| &mut t.body) {
            x.view.want_focus = true;
        }
    }
    if let Some((id, what)) = close_action {
        keep = None;
        if let Some(i) = app.tabs.iter().position(|t| t.id == id) {
            match what {
                0 => {
                    app.active = i;
                    if app.tabs[i].path.is_some() {
                        app.save(i, None);
                        // close when the save is done: simplest is to close now, the save runs on a snapshot
                        // (the tab goes after the write finished: see App::poll)
                        app.pending_close.push(id);
                    } else {
                        app.pending_close.push(id);
                        app.save(i, None);
                    }
                }
                1 => app.close_tab(i, true),
                _ => {}
            }
        }
    }
    app.modal = keep;
}

/// The shortcut reference of the Help menu.
fn shortcuts_table(ui: &mut Ui, p: &theme::Palette) {
    const SECTIONS: &[(&str, &[(&str, &str)])] = &[
        (
            "File and tabs",
            &[
                ("Ctrl+N / Ctrl+O", "New, open"),
                ("Ctrl+S / Ctrl+Shift+S", "Save, save as"),
                ("Ctrl+W", "Close tab"),
                ("Ctrl+Tab / Ctrl+Shift+Tab", "Next, previous tab"),
                ("Ctrl+G", "Go to line (line or line:column)"),
            ],
        ),
        (
            "Editing",
            &[
                ("Ctrl+Z / Ctrl+Y", "Undo, redo"),
                ("Ctrl+Shift+D", "Duplicate line"),
                ("Ctrl+Shift+K", "Delete line"),
                ("Ctrl+Shift+Up / Down", "Move line up, down"),
                ("Ctrl+/", "Toggle line comment"),
                ("Tab / Shift+Tab", "Indent, outdent"),
                ("Ctrl++ / Ctrl+- / Ctrl+0", "Text size"),
            ],
        ),
        (
            "Cursors and selections",
            &[
                ("Ctrl+click", "Add a cursor"),
                ("Ctrl+D", "Add the next occurrence of the selection"),
                ("Ctrl+Shift+L", "Select all occurrences"),
                ("Ctrl+Shift+Alt+Up / Down", "Add a cursor above, below (also Ctrl+Alt+Up / Down)"),
                ("Alt+Shift+drag, middle drag", "Column (block) selection (also Alt+drag)"),
                ("Alt+Shift+arrows", "Column selection with the keys"),
                ("Esc", "Back to one cursor"),
            ],
        ),
        (
            "Search",
            &[
                ("Ctrl+F / Ctrl+H", "Find, replace"),
                ("F3 / Shift+F3", "Find next, previous"),
                ("Ctrl+Shift+F", "Find in files (and replace in files)"),
                ("Ctrl+M / Ctrl+Shift+M", "Mark all matches, clear marks"),
                ("Ctrl+F2 / F2 / Shift+F2", "Toggle bookmark, next, previous"),
                ("Ctrl+Shift+F2", "Clear all bookmarks"),
            ],
        ),
        (
            "View",
            &[("Alt+0 / Alt+Shift+0", "Fold all, unfold all"), ("Ctrl+\\", "Split the view"), ("F1", "This list")],
        ),
        (
            "Macros and compare",
            &[
                ("Ctrl+Shift+R", "Start / stop recording"),
                ("Ctrl+Shift+P", "Play the macro back"),
                ("Esc", "Stop a running macro"),
                ("Alt+Down / Alt+Up", "Next, previous change in a comparison"),
            ],
        ),
    ];
    egui::Grid::new("shortcuts").num_columns(2).spacing([28.0, 4.0]).show(ui, |ui| {
        for (title, rows) in SECTIONS {
            ui.label(RichText::new(*title).strong().color(p.accent));
            ui.label("");
            ui.end_row();
            for (k, d) in *rows {
                ui.label(RichText::new(*k).monospace().size(12.5).color(p.ink));
                ui.label(RichText::new(*d).size(13.0).color(p.ink2));
                ui.end_row();
            }
        }
    });
}

/// Cut, copy or paste from a menu: the window answers with the clipboard event on the next frame,
/// and the text area (which gets the keyboard back) takes it.
pub fn clip_request(app: &mut App, ui: &mut egui::Ui, cmd: egui::ViewportCommand) {
    if let Some(t) = app.text() {
        t.view.want_focus = true;
    }
    ui.ctx().send_viewport_cmd(cmd);
    ui.ctx().request_repaint();
    ui.close();
}
