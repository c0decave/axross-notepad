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

/// A menu item: its text, and its keys at the right (the names of keys are the same in every language).
fn item(text: String, keys: &str) -> egui::Button<'static> {
    egui::Button::new(text).shortcut_text(keys.to_string())
}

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
                ui.menu_button(t!("menu.file"), |ui| {
                    if ui.add(item(t!("menu.file.new"), "Ctrl+N")).clicked() {
                        app.new_tab();
                        ui.close();
                    }
                    if ui.add(item(t!("menu.file.open"), "Ctrl+O")).clicked() {
                        let dir = app.current_folder();
                        app.picker = Some(Picker::new(&app.ctx, Mode::Open, dir, String::new()));
                        ui.close();
                    }
                    ui.separator();
                    if ui.add(item(t!("menu.file.save"), "Ctrl+S")).clicked() {
                        let i = app.active;
                        app.save(i, None);
                        ui.close();
                    }
                    if ui.add(item(t!("menu.file.save_as"), "Ctrl+Shift+S")).clicked() {
                        let dir = app.current_folder();
                        let name = app.tab().map(|t| t.title.clone()).unwrap_or_default();
                        app.picker = Some(Picker::new(&app.ctx, Mode::SaveAs, dir, name));
                        ui.close();
                    }
                    if ui
                        .add_enabled(
                            app.tab().is_some_and(|t| t.path.is_some()),
                            egui::Button::new(t!("menu.file.reload")),
                        )
                        .clicked()
                    {
                        let i = app.active;
                        app.request_reload(i, None);
                        ui.close();
                    }
                    ui.separator();
                    if ui.add(item(t!("menu.file.close_tab"), "Ctrl+W")).clicked() {
                        let i = app.active;
                        app.close_tab(i, false);
                        ui.close();
                    }
                    if ui.add(item(t!("menu.file.quit"), "Ctrl+Q")).clicked() {
                        app.request_quit();
                        ui.close();
                    }
                });
                ui.menu_button(t!("menu.edit"), |ui| {
                    let (can_undo, can_redo) = match app.tab().map(|t| &t.body) {
                        Some(Body::Text(t)) => (t.doc.can_undo(), t.doc.can_redo()),
                        _ => (false, false),
                    };
                    if ui.add_enabled(can_undo, item(t!("menu.edit.undo"), "Ctrl+Z")).clicked() {
                        if let Some(t) = app.text() {
                            t.doc.undo_sliced(std::time::Duration::from_millis(8));
                            t.after_edit();
                        }
                        ui.close();
                    }
                    if ui.add_enabled(can_redo, item(t!("menu.edit.redo"), "Ctrl+Y")).clicked() {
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
                    if ui.add_enabled(can_cut, item(t!("menu.edit.cut"), "Ctrl+X")).clicked() {
                        clip_request(app, ui, egui::ViewportCommand::RequestCut);
                    }
                    if ui.add_enabled(can_copy, item(t!("menu.edit.copy"), "Ctrl+C")).clicked() {
                        clip_request(app, ui, egui::ViewportCommand::RequestCopy);
                    }
                    if ui.add_enabled(can_cut, item(t!("menu.edit.paste"), "Ctrl+V")).clicked() {
                        clip_request(app, ui, egui::ViewportCommand::RequestPaste);
                    }
                    ui.separator();
                    if ui.add(item(t!("menu.edit.select_all"), "Ctrl+A")).clicked() {
                        if let Some(t) = app.text() {
                            t.doc.select_all();
                        }
                        ui.close();
                    }
                    if ui.add(item(t!("menu.edit.duplicate_line"), "Ctrl+Shift+D")).clicked() {
                        if let Some(t) = app.text() {
                            t.doc.duplicate_line();
                            t.after_edit();
                        }
                        ui.close();
                    }
                    if ui.add(item(t!("menu.edit.delete_line"), "Ctrl+Shift+K")).clicked() {
                        if let Some(t) = app.text() {
                            t.doc.delete_line();
                            t.after_edit();
                        }
                        ui.close();
                    }
                    if ui.add(item(t!("menu.edit.move_up"), "Alt+Up")).clicked() {
                        if let Some(t) = app.text() {
                            t.doc.move_lines(-1);
                            t.after_edit();
                        }
                        ui.close();
                    }
                    if ui.add(item(t!("menu.edit.move_down"), "Alt+Down")).clicked() {
                        if let Some(t) = app.text() {
                            t.doc.move_lines(1);
                            t.after_edit();
                        }
                        ui.close();
                    }
                    if ui.add(item(t!("menu.edit.toggle_comment"), "Ctrl+/")).clicked() {
                        if let Some(t) = app.text() {
                            if let Some(c) = t.lang().and_then(|l| l.line_comment()) {
                                t.doc.toggle_comment(c);
                                t.after_edit();
                            }
                        }
                        ui.close();
                    }
                    ui.separator();
                    if ui.add(item(t!("menu.edit.add_next"), "Ctrl+D")).clicked() {
                        app.add_next_occurrence();
                        ui.close();
                    }
                    if ui.add(item(t!("menu.edit.select_occurrences"), "Ctrl+Shift+L")).clicked() {
                        app.select_all_occurrences();
                        ui.close();
                    }
                    if ui.add(item(t!("menu.edit.column_selection"), &t!("shortcut.column_drag"))).clicked() {
                        app.say(t!("hint.column_selection"));
                        ui.close();
                    }
                    if ui.add(item(t!("menu.edit.cursor_above_below"), "Ctrl+Shift+Alt+Up / Down")).clicked() {
                        if let Some(t) = app.text() {
                            t.doc.add_caret_vertical(1);
                        }
                        ui.close();
                    }
                });
                ui.menu_button(t!("menu.search"), |ui| {
                    if ui.add(item(t!("menu.search.find"), "Ctrl+F")).clicked() {
                        app.open_find(false);
                        ui.close();
                    }
                    if ui.add(item(t!("menu.search.replace"), "Ctrl+H")).clicked() {
                        app.open_find(true);
                        ui.close();
                    }
                    if ui.add(item(t!("menu.search.find_next"), "F3")).clicked() {
                        app.find_step(true);
                        ui.close();
                    }
                    if ui.add(item(t!("menu.search.find_prev"), "Shift+F3")).clicked() {
                        app.find_step(false);
                        ui.close();
                    }
                    ui.separator();
                    if ui.add(item(t!("menu.search.find_in_files"), "Ctrl+Shift+F")).clicked() {
                        app.open_fif();
                        ui.close();
                    }
                    ui.separator();
                    if ui.add(item(t!("menu.search.mark_all"), "Ctrl+M")).clicked() {
                        app.mark_all();
                        ui.close();
                    }
                    if ui.add(item(t!("menu.search.clear_marks"), "Ctrl+Shift+M")).clicked() {
                        app.clear_marks();
                        ui.close();
                    }
                    ui.separator();
                    if ui.add(item(t!("menu.search.toggle_bookmark"), "Ctrl+F2")).clicked() {
                        app.toggle_bookmark();
                        ui.close();
                    }
                    if ui.add(item(t!("menu.search.next_bookmark"), "F2")).clicked() {
                        app.goto_bookmark(true);
                        ui.close();
                    }
                    if ui.add(item(t!("menu.search.prev_bookmark"), "Shift+F2")).clicked() {
                        app.goto_bookmark(false);
                        ui.close();
                    }
                    if ui.add(item(t!("menu.search.clear_bookmarks"), "Ctrl+Shift+F2")).clicked() {
                        app.clear_bookmarks_here();
                        ui.close();
                    }
                    if ui.add(egui::Button::new(t!("menu.search.list_bookmarks"))).clicked() {
                        app.results.open = true;
                        app.results.tab = crate::results::ResTab::Bookmarks;
                        ui.close();
                    }
                    ui.separator();
                    if ui.add(item(t!("menu.search.goto_line"), "Ctrl+G")).clicked() {
                        app.modal = Some(Modal::Goto(String::new()));
                        ui.close();
                    }
                });
                ui.menu_button(t!("menu.view"), |ui| {
                    ui.checkbox(&mut app.settings.line_numbers, t!("menu.view.line_numbers"));
                    ui.checkbox(&mut app.settings.show_whitespace, t!("menu.view.whitespace"));
                    ui.checkbox(&mut app.settings.wm_safe_keys, t!("menu.view.wm_safe_keys"));
                    ui.checkbox(&mut app.settings.highlight_current_line, t!("menu.view.highlight_line"));
                    ui.checkbox(&mut app.settings.caret_blink, t!("menu.view.caret_blink"));
                    ui.checkbox(&mut app.settings.minimap, t!("menu.view.minimap"));
                    ui.separator();
                    if ui.add(item(t!("menu.view.fold_all"), "Alt+0")).clicked() {
                        app.fold_all(true);
                        ui.close();
                    }
                    if ui.add(item(t!("menu.view.unfold_all"), "Alt+Shift+0")).clicked() {
                        app.fold_all(false);
                        ui.close();
                    }
                    if ui.add(egui::Button::new(t!("menu.view.fold_here"))).clicked() {
                        app.toggle_fold_here();
                        ui.close();
                    }
                    ui.separator();
                    let split_on = app.split.is_some();
                    if ui
                        .add(item(
                            if split_on { t!("menu.view.close_split") } else { t!("menu.view.split_right") },
                            "Ctrl+\\",
                        ))
                        .clicked()
                    {
                        if split_on {
                            app.split = None;
                        } else {
                            app.split_same(true);
                        }
                        ui.close();
                    }
                    if ui.add_enabled(!split_on, egui::Button::new(t!("menu.view.split_down"))).clicked() {
                        app.split_same(false);
                        ui.close();
                    }
                    ui.menu_button(t!("menu.view.other_beside"), |ui| {
                        let others: Vec<(u64, String)> = app
                            .tabs
                            .iter()
                            .enumerate()
                            .filter(|(i, t)| *i != app.active && matches!(t.body, Body::Text(_)))
                            .map(|(_, t)| (t.id, t.title.clone()))
                            .collect();
                        if others.is_empty() {
                            ui.label(t!("menu.no_other_tab"));
                        }
                        for (id, title) in others {
                            if ui.button(title).clicked() {
                                app.split_with(id, true);
                                ui.close();
                            }
                        }
                    });
                    if let Some(sp) = app.split.as_mut() {
                        ui.checkbox(&mut sp.sync, t!("menu.view.sync_scroll"));
                    }
                    ui.separator();
                    if ui.add(item(t!("menu.view.larger"), "Ctrl++")).clicked() {
                        app.settings.font_size = (app.settings.font_size + 1.0).min(40.0);
                    }
                    if ui.add(item(t!("menu.view.smaller"), "Ctrl+-")).clicked() {
                        app.settings.font_size = (app.settings.font_size - 1.0).max(8.0);
                    }
                    if ui.add(item(t!("menu.view.reset_size"), "Ctrl+0")).clicked() {
                        app.settings.font_size = 14.0;
                    }
                });
                ui.menu_button(t!("menu.macro"), |ui| {
                    let rec = app.recorder.is_some();
                    if ui
                        .add(item(if rec { t!("menu.macro.stop") } else { t!("menu.macro.start") }, "Ctrl+Shift+R"))
                        .clicked()
                    {
                        app.toggle_recording();
                        ui.close();
                    }
                    let have = app.last_macro.is_some();
                    if ui.add_enabled(have && !rec, item(t!("menu.macro.play"), "Ctrl+Shift+P")).clicked() {
                        app.play_last_macro(Repeat::Times(1));
                        ui.close();
                    }
                    if ui.add_enabled(have && !rec, egui::Button::new(t!("menu.macro.run_times"))).clicked() {
                        app.modal = Some(Modal::MacroRepeat { times: "10".into(), to_end: false });
                        ui.close();
                    }
                    if ui.add_enabled(have && !rec, egui::Button::new(t!("menu.macro.run_to_end"))).clicked() {
                        app.play_last_macro(Repeat::ToEnd);
                        ui.close();
                    }
                    if ui.add_enabled(have && !rec, egui::Button::new(t!("menu.macro.save"))).clicked() {
                        app.modal = Some(Modal::MacroName(String::new()));
                        ui.close();
                    }
                    if app.macro_run.is_some() && ui.add(item(t!("menu.macro.stop_running"), "Esc")).clicked() {
                        app.cancel_macro();
                        ui.close();
                    }
                    ui.separator();
                    if app.macros.is_empty() {
                        ui.label(RichText::new(t!("menu.macro.none")).color(p.muted));
                    }
                    let mut run = None;
                    let mut delete = None;
                    for (i, m) in app.macros.iter().enumerate() {
                        ui.horizontal(|ui| {
                            if ui
                                .button(t!("menu.macro.entry", name = m.name.as_str(), count = m.commands.len()))
                                .clicked()
                            {
                                run = Some(i);
                            }
                            if ui.small_button("x").on_hover_text(t!("tooltip.macro.delete")).clicked() {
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
                ui.menu_button(t!("menu.compare"), |ui| {
                    let text_tab = matches!(app.tab().map(|t| &t.body), Some(Body::Text(_)));
                    if ui
                        .add_enabled(
                            text_tab && app.tab().is_some_and(|t| t.path.is_some()),
                            egui::Button::new(t!("menu.compare.with_disk")),
                        )
                        .clicked()
                    {
                        app.compare_with_disk();
                        ui.close();
                    }
                    ui.add_enabled_ui(text_tab, |ui| {
                        ui.menu_button(t!("menu.compare.with_tab"), |ui| {
                            let others: Vec<(usize, String)> = app
                                .tabs
                                .iter()
                                .enumerate()
                                .filter(|(i, t)| *i != app.active && matches!(t.body, Body::Text(_)))
                                .map(|(i, t)| (i, t.title.clone()))
                                .collect();
                            if others.is_empty() {
                                ui.label(t!("menu.no_other_tab"));
                            }
                            for (i, title) in others {
                                if ui.button(title).clicked() {
                                    app.compare_with_tab(i);
                                    ui.close();
                                }
                            }
                        });
                    });
                    if ui.add_enabled(text_tab, egui::Button::new(t!("menu.compare.with_file"))).clicked() {
                        app.compare_pick_file();
                        ui.close();
                    }
                    ui.separator();
                    let diff = matches!(app.tab().map(|t| &t.body), Some(Body::Diff(_)));
                    if ui.add_enabled(diff, item(t!("menu.compare.next"), "Alt+Down")).clicked() {
                        app.diff_step(true);
                        ui.close();
                    }
                    if ui.add_enabled(diff, item(t!("menu.compare.prev"), "Alt+Up")).clicked() {
                        app.diff_step(false);
                        ui.close();
                    }
                });
                ui.menu_button(t!("menu.help"), |ui| {
                    if ui.add(item(t!("menu.help.shortcuts"), "F1")).clicked() {
                        app.modal = Some(Modal::Shortcuts);
                        ui.close();
                    }
                    ui.separator();
                    if ui.add(egui::Button::new(t!("menu.help.preferences"))).clicked() {
                        app.modal = Some(Modal::Prefs);
                        ui.close();
                    }
                    if ui.add(egui::Button::new(t!("menu.help.updates"))).clicked() {
                        app.updater.ask(ui.ctx());
                        ui.close();
                    }
                    if ui.add(egui::Button::new(t!("menu.help.about"))).clicked() {
                        app.modal = Some(Modal::About);
                        ui.close();
                    }
                });
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    // dark / light switch
                    let dark = app.dark();
                    for (label, t) in [(t!("theme.light"), Theme::Light), (t!("theme.dark"), Theme::Dark)] {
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
                                Body::Text(_) | Body::Loading(_) => t.unsaved(),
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
                        if r.on_hover_text(t!("tooltip.tab.new")).clicked() {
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
                        let mut pos = t!("status.pos", line = l + 1, col = c + 1);
                        if t.doc.sels.len() > 1 {
                            pos.push_str(&format!("   {}", t!("status.cursors", count = t.doc.sels.len())));
                        } else if !s.is_empty() {
                            pos.push_str(&format!("   {}", t!("status.selected", count = s.end() - s.start())));
                        }
                        ui.label(small(pos));
                        ui.label(
                            RichText::new(format!(
                                "{}   {}",
                                t!("count.lines", count = t.doc.line_count()),
                                t!("count.chars", count = t.doc.len_chars())
                            ))
                            .size(12.5)
                            .color(p.muted),
                        );
                        if let Some(kind) = t.hl.failed_kind() {
                            let why = crate::app::hl_fail_text(kind);
                            ui.label(RichText::new(t!("status.plain_text_why", why = why)).size(12.5).color(p.bad));
                        }
                        if let Some(j) = &t.save {
                            let _ = j;
                            ui.add(
                                egui::ProgressBar::new(t.save_progress.fraction()).desired_width(90.0).fill(p.accent),
                            );
                        }
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            // language
                            let lang_name =
                                t.lang().map(|l| l.name().to_string()).unwrap_or_else(|| t!("lang.plain_text"));
                            ui.menu_button(small(lang_name), |ui| {
                                if ui.selectable_label(t.lang().is_none(), t!("lang.plain_text")).clicked() {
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
                                ui.label(RichText::new(t!("status.save_as")).color(p.muted).size(12.0));
                                for e in Encoding::ALL {
                                    if ui.selectable_label(t.encoding == e, e.label()).clicked() {
                                        enc = Some(e);
                                        ui.close();
                                    }
                                }
                                ui.separator();
                                ui.label(RichText::new(t!("status.reopen_with")).color(p.muted).size(12.0));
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
                                axross_notepad_core::doc::Indent::Tab => t!("status.indent_tabs"),
                                axross_notepad_core::doc::Indent::Spaces(n) => t!("status.indent_spaces", n = n),
                            }));
                        });
                    }
                    Some(Body::Diff(d)) => {
                        ui.label(small(t!("count.changes", count = d.change_count())));
                        ui.label(
                            RichText::new(t!(
                                "status.diff.lines",
                                left = d.left.doc.line_count(),
                                right = d.right.doc.line_count()
                            ))
                            .size(12.5)
                            .color(p.muted),
                        );
                    }
                    Some(Body::Large(l)) => {
                        ui.label(small(t!(
                            "status.large.lines",
                            count = l.file.line_count(),
                            more = if l.file.index_done() { "" } else { "+" }
                        )));
                        ui.label(RichText::new(crate::picker::human(l.file.len)).size(12.5).color(p.muted));
                        if let Some(j) = &app.large_find {
                            ui.label(
                                RichText::new(t!(
                                    "status.searching_secs",
                                    secs = format!("{:.0}", j.started.elapsed().as_secs_f32())
                                ))
                                .color(p.accent)
                                .size(12.5),
                            );
                            if ui.small_button(t!("button.cancel")).clicked() {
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
                    ui.label(RichText::new(t!("status.rec")).color(p.bad).size(12.5));
                }
                if let Some(j) = &app.macro_run {
                    let t = match (j.run.progress(), j.total) {
                        (Some(f), Some(n)) => {
                            t!("status.macro.progress", done = (f * n as f32).round() as usize, total = n)
                        }
                        _ => t!("status.macro.pass", n = j.run.passes + 1),
                    };
                    ui.label(RichText::new(t).color(p.accent).size(12.5));
                    if ui.small_button(t!("button.stop")).clicked() {
                        stop_macro = true;
                    }
                }
                if let Some((done, total)) = app.edit_progress() {
                    ui.add(
                        egui::ProgressBar::new(done as f32 / total.max(1) as f32).desired_width(90.0).fill(p.accent),
                    );
                    ui.label(
                        RichText::new(t!("status.replacing_progress", done = done, total = total))
                            .color(p.accent)
                            .size(12.5),
                    );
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
        app.request_reload(i, Some(e));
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
                        .hint_text(t!("find.hint"))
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
                for (label, tip, flag) in [
                    ("Aa", t!("tooltip.find.case"), 0),
                    (".*", t!("tooltip.find.regex"), 1),
                    ("W", t!("tooltip.find.word"), 2),
                ] {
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
                    if ui.add(b).on_hover_text(tip.as_str()).clicked() {
                        match flag {
                            0 => app.find.opts.case_sensitive ^= true,
                            1 => app.find.opts.regex ^= true,
                            _ => app.find.opts.whole_word ^= true,
                        }
                        changed = true;
                    }
                }
                if ui.button(t!("find.prev")).clicked() {
                    next = Some(false);
                }
                if ui.button(t!("find.next")).clicked() {
                    next = Some(true);
                }
                if ui
                    .add_enabled(!large, egui::Button::new(t!("find.mark_all")))
                    .on_hover_text(t!("tooltip.find.mark_all"))
                    .clicked()
                {
                    mark = true;
                }
                if ui.button(t!("find.in_files")).on_hover_text(t!("tooltip.find.in_files")).clicked() {
                    in_files = true;
                }
                if app.find.busy() || app.large_find.is_some() {
                    if ui.button(t!("button.cancel")).clicked() {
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
                        Some(0) => t!("find.no_match"),
                        Some(n) => t!("find.matches", count = n),
                        None => t!("find.counting"),
                    };
                    let s = if app.find.status.is_empty() { count } else { format!("{count}   {}", app.find.status) };
                    RichText::new(s).color(p.muted).size(12.5)
                };
                ui.label(info);
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui.button(t!("button.close")).clicked() {
                        close = true;
                    }
                    ui.checkbox(&mut app.find.replace_mode, t!("find.replace_toggle"));
                });
            });
            if app.find.replace_mode {
                ui.horizontal(|ui| {
                    let r = ui.add(
                        egui::TextEdit::singleline(&mut app.find.replace)
                            .hint_text(t!("find.replace_hint"))
                            .desired_width(300.0)
                            .align(Align2::LEFT_CENTER)
                            .font(egui::TextStyle::Monospace),
                    );
                    if r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                        replace_one = true;
                    }
                    if ui.button(t!("find.replace")).clicked() {
                        replace_one = true;
                    }
                    if ui.button(t!("find.replace_all")).clicked() {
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
        ui.label(RichText::new(t!("welcome.tagline")).size(15.0).color(p.muted));
        ui.add_space(22.0);
        if ui
            .add(
                egui::Button::new(RichText::new(t!("welcome.new_file")).color(p.accent_ink))
                    .fill(p.accent)
                    .min_size(vec2(140.0, 36.0)),
            )
            .clicked()
        {
            app.new_tab();
        }
        ui.add_space(8.0);
        if ui.add(egui::Button::new(t!("welcome.open_file")).min_size(vec2(140.0, 36.0))).clicked() {
            let dir = app.current_folder();
            app.picker = Some(Picker::new(&app.ctx, Mode::Open, dir, String::new()));
        }
        ui.add_space(18.0);
        ui.label(RichText::new(t!("welcome.keys")).size(12.5).color(p.muted));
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
            egui::Window::new(t!("dialog.goto.title"))
                .collapsible(false)
                .resizable(false)
                .anchor(Align2::CENTER_CENTER, [0.0, 0.0])
                .open(&mut open)
                .show(&ctx, |ui| {
                    ui.label(RichText::new(t!("dialog.goto.hint")).color(p.muted));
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
            egui::Window::new(t!("dialog.unsaved.title"))
                .collapsible(false)
                .resizable(false)
                .anchor(Align2::CENTER_CENTER, [0.0, 0.0])
                .show(&ctx, |ui| {
                    ui.label(t!("dialog.unsaved.body", title = title.as_str()));
                    ui.add_space(8.0);
                    ui.horizontal(|ui| {
                        if ui
                            .add(
                                egui::Button::new(RichText::new(t!("button.save")).color(p.accent_ink))
                                    .fill(p.accent)
                                    .min_size(vec2(90.0, 30.0)),
                            )
                            .clicked()
                        {
                            close_action = Some((id, 0));
                        }
                        if ui.add(egui::Button::new(t!("button.dont_save")).min_size(vec2(90.0, 30.0))).clicked() {
                            close_action = Some((id, 1));
                        }
                        if ui.add(egui::Button::new(t!("button.cancel")).min_size(vec2(90.0, 30.0))).clicked()
                            || ui.input(|i| i.key_pressed(egui::Key::Escape))
                        {
                            close_action = Some((id, 2));
                        }
                    });
                });
        }
        Modal::ConfirmReload(id, force) => {
            let (id, force) = (*id, *force);
            let title = app.tabs.iter().find(|t| t.id == id).map(|t| t.title.clone()).unwrap_or_default();
            let mut act = None;
            egui::Window::new(t!("dialog.unsaved.title"))
                .collapsible(false)
                .resizable(false)
                .anchor(Align2::CENTER_CENTER, [0.0, 0.0])
                .show(&ctx, |ui| {
                    ui.label(t!("dialog.reload.body", title = title.as_str()));
                    ui.add_space(8.0);
                    ui.horizontal(|ui| {
                        if ui
                            .add(
                                egui::Button::new(RichText::new(t!("dialog.reload.discard")).color(p.accent_ink))
                                    .fill(p.bad)
                                    .min_size(vec2(130.0, 30.0)),
                            )
                            .clicked()
                        {
                            act = Some(true);
                        }
                        if ui.add(egui::Button::new(t!("button.cancel")).min_size(vec2(90.0, 30.0))).clicked()
                            || ui.input(|i| i.key_pressed(egui::Key::Escape))
                        {
                            act = Some(false);
                        }
                    });
                });
            if let Some(discard) = act {
                keep = None;
                if discard && let Some(i) = app.tabs.iter().position(|t| t.id == id) {
                    app.reload(i, force);
                }
            }
        }
        Modal::Shortcuts => {
            let mut open = true;
            egui::Window::new(t!("dialog.shortcuts.title"))
                .collapsible(false)
                .resizable(false)
                .anchor(Align2::CENTER_CENTER, [0.0, 0.0])
                .open(&mut open)
                .show(&ctx, |ui| {
                    // (the list is longer than a small window: it scrolls)
                    let h = (ctx.content_rect().height() - 190.0).max(160.0);
                    egui::ScrollArea::vertical()
                        .max_height(h)
                        .min_scrolled_height(h)
                        .auto_shrink([true, false])
                        .show(ui, |ui| shortcuts_table(ui, p));
                });
            if !open || ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
                keep = None;
            }
        }
        Modal::MacroRepeat { times, to_end } => {
            let mut run: Option<Repeat> = None;
            let mut cancel = false;
            egui::Window::new(t!("dialog.macro_run.title"))
                .collapsible(false)
                .resizable(false)
                .anchor(Align2::CENTER_CENTER, [0.0, 0.0])
                .show(&ctx, |ui| {
                    ui.horizontal(|ui| {
                        ui.label(t!("dialog.macro_run.times"));
                        let r = ui.add(egui::TextEdit::singleline(times).desired_width(70.0));
                        if r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                            run = Some(Repeat::Times(times.trim().parse().unwrap_or(1)));
                        }
                    });
                    ui.checkbox(to_end, t!("dialog.macro_run.to_end"));
                    ui.add_space(6.0);
                    ui.horizontal(|ui| {
                        if ui
                            .add(
                                egui::Button::new(RichText::new(t!("button.run")).color(p.accent_ink))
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
                        if ui.add(egui::Button::new(t!("button.cancel")).min_size(vec2(90.0, 30.0))).clicked() {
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
            egui::Window::new(t!("dialog.macro_save.title"))
                .collapsible(false)
                .resizable(false)
                .anchor(Align2::CENTER_CENTER, [0.0, 0.0])
                .open(&mut open)
                .show(&ctx, |ui| {
                    ui.label(RichText::new(t!("dialog.macro_save.name")).color(p.muted));
                    let r = ui.add(egui::TextEdit::singleline(name).desired_width(240.0));
                    r.request_focus();
                    if r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                        save = true;
                    }
                    ui.add_space(6.0);
                    if ui
                        .add(
                            egui::Button::new(RichText::new(t!("button.save")).color(p.accent_ink))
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
        Modal::ConfirmOverwriteSide(id, right, read_only) => {
            let (id, right, read_only) = (*id, *right, *read_only);
            let mut act = None;
            egui::Window::new(t!("dialog.unsaved.title"))
                .collapsible(false)
                .resizable(false)
                .anchor(Align2::CENTER_CENTER, [0.0, 0.0])
                .show(&ctx, |ui| {
                    ui.label(if read_only { t!("notice.save_read_only") } else { t!("notice.save_changed") });
                    ui.add_space(8.0);
                    ui.horizontal(|ui| {
                        let go = if read_only { t!("button.overwrite_anyway") } else { t!("button.overwrite") };
                        if ui
                            .add(
                                egui::Button::new(RichText::new(go).color(p.accent_ink))
                                    .fill(p.bad)
                                    .min_size(vec2(130.0, 30.0)),
                            )
                            .clicked()
                        {
                            act = Some(true);
                        }
                        if ui.add(egui::Button::new(t!("button.cancel")).min_size(vec2(90.0, 30.0))).clicked()
                            || ui.input(|i| i.key_pressed(egui::Key::Escape))
                        {
                            act = Some(false);
                        }
                    });
                });
            if let Some(go) = act {
                keep = None;
                if go && let Some(i) = app.tabs.iter().position(|t| t.id == id) {
                    app.save_diff_side(i, right, true);
                }
            }
        }
        Modal::ConfirmCloseDiff(id) => {
            let id = *id;
            let mut act = 2u8;
            egui::Window::new(t!("dialog.unsaved.title"))
                .collapsible(false)
                .resizable(false)
                .anchor(Align2::CENTER_CENTER, [0.0, 0.0])
                .show(&ctx, |ui| {
                    ui.label(t!("dialog.diff_unsaved.body"));
                    ui.add_space(8.0);
                    ui.horizontal(|ui| {
                        if ui
                            .add(
                                egui::Button::new(RichText::new(t!("dialog.diff_unsaved.discard")).color(p.accent_ink))
                                    .fill(p.bad)
                                    .min_size(vec2(130.0, 30.0)),
                            )
                            .clicked()
                        {
                            act = 0;
                        }
                        if ui
                            .add(egui::Button::new(t!("dialog.diff_unsaved.keep")).min_size(vec2(110.0, 30.0)))
                            .clicked()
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
                    app.toast = Some((
                        r.map(|r| t!("cli.msg.desktop_wrote", count = r.files.len())).unwrap_or_else(|e| e),
                        std::time::Instant::now(),
                    ));
                }
            }
            egui::Window::new(t!("dialog.prefs.title"))
                .collapsible(false)
                .resizable(false)
                .anchor(Align2::CENTER_CENTER, [0.0, 0.0])
                .open(&mut open)
                .show(&ctx, |ui| {
                    egui::Grid::new("prefs").num_columns(2).spacing([16.0, 10.0]).show(ui, |ui| {
                        ui.label(t!("settings.language"));
                        language_picker(ui, &mut app.settings.language);
                        ui.end_row();
                        if let Some(by) = crate::i18n::forced_by() {
                            ui.label("");
                            ui.vertical(|ui| {
                                ui.set_max_width(280.0);
                                ui.label(RichText::new(t!("settings.language.forced", by = by)).small().color(p.muted));
                            });
                            ui.end_row();
                        }
                        ui.label(t!("settings.text_size"));
                        ui.add(egui::Slider::new(&mut app.settings.font_size, 9.0..=32.0));
                        ui.end_row();
                        ui.label(t!("settings.tab_width"));
                        ui.add(egui::Slider::new(&mut app.settings.tab_width, 1..=8));
                        ui.end_row();
                        ui.label(t!("settings.indent_with"));
                        ui.horizontal(|ui| {
                            ui.radio_value(&mut app.settings.use_tabs, false, t!("settings.indent_spaces"));
                            ui.radio_value(&mut app.settings.use_tabs, true, t!("settings.indent_tabs"));
                        });
                        ui.end_row();
                        ui.label(t!("settings.auto_indent"));
                        ui.checkbox(&mut app.settings.auto_indent, "");
                        ui.end_row();
                        ui.label(t!("settings.restore_session"));
                        ui.checkbox(&mut app.settings.restore_session, t!("settings.restore_session.hint"));
                        ui.end_row();
                        ui.label(t!("settings.large_file_from"));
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
            egui::Window::new(t!("dialog.about.title"))
                .collapsible(false)
                .resizable(false)
                .anchor(Align2::CENTER_CENTER, [0.0, 0.0])
                .open(&mut open)
                .show(&ctx, |ui| {
                    ui.label(RichText::new("axross notepad").size(20.0));
                    ui.label(
                        RichText::new(t!("dialog.about.version", version = env!("CARGO_PKG_VERSION"))).color(p.muted),
                    );
                    ui.add_space(6.0);
                    ui.label(t!("dialog.about.blurb"));
                    ui.label(RichText::new("Apache-2.0").color(p.muted));
                    ui.hyperlink_to("github.com/c0decave/axross-notepad", env!("CARGO_PKG_REPOSITORY"));
                    ui.separator();
                    if app.updater.settings_section(ui, &mut app.settings.update_mode) {
                        let _ = app.store.save_settings(&app.settings);
                    }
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

/// The language list of the settings: "System" (the language the system has) and the four languages.
fn language_picker(ui: &mut Ui, setting: &mut String) {
    let shown = match crate::i18n::Lang::from_tag(setting) {
        Some(l) if setting != "auto" => l.native_name().to_string(),
        _ => t!("settings.language.auto"),
    };
    egui::ComboBox::from_id_salt("language").selected_text(shown).show_ui(ui, |ui| {
        if ui.selectable_label(setting == "auto", t!("settings.language.auto")).clicked() {
            *setting = "auto".into();
            crate::apply_language("auto");
        }
        for l in crate::i18n::Lang::ALL {
            if ui.selectable_label(setting == l.code(), l.native_name()).clicked() {
                *setting = l.code().into();
                crate::apply_language(l.code());
            }
        }
    });
}

/// The shortcut reference of the Help menu: the keys on the left (the names of keys are the same in
/// every language), what they do on the right.
fn shortcuts_table(ui: &mut Ui, p: &theme::Palette) {
    let sections: Vec<(String, Vec<(String, String)>)> = {
        vec![
            (
                t!("shortcuts.file.title"),
                vec![
                    ("Ctrl+N / Ctrl+O".to_string(), t!("shortcuts.file.new_open")),
                    ("Ctrl+S / Ctrl+Shift+S".to_string(), t!("shortcuts.file.save")),
                    ("Ctrl+W".to_string(), t!("shortcuts.file.close")),
                    ("Ctrl+Q".to_string(), t!("shortcuts.file.quit")),
                    ("Ctrl+Tab / Ctrl+Shift+Tab".to_string(), t!("shortcuts.file.switch")),
                    ("Ctrl+G".to_string(), t!("shortcuts.file.goto")),
                ],
            ),
            (
                t!("shortcuts.edit.title"),
                vec![
                    ("Ctrl+Z / Ctrl+Y".to_string(), t!("shortcuts.edit.undo")),
                    ("Ctrl+Shift+D".to_string(), t!("shortcuts.edit.duplicate")),
                    ("Ctrl+Shift+K".to_string(), t!("shortcuts.edit.delete")),
                    ("Ctrl+Shift+Up / Down".to_string(), t!("shortcuts.edit.move")),
                    ("Ctrl+/".to_string(), t!("shortcuts.edit.comment")),
                    ("Tab / Shift+Tab".to_string(), t!("shortcuts.edit.indent")),
                    ("Ctrl++ / Ctrl+- / Ctrl+0".to_string(), t!("shortcuts.edit.size")),
                ],
            ),
            (
                t!("shortcuts.cursors.title"),
                vec![
                    (t!("shortcuts.cursors.key_click"), t!("shortcuts.cursors.add")),
                    ("Ctrl+D".to_string(), t!("shortcuts.cursors.next")),
                    ("Ctrl+Shift+L".to_string(), t!("shortcuts.cursors.all")),
                    ("Ctrl+Shift+Alt+Up / Down".to_string(), t!("shortcuts.cursors.above_below")),
                    (t!("shortcuts.cursors.key_column"), t!("shortcuts.cursors.column")),
                    (t!("shortcuts.cursors.key_arrows"), t!("shortcuts.cursors.column_keys")),
                    ("Esc".to_string(), t!("shortcuts.cursors.single")),
                ],
            ),
            (
                t!("shortcuts.search.title"),
                vec![
                    ("Ctrl+F / Ctrl+H".to_string(), t!("shortcuts.search.find_replace")),
                    ("F3 / Shift+F3".to_string(), t!("shortcuts.search.next")),
                    ("Ctrl+Shift+F".to_string(), t!("shortcuts.search.in_files")),
                    ("Ctrl+M / Ctrl+Shift+M".to_string(), t!("shortcuts.search.marks")),
                    ("Ctrl+F2 / F2 / Shift+F2".to_string(), t!("shortcuts.search.bookmark")),
                    ("Ctrl+Shift+F2".to_string(), t!("shortcuts.search.clear_bookmarks")),
                ],
            ),
            (
                t!("shortcuts.view.title"),
                vec![
                    ("Alt+0 / Alt+Shift+0".to_string(), t!("shortcuts.view.fold")),
                    ("Ctrl+\\".to_string(), t!("shortcuts.view.split")),
                    ("F1".to_string(), t!("shortcuts.view.list")),
                ],
            ),
            (
                t!("shortcuts.macro.title"),
                vec![
                    ("Ctrl+Shift+R".to_string(), t!("shortcuts.macro.record")),
                    ("Ctrl+Shift+P".to_string(), t!("shortcuts.macro.play")),
                    ("Esc".to_string(), t!("shortcuts.macro.stop")),
                    ("Alt+Down / Alt+Up".to_string(), t!("shortcuts.macro.diff_step")),
                ],
            ),
        ]
    };
    egui::Grid::new("shortcuts").num_columns(2).spacing([28.0, 4.0]).show(ui, |ui| {
        for (title, rows) in &sections {
            ui.label(RichText::new(title).strong().color(p.accent));
            ui.label("");
            ui.end_row();
            for (k, d) in rows {
                ui.label(RichText::new(k).monospace().size(12.5).color(p.ink));
                ui.label(RichText::new(d).size(13.0).color(p.ink2));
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
