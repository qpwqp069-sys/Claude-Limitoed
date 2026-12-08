//! Вкладки интерфейса «Claude-Limitoed»: без удержания мьютекса во время отрисовки и диалогов.

use super::theme::{accent_btn, card_frame, danger_btn, list_frame, meter_color, soft_btn, HubPalette};
use super::{apply_theme_visuals, CaptureTarget, MascotHubApp};
use crate::assets::SkinId;
use crate::cleaner::{
    desktop_reports_dir, execute_clean, export_cleanup_lists, list_mounted_drives,
    start_background_temp_scan, CleanCategory,
};
use crate::config::{
    is_windows_autostart_enabled, save_settings, set_windows_autostart_enabled,
};
use crate::persona::{
    custom_dialogues_path, load_custom_category_lines, save_custom_category_lines,
    CUSTOM_CATEGORIES,
};
use crate::shared::{format_size, open_shell_command, HubCommand, WM_SYNC_SETTINGS};
use crate::timers::MAX_ACTIVE_TIMERS;
use eframe::egui::{self, RichText, Rounding, Stroke, Vec2};
use std::sync::atomic::Ordering;
use std::sync::Arc;

impl MascotHubApp {
    pub(super) fn draw_mascot_tab(&mut self, ui: &mut egui::Ui, p: &HubPalette) {
        let (
            cur_skin,
            mut scale,
            mut opacity,
            mut always_on_top,
            mut walk_enabled,
            mut auto_stealth,
            mut random_skin,
            mut app_react,
            mut ctx_react,
            mut ambient,
            mut chatter_level,
            windows,
            dock_text,
        ) = {
            let st = self.shared.lock().unwrap();
            (
                SkinId::from_str(&st.settings.skin),
                st.settings.scale,
                st.settings.opacity,
                st.settings.always_on_top,
                st.settings.walk_enabled,
                st.settings.auto_stealth_enabled,
                st.settings.random_skin_on_open,
                st.settings.app_reactions_enabled,
                st.settings.context_reactions_enabled,
                st.settings.ambient_chatter_enabled,
                st.settings.chatter_level.clone(),
                st.open_windows.clone(),
                st.dock_status_text(),
            )
        };

        egui::ScrollArea::vertical().show(ui, |ui| {
            ui.label(
                RichText::new("Профессия и характер лимитоеда")
                    .size(14.5)
                    .strong()
                    .color(p.gold),
            );
            ui.add_space(6.0);

            let mut clicked_skin: Option<SkinId> = None;
            ui.horizontal(|ui| {
                for &skin in SkinId::ALL {
                    let selected = cur_skin == skin;
                    let fill = if selected {
                        p.selected_skin_bg
                    } else {
                        p.bg_card
                    };
                    let stroke = Stroke::new(
                        2.0_f32,
                        if selected { p.accent } else { p.border_soft },
                    );
                    let resp = egui::Frame::none()
                        .fill(fill)
                        .stroke(stroke)
                        .rounding(Rounding::same(12.0_f32))
                        .inner_margin(egui::Margin::same(8.0_f32))
                        .show(ui, |ui| {
                            ui.set_width(136.0);
                            ui.set_height(132.0);
                            ui.vertical_centered(|ui| {
                                if let Some(tex) = self.textures.get(&skin) {
                                    let sz = tex.size_vec2();
                                    let sc = (68.0 / sz.y).min(96.0 / sz.x);
                                    ui.image(egui::load::SizedTexture::new(tex.id(), sz * sc));
                                }
                                ui.add_space(4.0);
                                ui.label(
                                    RichText::new(skin.display_name())
                                        .strong()
                                        .size(13.0)
                                        .color(if selected { p.accent } else { p.text_main }),
                                );
                                ui.label(
                                    RichText::new(skin.role_badge())
                                        .size(10.0)
                                        .color(p.text_muted),
                                );
                            });
                        });
                    if resp.response.interact(egui::Sense::click()).clicked() {
                        clicked_skin = Some(skin);
                    }
                }
            });
            if let Some(sk) = clicked_skin {
                self.shared
                    .lock()
                    .unwrap()
                    .send_command(HubCommand::SelectSkin(sk));
            }

            ui.add_space(8.0);

            // Карточка характера и реакций
            card_frame(p).show(ui, |ui| {
                ui.label(
                    RichText::new("💬 Живой характер и реакции")
                        .size(13.0)
                        .strong()
                        .color(p.gold),
                );
                ui.add_space(4.0);
                let mut changed = false;
                changed |= ui
                    .checkbox(
                        &mut app_react,
                        "Замечать запускаемые программы (Steam, Hiro VPN, Spotify, OBS, монтажки, браузер, чаты, ИИ)",
                    )
                    .changed();
                changed |= ui
                    .checkbox(
                        &mut ctx_react,
                        "Реакции на установщики (Curious) и окна паролей (Рыцарь Guard)",
                    )
                    .changed();
                changed |= ui
                    .checkbox(
                        &mut ambient,
                        "Редкие реплики вслух и ночные напоминания, когда тихо",
                    )
                    .changed();
                changed |= ui
                    .checkbox(
                        &mut auto_stealth,
                        "🥷 Авто-стелс в полноэкранных играх и во время записи OBS",
                    )
                    .changed();

                ui.horizontal(|ui| {
                    ui.label("Болтливость:");
                    for (val, lbl) in [
                        ("quiet", "🤫 Спокойный"),
                        ("normal", "🙂 Обычный"),
                        ("lively", "🔥 Живой"),
                    ] {
                        if ui
                            .selectable_label(chatter_level == val, lbl)
                            .clicked()
                        {
                            chatter_level = val.to_string();
                            changed = true;
                        }
                    }
                });

                if changed {
                    let mut st = self.shared.lock().unwrap();
                    st.settings.app_reactions_enabled = app_react;
                    st.settings.context_reactions_enabled = ctx_react;
                    st.settings.ambient_chatter_enabled = ambient;
                    st.settings.auto_stealth_enabled = auto_stealth;
                    st.settings.chatter_level = chatter_level;
                    save_settings(&st.settings);
                    st.notify_main(WM_SYNC_SETTINGS);
                }

                ui.add_space(4.0);
                ui.label(
                    RichText::new(
                        "Подсказка: погладь лимитоеда прямо на рабочем столе (поводи курсором туда-сюда) или тапай по нему — он по-разному реагирует и комментирует открытые программы.",
                    )
                    .size(11.5)
                    .color(p.text_muted),
                );
            });

            ui.add_space(8.0);

            // Редактор своих фраз / локальных мемов
            card_frame(p).show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label(RichText::new("✏ Свои фразы и мемы").strong().color(p.gold));
                    let prev_idx = self.custom_cat_idx;
                    let cur_label = CUSTOM_CATEGORIES
                        .get(self.custom_cat_idx)
                        .map(|(_, l)| *l)
                        .unwrap_or("Выбери...");
                    egui::ComboBox::from_id_salt("custom_phrase_cat")
                        .selected_text(cur_label)
                        .show_ui(ui, |ui| {
                            for (idx, (_, lbl)) in CUSTOM_CATEGORIES.iter().enumerate() {
                                ui.selectable_value(&mut self.custom_cat_idx, idx, *lbl);
                            }
                        });
                    if self.custom_cat_idx != prev_idx {
                        let cat_key = CUSTOM_CATEGORIES[self.custom_cat_idx].0;
                        self.custom_lines_draft = load_custom_category_lines(cat_key).join("\n");
                        self.custom_save_note.clear();
                    }
                });
                ui.add_space(4.0);
                ui.add(
                    egui::TextEdit::multiline(&mut self.custom_lines_draft)
                        .hint_text("Добавь свои фразы (1 строка = 1 реплика), они смешаются с основным характером...")
                        .desired_rows(3)
                        .desired_width(ui.available_width()),
                );
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    if ui.add(accent_btn(p, "💾 Сохранить и научить")).clicked() {
                        let cat_key = CUSTOM_CATEGORIES[self.custom_cat_idx].0;
                        let lines: Vec<String> = self
                            .custom_lines_draft
                            .lines()
                            .map(|l| l.trim().to_string())
                            .filter(|l| !l.is_empty())
                            .collect();
                        match save_custom_category_lines(cat_key, lines) {
                            Ok(cnt) => {
                                self.custom_save_note = if cnt == 0 {
                                    "Очищено — используются базовые реплики.".to_string()
                                } else {
                                    format!("✔ Запомнил {} шт.!", cnt)
                                };
                                let mut st = self.shared.lock().unwrap();
                                st.push_log(&format!("Обновлены свои фразы ({})", cat_key));
                                st.send_command(HubCommand::ReloadPersona(cat_key.to_string()));
                            }
                            Err(err) => {
                                self.custom_save_note = err;
                            }
                        }
                    }
                    if ui
                        .add(soft_btn(p, "📂 Папка config"))
                        .on_hover_text("Открыть папку с dialogues.json")
                        .clicked()
                    {
                        if let Some(dir) = custom_dialogues_path().parent() {
                            let _ = std::fs::create_dir_all(dir);
                            let _ = open_shell_command(
                                "explorer.exe",
                                Some(&dir.to_string_lossy()),
                            );
                        }
                    }
                    if !self.custom_save_note.is_empty() {
                        ui.label(RichText::new(&self.custom_save_note).size(11.5).color(p.mint));
                    }
                });
            });

            ui.add_space(8.0);

            // Размер и поведение
            card_frame(p).show(ui, |ui| {
                let mut changed = false;
                let mut scale_changed = false;

                ui.horizontal(|ui| {
                    ui.label("Размер:");
                    if ui
                        .add(egui::Slider::new(&mut scale, 0.35..=1.80).fixed_decimals(2))
                        .changed()
                    {
                        changed = true;
                        scale_changed = true;
                    }
                    for (lbl, val) in [("Мини", 0.48_f32), ("Норм", 0.62_f32), ("Крупный", 0.90_f32)] {
                        if ui.add(soft_btn(p, lbl)).clicked() {
                            scale = val;
                            changed = true;
                            scale_changed = true;
                        }
                    }
                });

                ui.horizontal(|ui| {
                    ui.label("Прозрачность:");
                    if ui
                        .add(egui::Slider::new(&mut opacity, 0.30..=1.0).fixed_decimals(2))
                        .changed()
                    {
                        changed = true;
                        scale_changed = true;
                    }
                });

                ui.horizontal_wrapped(|ui| {
                    changed |= ui.checkbox(&mut always_on_top, "Поверх всех окон").changed();
                    changed |= ui.checkbox(&mut walk_enabled, "Самостоятельные прогулки").changed();
                    changed |= ui
                        .checkbox(&mut random_skin, "Случайная профессия при старте")
                        .changed();
                });

                if changed {
                    let mut st = self.shared.lock().unwrap();
                    st.settings.scale = scale;
                    st.settings.opacity = opacity;
                    st.settings.always_on_top = always_on_top;
                    st.settings.walk_enabled = walk_enabled;
                    st.settings.random_skin_on_open = random_skin;
                    save_settings(&st.settings);
                    if scale_changed {
                        st.send_command(HubCommand::RefreshOverlayAppearance);
                    } else {
                        st.notify_main(WM_SYNC_SETTINGS);
                    }
                }
            });

            ui.add_space(8.0);

            // Посадка на окно
            card_frame(p).show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label(RichText::new("🪟 Посадка на окно:").strong().color(p.gold));
                    ui.label(RichText::new(&dock_text).color(p.mint).size(11.5));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui.add(soft_btn(p, "🔄")).on_hover_text("Обновить окна").clicked() {
                            self.shared
                                .lock()
                                .unwrap()
                                .send_command(HubCommand::RefreshOpenWindows);
                        }
                        if ui.add(soft_btn(p, "🚶 Слезть")).clicked() {
                            self.shared
                                .lock()
                                .unwrap()
                                .send_command(HubCommand::LeaveWindow);
                        }
                        if ui.add(soft_btn(p, "⚡ На активное")).clicked() {
                            self.shared
                                .lock()
                                .unwrap()
                                .send_command(HubCommand::EnableActiveDock);
                        }
                    });
                });
                ui.add_space(4.0);
                list_frame(p).show(ui, |ui| {
                    egui::ScrollArea::vertical().max_height(115.0).show(ui, |ui| {
                        if windows.is_empty() {
                            ui.label(
                                RichText::new("Окна не найдены — нажмите 🔄").color(p.text_muted),
                            );
                        }
                        for w in &windows {
                            let selected = self.selected_window_hwnd == Some(w.hwnd);
                            let resp = ui.selectable_label(selected, &w.title);
                            if resp.clicked() {
                                self.selected_window_hwnd = Some(w.hwnd);
                            }
                            if resp.double_clicked() {
                                self.shared.lock().unwrap().send_command(
                                    HubCommand::SeatOnWindow(w.hwnd, w.title.clone()),
                                );
                            }
                        }
                    });
                });
                if let Some(hwnd) = self.selected_window_hwnd {
                    ui.add_space(4.0);
                    if ui.add(accent_btn(p, "Посадить на выбранное окно")).clicked() {
                        if let Some(w) = windows.iter().find(|w| w.hwnd == hwnd) {
                            self.shared.lock().unwrap().send_command(
                                HubCommand::SeatOnWindow(w.hwnd, w.title.clone()),
                            );
                        }
                    }
                }
            });
        });
    }

    pub(super) fn draw_timers_tab(&mut self, ui: &mut egui::Ui, p: &HubPalette) {
        ui.label(
            RichText::new("Именные таймеры (1–3 одновременно) + прыжок по окончании")
                .size(14.5)
                .strong()
                .color(p.gold),
        );
        ui.add_space(6.0);

        let (active_timers, mut show_timer_hud) = {
            let st = self.shared.lock().unwrap();
            (st.timers.timers.clone(), st.settings.show_timer_hud)
        };

        card_frame(p).show(ui, |ui| {
            ui.label(RichText::new("Создать таймер").strong().color(p.text_main));
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                ui.label("Задача:");
                ui.add(
                    egui::TextEdit::singleline(&mut self.timer_name_draft)
                        .hint_text("Учёба, Покушац, Фокус...")
                        .desired_width(210.0),
                );
                ui.label("Мин:");
                ui.add(egui::DragValue::new(&mut self.timer_mins_draft).range(0..=360));
                ui.label("Сек:");
                ui.add(egui::DragValue::new(&mut self.timer_secs_draft).range(0..=59));

                let can_add = active_timers.len() < MAX_ACTIVE_TIMERS;
                if ui
                    .add_enabled(can_add, accent_btn(p, "▶ Запустить"))
                    .clicked()
                {
                    let total_secs =
                        (self.timer_mins_draft as u64) * 60 + (self.timer_secs_draft as u64);
                    if total_secs == 0 {
                        self.timer_err_note = "Укажите время больше 0 секунд.".to_string();
                    } else {
                        let label = self.timer_name_draft.clone();
                        let res = {
                            let mut st = self.shared.lock().unwrap();
                            let r = st.timers.add_timer(&label, total_secs);
                            if let Ok(ref t) = r {
                                st.push_log(&format!(
                                    "Запущен таймер «{}» ({})",
                                    t.label,
                                    t.formatted_remaining()
                                ));
                                st.send_command(HubCommand::TimerStarted(
                                    t.label.clone(),
                                    total_secs,
                                ));
                            }
                            r
                        };
                        match res {
                            Ok(_) => self.timer_err_note.clear(),
                            Err(e) => self.timer_err_note = e,
                        }
                    }
                }
            });

            ui.add_space(4.0);
            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new("Быстрые шаблоны:").size(11.0).color(p.text_muted));
                for (name, mins) in [
                    ("📚 Учёба 25м", ("Учёба", 25u32)),
                    ("🍽 Покушац 15м", ("Покушац", 15u32)),
                    ("☕ Перерыв 5м", ("Перерыв", 5u32)),
                    ("💻 Спринт 45м", ("Код-спринт", 45u32)),
                ] {
                    if ui.add(soft_btn(p, name)).clicked() {
                        self.timer_name_draft = mins.0.to_string();
                        if mins.1 == 0 {
                            self.timer_mins_draft = 0;
                            self.timer_secs_draft = 5;
                        } else {
                            self.timer_mins_draft = mins.1;
                            self.timer_secs_draft = 0;
                        }
                    }
                }
            });

            if !self.timer_err_note.is_empty() {
                ui.label(RichText::new(&self.timer_err_note).color(p.pink_warn).size(11.5));
            }
            ui.add_space(4.0);
            if ui
                .checkbox(
                    &mut show_timer_hud,
                    "⏱ Показывать отсчёт активных таймеров прямо над лимитоедом",
                )
                .changed()
            {
                let mut st = self.shared.lock().unwrap();
                st.settings.show_timer_hud = show_timer_hud;
                save_settings(&st.settings);
                st.notify_main(WM_SYNC_SETTINGS);
            }
        });

        ui.add_space(8.0);
        ui.label(
            RichText::new(format!(
                "Активные таймеры ({} / {})",
                active_timers.len(),
                MAX_ACTIVE_TIMERS
            ))
            .strong()
            .color(p.gold),
        );
        ui.add_space(4.0);

        list_frame(p).show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            if active_timers.is_empty() {
                ui.label(
                    RichText::new("Пока таймеров нет. Введи название выше — по окончании лимитоед подпрыгнет и напомнит!")
                        .color(p.text_muted),
                );
            } else {
                for t in &active_timers {
                    card_frame(p).show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.label(
                                RichText::new(format!("⏰ {}", t.label))
                                    .size(14.0)
                                    .strong()
                                    .color(p.text_main),
                            );
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                if ui.add(danger_btn(p, "✕")).clicked() {
                                    let mut st = self.shared.lock().unwrap();
                                    st.timers.remove_timer(t.id);
                                    st.push_log(&format!("Таймер «{}» удалён", t.label));
                                }
                                if ui.add(soft_btn(p, "+5м")).clicked() {
                                    self.shared.lock().unwrap().timers.add_seconds(t.id, 300);
                                }
                                let p_lbl = if t.paused { "▶" } else { "⏸" };
                                if ui.add(soft_btn(p, p_lbl)).clicked() {
                                    self.shared.lock().unwrap().timers.toggle_pause(t.id);
                                }
                                let state_txt = if t.paused { " (пауза)" } else { "" };
                                ui.label(
                                    RichText::new(format!(
                                        "{}{}",
                                        t.formatted_remaining(),
                                        state_txt
                                    ))
                                    .size(15.0)
                                    .strong()
                                    .color(if t.paused { p.text_muted } else { p.mint }),
                                );
                            });
                        });
                        ui.add_space(4.0);
                        ui.add(
                            egui::ProgressBar::new(t.progress())
                                .desired_height(8.0)
                                .fill(p.accent),
                        );
                    });
                    ui.add_space(4.0);
                }
            }
        });
    }

    pub(super) fn draw_cleaner_tab(&mut self, ui: &mut egui::Ui, p: &HubPalette) {
        ui.label(
            RichText::new("Очистка дисков, TEMP и ненужных кэшей")
                .size(14.5)
                .strong()
                .color(p.gold),
        );
        ui.label(
            RichText::new("Можно перетащить папку или диск прямо на лимитоеда, либо выбрать ниже:")
                .size(11.5)
                .color(p.text_muted),
        );
        ui.add_space(6.0);

        let (drives, is_scanning, cancel_arc, mut auto_exp, report_snap) = {
            let st = self.shared.lock().unwrap();
            (
                st.cleaner_drives.clone(),
                st.scan_report.is_scanning,
                Arc::clone(&st.scan_cancel),
                st.settings.auto_export_clean_lists,
                st.scan_report.clone(),
            )
        };

        card_frame(p).show(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                if ui
                    .add_enabled(!is_scanning, accent_btn(p, "⚡ Быстрая очистка TEMP"))
                    .clicked()
                {
                    self.confirm_perm_delete = false;
                    start_background_temp_scan(Arc::clone(&self.shared));
                }
                for d in &drives {
                    let lbl = format!(
                        "💾 {} ({:.0}% • своб. {})",
                        d.mount.trim_end_matches('\\'),
                        d.used_pct,
                        format_size(d.free_bytes)
                    );
                    let tip = format!(
                        "{}\nЗанято {} из {}",
                        d.name,
                        format_size(d.used_bytes),
                        format_size(d.total_bytes)
                    );
                    if ui
                        .add_enabled(!is_scanning, soft_btn(p, &lbl))
                        .on_hover_text(tip)
                        .clicked()
                    {
                        self.confirm_perm_delete = false;
                        self.shared
                            .lock()
                            .unwrap()
                            .send_command(HubCommand::StartScan(d.mount.clone()));
                    }
                }
            });
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                if ui
                    .add_enabled(!is_scanning, soft_btn(p, "📂 Выбрать папку..."))
                    .clicked()
                {
                    if let Some(folder) = rfd::FileDialog::new().pick_folder() {
                        self.confirm_perm_delete = false;
                        self.shared.lock().unwrap().send_command(HubCommand::StartScan(
                            folder.to_string_lossy().to_string(),
                        ));
                    }
                }
                if is_scanning {
                    if ui.add(danger_btn(p, "✖ Стоп")).clicked() {
                        cancel_arc.store(true, Ordering::Relaxed);
                    }
                } else if ui.add(soft_btn(p, "🔄 Обновить диски")).clicked() {
                    self.shared.lock().unwrap().cleaner_drives = list_mounted_drives();
                }
                if ui.add(soft_btn(p, "📁 Папка списков")).clicked() {
                    let base = desktop_reports_dir();
                    let _ = std::fs::create_dir_all(&base);
                    let _ = open_shell_command("explorer.exe", Some(&base.to_string_lossy()));
                }
            });
            if ui
                .checkbox(
                    &mut auto_exp,
                    "📄 Авто-сохранять отчёт («Можно удалять» / «Нежелательно» для ИИ) на Рабочий стол",
                )
                .changed()
            {
                let mut st = self.shared.lock().unwrap();
                st.settings.auto_export_clean_lists = auto_exp;
                save_settings(&st.settings);
            }
        });

        ui.add_space(6.0);

        if report_snap.is_scanning {
            egui::Frame::none()
                .fill(p.bg_card)
                .stroke(Stroke::new(1.0_f32, p.accent))
                .rounding(Rounding::same(10.0_f32))
                .inner_margin(egui::Margin::same(10.0_f32))
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.spinner();
                        ui.label(
                            RichText::new(format!("Анализирую: {}", report_snap.target_path))
                                .color(p.gold)
                                .strong(),
                        );
                    });
                    ui.label(format!(
                        "Проверено: {} файлов • {} папок • объём {}",
                        report_snap.files_scanned,
                        report_snap.dirs_scanned,
                        format_size(report_snap.scanned_bytes)
                    ));
                });
            ui.ctx()
                .request_repaint_after(std::time::Duration::from_millis(120));
            return;
        }

        if !report_snap.has_results {
            list_frame(p).show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                ui.label(
                    RichText::new("Пока ничего не просканировано.")
                        .color(p.text_main)
                        .strong(),
                );
                ui.label(
                    RichText::new("Нажмите «Быстрая очистка TEMP», выберите диск или перетащите папку прямо на лимитоеда.")
                        .color(p.text_muted),
                );
            });
            return;
        }

        card_frame(p).show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(format!("📍 {}", report_snap.target_path))
                        .color(p.gold)
                        .strong(),
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.label(
                        RichText::new(format!(
                            "{} ф. • {}",
                            report_snap.files_scanned,
                            format_size(report_snap.scanned_bytes)
                        ))
                        .size(11.5)
                        .color(p.text_muted),
                    );
                });
            });
            ui.label(RichText::new(&report_snap.health_verdict).size(12.0));

            if report_snap.disk_total_bytes > 0 {
                let frac = (report_snap.disk_used_bytes as f32
                    / report_snap.disk_total_bytes as f32)
                    .clamp(0.0, 1.0);
                ui.add(
                    egui::ProgressBar::new(frac)
                        .text(format!(
                            "Занято {} из {} (свободно {})",
                            format_size(report_snap.disk_used_bytes),
                            format_size(report_snap.disk_total_bytes),
                            format_size(report_snap.disk_free_bytes)
                        ))
                        .fill(if frac > 0.88 {
                            p.danger_border
                        } else {
                            p.accent
                        }),
                );
            }

            if !report_snap.top_folders.is_empty() {
                ui.horizontal_wrapped(|ui| {
                    ui.label(RichText::new("Топ папок:").size(11.0).color(p.text_muted));
                    for (name, sz) in &report_snap.top_folders {
                        ui.label(
                            RichText::new(format!("📁 {}: {}", name, format_size(*sz)))
                                .size(11.0)
                                .color(p.mint),
                        );
                    }
                });
            }

            if !report_snap.last_action_note.is_empty() {
                ui.label(
                    RichText::new(&report_snap.last_action_note)
                        .size(11.5)
                        .color(p.mint)
                        .strong(),
                );
            }
        });

        ui.add_space(5.0);

        ui.horizontal(|ui| {
            let filters = [
                (0usize, "Все"),
                (1, "Мусор / TEMP"),
                (2, "Кэш / Установщики"),
                (3, "Крупные (обзор)"),
            ];
            for (f_idx, f_lbl) in filters {
                let sel = self.cleaner_filter == f_idx;
                let btn = egui::Button::new(
                    RichText::new(f_lbl)
                        .size(11.5)
                        .color(if sel { p.accent_fg } else { p.text_main }),
                )
                .fill(if sel { p.gold } else { p.bg_card })
                .rounding(Rounding::same(8.0_f32));
                if ui.add(btn).clicked() {
                    self.cleaner_filter = f_idx;
                }
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.add(soft_btn(p, "☐ Снять")).clicked() {
                    let mut st = self.shared.lock().unwrap();
                    for it in &mut st.scan_report.items {
                        it.selected = false;
                    }
                    self.confirm_perm_delete = false;
                }
                if ui.add(soft_btn(p, "☑ Весь мусор")).clicked() {
                    let mut st = self.shared.lock().unwrap();
                    for it in &mut st.scan_report.items {
                        it.selected = it.category == CleanCategory::SafeJunk;
                    }
                    self.confirm_perm_delete = false;
                }
            });
        });

        let safety_hint = if self.cleaner_filter == 3 {
            "ℹ Крупные файлы показаны только для оценки места — они не отмечены галочкой, а системные файлы Windows скрыты."
        } else {
            "✓ По умолчанию отмечен только безопасный мусор (TEMP, дампы сбоев, старые логи). Кэш программ и крупные файлы без вашей галочки не трогаются."
        };
        ui.label(RichText::new(safety_hint).size(11.0).color(p.text_muted));
        ui.add_space(4.0);

        let mut toggle_changes: Vec<(usize, bool)> = Vec::new();
        let mut reveal_path: Option<String> = None;

        let list_max_h = (ui.available_height() - 56.0).clamp(135.0, 260.0);
        list_frame(p).show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            egui::ScrollArea::vertical()
                .id_salt("cleaner_items_scroll")
                .max_height(list_max_h)
                .show(ui, |ui| {
                let mut shown = 0usize;
                for (idx, item) in report_snap.items.iter().enumerate() {
                    let pass = match self.cleaner_filter {
                        1 => item.category == CleanCategory::SafeJunk,
                        2 => matches!(
                            item.category,
                            CleanCategory::BuildCache
                                | CleanCategory::InstallerOrArchive
                                | CleanCategory::DuplicateCopy
                        ),
                        3 => item.category == CleanCategory::LargeFile,
                        _ => true,
                    };
                    if !pass {
                        continue;
                    }
                    shown += 1;
                    let mut chk = item.selected;
                    let icon = if item.is_dir { "📁" } else { "📄" };
                    let cat_color = match item.category {
                        CleanCategory::SafeJunk => p.mint,
                        CleanCategory::BuildCache => p.gold,
                        CleanCategory::InstallerOrArchive => p.accent,
                        CleanCategory::DuplicateCopy => p.blue_info,
                        CleanCategory::LargeFile => p.pink_warn,
                    };

                    let row_w = ui.available_width();
                    let left_w = (row_w - 140.0).max(160.0);
                    ui.horizontal(|ui| {
                        if ui.checkbox(&mut chk, "").changed() {
                            toggle_changes.push((idx, chk));
                        }
                        ui.allocate_ui_with_layout(
                            egui::vec2(left_w, 34.0),
                            egui::Layout::top_down(egui::Align::Min),
                            |ui| {
                                ui.horizontal(|ui| {
                                    ui.label(
                                        RichText::new(format!("[{}]", item.category.label()))
                                            .size(10.5)
                                            .color(cat_color),
                                    );
                                    ui.add(
                                        egui::Label::new(
                                            RichText::new(format!("{} {}", icon, item.name))
                                                .color(p.text_main)
                                                .size(12.0),
                                        )
                                        .truncate(),
                                    )
                                    .on_hover_text(format!("{}\n{}", item.path, item.reason));
                                });
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(&item.reason)
                                            .size(10.5)
                                            .color(p.text_muted),
                                    )
                                    .truncate(),
                                );
                            },
                        );
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui
                                .add(soft_btn(p, "📂"))
                                .on_hover_text("Показать в проводнике")
                                .clicked()
                            {
                                reveal_path = Some(item.path.clone());
                            }
                            ui.label(
                                RichText::new(format_size(item.size_bytes))
                                    .size(11.5)
                                    .strong()
                                    .color(p.text_main),
                            );
                        });
                    });
                    ui.add_space(2.0);
                }
                if shown == 0 {
                    ui.label(
                        RichText::new("В этой категории кандидатов нет — чисто!").color(p.text_muted),
                    );
                }
            });
        });

        if !toggle_changes.is_empty() {
            let mut st = self.shared.lock().unwrap();
            for (idx, val) in toggle_changes {
                if let Some(it) = st.scan_report.items.get_mut(idx) {
                    it.selected = val;
                }
            }
            self.confirm_perm_delete = false;
        }
        if let Some(rp) = reveal_path {
            let arg = format!("/select,\"{}\"", rp);
            let _ = open_shell_command("explorer.exe", Some(&arg));
        }

        ui.add_space(6.0);

        let (sel_cnt, sel_bytes) = report_snap.selected_stats();
        ui.horizontal(|ui| {
            let trash_lbl = format!("🧹 В Корзину ({} шт. • {})", sel_cnt, format_size(sel_bytes));
            if ui.add_enabled(sel_cnt > 0, accent_btn(p, &trash_lbl)).clicked() {
                self.confirm_perm_delete = false;
                let items_snapshot = self.shared.lock().unwrap().scan_report.items.clone();
                let (ok, err, freed, errs, removed) = execute_clean(&items_snapshot, false);
                let mut st = self.shared.lock().unwrap();
                st.scan_report.items.retain(|i| !removed.contains(&i.path));
                let note = if err == 0 {
                    format!(
                        "В Корзину отправлено {} шт., освобождено {}!",
                        ok,
                        format_size(freed)
                    )
                } else {
                    format!(
                        "В Корзину: {} шт. ({}), ошибок: {} ({})",
                        ok,
                        format_size(freed),
                        err,
                        errs.first().cloned().unwrap_or_default()
                    )
                };
                st.scan_report.last_action_note = note.clone();
                st.cleaner_drives = list_mounted_drives();
                st.push_log(&format!("[Очистка] {}", note));
                st.send_command(HubCommand::SayMessage(format!(
                    "🧹 Убрал в Корзину {}!",
                    format_size(freed)
                )));
            }

            let perm_lbl = if self.confirm_perm_delete {
                "⚠ ТОЧНО УДАЛИТЬ НАВСЕГДА?"
            } else {
                "🗑 Удалить навсегда"
            };
            if ui.add_enabled(sel_cnt > 0, danger_btn(p, perm_lbl)).clicked() {
                if !self.confirm_perm_delete {
                    self.confirm_perm_delete = true;
                } else {
                    self.confirm_perm_delete = false;
                    let items_snapshot = self.shared.lock().unwrap().scan_report.items.clone();
                    let (ok, err, freed, errs, removed) = execute_clean(&items_snapshot, true);
                    let mut st = self.shared.lock().unwrap();
                    st.scan_report.items.retain(|i| !removed.contains(&i.path));
                    let note = if err == 0 {
                        format!("Удалено безвозвратно: {} шт. ({})", ok, format_size(freed))
                    } else {
                        format!(
                            "Удалено: {} шт. ({}), ошибок: {} ({})",
                            ok,
                            format_size(freed),
                            err,
                            errs.first().cloned().unwrap_or_default()
                        )
                    };
                    st.scan_report.last_action_note = note.clone();
                    st.cleaner_drives = list_mounted_drives();
                    st.push_log(&format!("[Очистка] {}", note));
                    st.send_command(HubCommand::SayMessage(format!(
                        "🗑 Удалил {}!",
                        format_size(freed)
                    )));
                }
            }

            if ui
                .add(soft_btn(p, "📄 Список на Раб. стол"))
                .on_hover_text("Сохранить отчёт и списки на Рабочий стол")
                .clicked()
            {
                let snap = self.shared.lock().unwrap().scan_report.clone();
                match export_cleanup_lists(&snap, None) {
                    Ok(dir) => {
                        let dir_str = dir.to_string_lossy().to_string();
                        {
                            let mut st = self.shared.lock().unwrap();
                            st.scan_report.exported_dir = dir_str.clone();
                            st.scan_report.last_action_note =
                                format!("Списки сохранены: {}", dir_str);
                            st.push_log(&format!("Сохранены списки очистки: {}", dir_str));
                            st.send_command(HubCommand::SayMessage(
                                "📄 Создал папку со списками на Рабочем столе!".to_string(),
                            ));
                        }
                        let _ = open_shell_command("explorer.exe", Some(&dir_str));
                    }
                    Err(e) => {
                        self.shared
                            .lock()
                            .unwrap()
                            .push_log(&format!("Ошибка сохранения списков: {}", e));
                    }
                }
            }
        });
    }

    pub(super) fn draw_system_tab(&mut self, ui: &mut egui::Ui, ctx: &egui::Context, p: &HubPalette) {
        ui.label(
            RichText::new("Монитор CPU / RAM / GPU, страж архивов, хоткеи и журнал")
                .size(14.5)
                .strong()
                .color(p.gold),
        );
        ui.add_space(6.0);

        let (
            stats,
            mut theme,
            mut hk_main,
            mut hk_sit,
            mut hk_hub,
            mut cpu_thr,
            mut ram_thr,
            mut gpu_thr,
            mut disk_thr,
            mut poll_ms,
            mut arch_en,
            mut rustarch_path,
            mut rem_en,
            mut rem_min,
            drives,
            logs,
        ) = {
            let st = self.shared.lock().unwrap();
            (
                st.latest_stats,
                st.settings.theme.clone(),
                st.settings.hotkey.clone(),
                st.settings.hotkey_sit_active.clone(),
                st.settings.hotkey_hub.clone(),
                st.settings.cpu_panic_threshold,
                st.settings.ram_tired_threshold,
                st.settings.gpu_tired_threshold,
                st.settings.disk_tired_threshold,
                st.settings.resource_poll_ms,
                st.settings.archive_watch_enabled,
                st.settings.rustarch_path.clone(),
                st.settings.reminder_enabled,
                st.settings.reminder_interval_min,
                st.cleaner_drives.clone(),
                st.event_log.iter().cloned().collect::<Vec<String>>(),
            )
        };

        let mut picked_rustarch: Option<String> = None;
        let mut settings_dirty = false;
        let mut theme_changed = false;

        egui::ScrollArea::vertical().max_height(460.0).show(ui, |ui| {
            // 1) Живые датчики CPU / RAM / GPU / Диск
            card_frame(p).show(ui, |ui| {
                ui.label(RichText::new("📊 Телеметрия и пороги реакции").strong().color(p.gold));
                ui.add_space(4.0);

                draw_full_sensor_bar(ui, p, "CPU", stats.cpu_percent, &mut cpu_thr, &mut settings_dirty);
                draw_full_sensor_bar(ui, p, "RAM", stats.ram_percent, &mut ram_thr, &mut settings_dirty);
                if stats.gpu_available {
                    draw_full_sensor_bar(ui, p, "GPU", stats.gpu_percent, &mut gpu_thr, &mut settings_dirty);
                } else {
                    ui.horizontal(|ui| {
                        ui.label(RichText::new("GPU: счётчики PDH не обнаружены").color(p.text_muted));
                        ui.label("Порог %");
                        if ui.add(egui::DragValue::new(&mut gpu_thr).range(25.0..=100.0)).changed() {
                            settings_dirty = true;
                        }
                    });
                }
                draw_full_sensor_bar(ui, p, "Диск C:", stats.disk_percent, &mut disk_thr, &mut settings_dirty);

                for d in &drives {
                    let is_sys_c = d.mount.to_lowercase().starts_with("c:");
                    if is_sys_c {
                        continue;
                    }
                    let short = d.mount.trim_end_matches('\\');
                    let label = if d.is_removable {
                        format!("🔌 {}", short)
                    } else {
                        format!("Диск {}", short)
                    };
                    let clamped = d.used_pct.clamp(0.0, 100.0);
                    ui.horizontal(|ui| {
                        ui.add_sized(
                            Vec2::new(66.0, 18.0),
                            egui::Label::new(RichText::new(label).strong().color(p.text_main)),
                        );
                        ui.add(
                            egui::ProgressBar::new(clamped / 100.0)
                                .desired_width((ui.available_width() - 165.0).clamp(160.0, 320.0))
                                .text(format!(
                                    "{:.0}% • своб. {}",
                                    clamped,
                                    format_size(d.free_bytes)
                                ))
                                .fill(meter_color(p, clamped, disk_thr)),
                        );
                        let kind = if d.is_removable { "USB" } else { "Локальный" };
                        ui.label(
                            RichText::new(format!("{} • {}", kind, format_size(d.total_bytes)))
                                .size(11.0)
                                .color(p.text_muted),
                        );
                    });
                }

                ui.horizontal(|ui| {
                    ui.label("Частота опроса (мс):");
                    if ui
                        .add(egui::DragValue::new(&mut poll_ms).range(500..=15000).speed(100.0))
                        .changed()
                    {
                        settings_dirty = true;
                    }
                });
            });

            ui.add_space(6.0);

            // 2) Страж архивов (7-Zip / WinRAR / RustArch)
            card_frame(p).show(ui, |ui| {
                ui.label(RichText::new("🛡 Страж архивов (рыцарь Guard)").strong().color(p.gold));
                ui.add_space(3.0);
                if ui
                    .checkbox(
                        &mut arch_en,
                        "Реагировать на архивы без пароля и неверный пароль в 7-Zip / WinRAR / RustArch",
                    )
                    .changed()
                {
                    settings_dirty = true;
                }
                ui.horizontal(|ui| {
                    ui.label("Путь к RustArch.exe:");
                    if ui
                        .add(
                            egui::TextEdit::singleline(&mut rustarch_path)
                                .desired_width((ui.available_width() - 42.0).max(180.0)),
                        )
                        .changed()
                    {
                        settings_dirty = true;
                    }
                    // Вне мьютекса!
                    if ui.add_sized([32.0, 26.0], soft_btn(p, "📁")).clicked() {
                        if let Some(file_p) = rfd::FileDialog::new().add_filter("EXE", &["exe"]).pick_file()
                        {
                            picked_rustarch = Some(file_p.to_string_lossy().to_string());
                        }
                    }
                });
            });

            ui.add_space(6.0);

            // 3) Автозапуск, тема и хоткеи
            card_frame(p).show(ui, |ui| {
                let mut auto_run = self.autostart_enabled;
                if ui
                    .checkbox(
                        &mut auto_run,
                        "🚀 Запускать Claude-Limitoed автоматически при входе в Windows",
                    )
                    .changed()
                {
                    match set_windows_autostart_enabled(auto_run) {
                        Ok(()) => {
                            self.autostart_enabled = auto_run;
                            let mut st = self.shared.lock().unwrap();
                            st.push_log(if auto_run {
                                "🚀 Автозапуск с Windows включён"
                            } else {
                                "Автозапуск с Windows отключён"
                            });
                        }
                        Err(err) => {
                            self.autostart_enabled = is_windows_autostart_enabled();
                            self.shared
                                .lock()
                                .unwrap()
                                .push_log(&format!("Ошибка автозапуска: {}", err));
                        }
                    }
                }
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    ui.label(RichText::new("🎨 Тема:").strong().color(p.text_main));
                    let prev = theme.clone();
                    ui.radio_value(&mut theme, "dark".to_string(), "🌙 Тёмная");
                    ui.radio_value(&mut theme, "light".to_string(), "☀ Светлая");
                    if theme != prev {
                        theme_changed = true;
                        settings_dirty = true;
                    }
                });

                ui.add_space(4.0);
                ui.label(
                    RichText::new("Горячие клавиши (Esc отменяет ввод, нужен Ctrl/Alt/Shift или F1–F12):")
                        .size(11.0)
                        .color(p.text_muted),
                );
                let mut rows = [
                    ("Показать/скрыть лимитоеда:", CaptureTarget::MainToggle, &mut hk_main),
                    ("Посадить на активное окно:", CaptureTarget::SitActive, &mut hk_sit),
                    ("Открыть Claude-Limitoed:", CaptureTarget::OpenHub, &mut hk_hub),
                ];
                for (lbl, target, val) in &mut rows {
                    ui.horizontal(|ui| {
                        ui.label(*lbl);
                        let is_cap = self.capturing.as_ref() == Some(target);
                        let txt = if is_cap {
                            "🎙 Нажмите клавиши (Esc — отмена)..."
                        } else if val.is_empty() {
                            "Не задано"
                        } else {
                            val.as_str()
                        };
                        if ui.add(soft_btn(p, txt)).clicked() {
                            self.capturing = if is_cap { None } else { Some(target.clone()) };
                        }
                        if ui.add(soft_btn(p, "✕")).clicked() {
                            val.clear();
                            if is_cap {
                                self.capturing = None;
                            }
                            settings_dirty = true;
                        }
                    });
                }

                ui.add_space(4.0);
                if ui
                    .checkbox(&mut rem_en, "Периодические напоминания (фразы ниже)")
                    .changed()
                {
                    settings_dirty = true;
                }
                ui.horizontal(|ui| {
                    ui.label("Интервал (мин):");
                    if ui.add(egui::DragValue::new(&mut rem_min).range(1..=240)).changed() {
                        settings_dirty = true;
                    }
                });
                ui.add(
                    egui::TextEdit::multiline(&mut self.reminders_draft)
                        .desired_rows(3)
                        .desired_width(ui.available_width()),
                );
            });

            ui.add_space(6.0);
            ui.label(RichText::new("Последние события:").color(p.text_muted));
            list_frame(p).show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                if logs.is_empty() {
                    ui.label(RichText::new("Событий пока нет.").color(p.text_muted));
                } else {
                    for line in logs.iter().rev().take(25) {
                        ui.label(RichText::new(line).size(11.5));
                    }
                }
            });
        });

        if let Some(new_ra) = picked_rustarch {
            rustarch_path = new_ra;
            settings_dirty = true;
        }

        if settings_dirty {
            let mut st = self.shared.lock().unwrap();
            st.settings.theme = theme.clone();
            st.settings.hotkey = hk_main;
            st.settings.hotkey_sit_active = hk_sit;
            st.settings.hotkey_hub = hk_hub;
            st.settings.cpu_panic_threshold = cpu_thr;
            st.settings.ram_tired_threshold = ram_thr;
            st.settings.gpu_tired_threshold = gpu_thr;
            st.settings.disk_tired_threshold = disk_thr;
            st.settings.resource_poll_ms = poll_ms;
            st.settings.archive_watch_enabled = arch_en;
            st.settings.rustarch_path = rustarch_path;
            st.settings.reminder_enabled = rem_en;
            st.settings.reminder_interval_min = rem_min;
            save_settings(&st.settings);
            st.notify_main(WM_SYNC_SETTINGS);

            if theme_changed {
                let np = HubPalette::from_theme(&theme);
                self.applied_theme = theme;
                apply_theme_visuals(ctx, &np);
            }
        }
    }
}

fn draw_full_sensor_bar(
    ui: &mut egui::Ui,
    p: &HubPalette,
    name: &str,
    val: f32,
    thr: &mut f32,
    dirty: &mut bool,
) {
    let clamped = val.clamp(0.0, 100.0);
    ui.horizontal(|ui| {
        ui.add_sized(
            Vec2::new(66.0, 18.0),
            egui::Label::new(RichText::new(name).strong().color(p.text_main)),
        );
        ui.add(
            egui::ProgressBar::new(clamped / 100.0)
                .desired_width((ui.available_width() - 165.0).clamp(160.0, 320.0))
                .text(format!("{:.0}%", clamped))
                .fill(meter_color(p, clamped, *thr)),
        );
        ui.label("Порог:");
        if ui
            .add(egui::DragValue::new(thr).range(20.0..=100.0).suffix("%"))
            .changed()
        {
            *dirty = true;
        }
    });
}
