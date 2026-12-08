//! Анимация, физика прыжка, автономное поведение, мониторинг CPU/RAM/GPU и таймеры.

use super::docking::work_area_for_point;
use super::OverlayApp;
use crate::assets::{AssetBank, NUM_FRAMES};
use crate::state_machine::MascotState;
use crate::window_tracker::WindowTracker;
use rand::Rng;
use std::time::{Duration, Instant};
use windows::Win32::System::Diagnostics::Debug::MessageBeep;
use windows::Win32::UI::WindowsAndMessaging::{ShowWindow, MB_ICONASTERISK, SW_HIDE};

const JUMP_STEPS_PER_BOUNCE: u32 = 12;

impl OverlayApp {
    pub(super) fn on_anim_tick(&mut self) {
        let changed = self.state_machine.evaluate();
        if changed {
            self.frame_idx = 0;
            self.rearm_anim_timer();
        } else {
            self.frame_idx = (self.frame_idx + 1) % NUM_FRAMES;
        }
        if self.visible {
            self.render_frame();
        }
    }

    pub(super) fn on_behavior_tick(&mut self) {
        let now = Instant::now();
        let mut need_render = false;

        // 0) Плавное прощание с прыжком перед выходом
        if let Some(deadline) = self.exiting_until {
            if now >= deadline {
                self.finalize_exit();
                return;
            }
            if deadline.saturating_duration_since(now) <= Duration::from_millis(480)
                && self.fade_target.is_none()
            {
                self.fade_target = Some(0.0);
            }
        }

        // 1) Плавное появление / исчезновение и отложенный вход в авто-стелс
        if let Some(hide_at) = self.stealth_hide_at {
            if now >= hide_at {
                self.stealth_hide_at = None;
                self.stealth_active = true;
                self.set_visibility(false);
            }
        }
        if let Some(target) = self.fade_target {
            let diff = target - self.opacity_mult;
            if diff.abs() <= 0.14 {
                self.opacity_mult = target;
                self.fade_target = None;
                if self.hide_after_fade && self.opacity_mult <= 0.01 {
                    self.visible = false;
                    self.hide_after_fade = false;
                    unsafe {
                        let _ = ShowWindow(self.hwnd, SW_HIDE);
                    }
                }
            } else {
                self.opacity_mult += diff.signum() * 0.14;
            }
            if self.visible {
                need_render = true;
            }
        }

        // 2) Физика прыжка (параболический подброс при таймере или злости)
        if self.jump_bounces_left > 0 {
            self.jump_step += 1;
            if self.jump_step >= JUMP_STEPS_PER_BOUNCE {
                self.jump_step = 0;
                self.jump_bounces_left -= 1;
            }
            if self.jump_bounces_left == 0 && self.jump_step == 0 {
                self.jump_offset_y = 0;
            } else {
                let t = (self.jump_step as f32) / (JUMP_STEPS_PER_BOUNCE as f32);
                let amp = if self.jump_bounces_left >= 2 { 48.0 } else { 36.0 };
                let dy = amp * 4.0 * t * (1.0 - t);
                self.jump_offset_y = -(dy.round() as i32);
            }
            need_render = true;
        } else if self.jump_offset_y != 0 {
            self.jump_offset_y = 0;
            need_render = true;
        }

        // 3) Обновление баббла
        let (ax, ay) = self.bubble_anchor();
        self.bubble.tick(ax, ay);

        if self.exiting_until.is_some() {
            if need_render {
                self.render_frame();
            }
            return;
        }

        if !self.visible {
            return;
        }

        let (pinned_hwnd, dock_active, walk_en, cpu_panic_flag) = {
            let st = self.shared.lock().unwrap();
            (
                st.pinned_hwnd,
                st.settings.dock_to_active_window,
                st.settings.walk_enabled,
                self.state_machine.cpu_panic,
            )
        };

        // 4) Посадка на выбранное или активное окно
        if !self.dragging && (pinned_hwnd.is_some() || dock_active) {
            let target_win = if let Some(ph) = pinned_hwnd {
                if WindowTracker::is_window_alive(ph) {
                    self.win_tracker.get_window_by_hwnd(ph)
                } else {
                    self.leave_window(Some("Закреплённое окно закрыто — слез!"));
                    None
                }
            } else {
                let w = self.win_tracker.get_active_window(false);
                w.filter(|info| {
                    info.hwnd != self.hwnd.0 as isize && !info.title.contains("Claude-Limitoed")
                })
            };

            if let Some(win) = target_win {
                self.state_machine.set_walking(false);
                self.state_machine.set_sitting(true);
                self.handle_window_shake(&win);
                self.snap_onto_window(&win);
            }
        } else if self.state_machine.is_sitting {
            self.state_machine.set_sitting(false);
        }

        // 5) Засыпание от бездействия (90 сек)
        let should_sleep = !self.dragging
            && !self.is_docked()
            && !cpu_panic_flag
            && self.jump_bounces_left == 0
            && self.state_machine.manual_override.is_none()
            && self.last_interaction.elapsed() > Duration::from_secs(90);

        if should_sleep && !self.state_machine.is_sleeping {
            self.state_machine.set_sleeping(true);
            self.rearm_anim_timer();
            let skin = self.current_skin();
            let line = self.persona.pick_formatted(skin, "sleep_enter", &[]);
            self.say(&line, 2600);
        } else if !should_sleep && self.state_machine.is_sleeping {
            self.state_machine.set_sleeping(false);
            self.rearm_anim_timer();
        }

        // 6) Автономная прогулка по экрану
        let can_walk = !self.dragging
            && !self.is_docked()
            && walk_en
            && !self.state_machine.is_sleeping
            && !cpu_panic_flag
            && self.state_machine.manual_override.is_none();

        if can_walk {
            if let Some(until) = self.walk_until {
                if now >= until {
                    self.walk_until = None;
                    self.state_machine.set_walking(false);
                    let mut rng = rand::thread_rng();
                    self.next_walk_at = now + Duration::from_secs(rng.gen_range(8..18));
                } else {
                    let scale = self.current_scale();
                    let (fw, _) = AssetBank::frame_size(scale);
                    let work = work_area_for_point(self.pos_x + fw / 2, self.pos_y);
                    self.pos_x += self.walk_vx;
                    if self.pos_x <= work.left + 8 {
                        self.pos_x = work.left + 8;
                        self.walk_vx = self.walk_vx.abs().max(2);
                    } else if self.pos_x + fw >= work.right - 8 {
                        self.pos_x = work.right - fw - 8;
                        self.walk_vx = -(self.walk_vx.abs().max(2));
                    }
                    self.flipped = self.walk_vx < 0;
                    need_render = true;
                }
            } else if now >= self.next_walk_at {
                let mut rng = rand::thread_rng();
                self.walk_vx = if rng.gen_bool(0.5) { 3 } else { -3 };
                self.flipped = self.walk_vx < 0;
                self.walk_until = Some(now + Duration::from_millis(rng.gen_range(2200..4400)));
                self.state_machine.set_walking(true);
            }
        } else if self.walk_until.is_some() || self.state_machine.is_walking {
            self.walk_until = None;
            self.state_machine.set_walking(false);
        }

        if need_render {
            self.render_frame();
        }

        // 7) Обновление телеметрии в Hub раз в ~1.5 сек, когда окно открыто
        if self.last_stats_push.elapsed() >= Duration::from_millis(1400) {
            self.last_stats_push = now;
            let st = self.shared.lock().unwrap();
            if st.hub_visible {
                st.request_hub_repaint();
            }
        }
    }

    pub(super) fn on_system_poll(&mut self) {
        let (cpu_thr, ram_thr, gpu_thr, disk_thr, rem_en, rem_min, rem_list) = {
            let st = self.shared.lock().unwrap();
            (
                st.settings.cpu_panic_threshold,
                st.settings.ram_tired_threshold,
                st.settings.gpu_tired_threshold,
                st.settings.disk_tired_threshold,
                st.settings.reminder_enabled,
                st.settings.reminder_interval_min,
                st.settings.reminders.clone(),
            )
        };

        let (stats, flags) = self.sys_monitor.poll(cpu_thr, ram_thr, gpu_thr, disk_thr);
        self.state_machine.set_system_flags(
            flags.cpu_panic,
            flags.ram_tired,
            flags.gpu_tired,
            flags.disk_tired,
        );

        let skin = self.current_skin();
        let level = self.current_chatter();

        if !self.prev_sys_flags.cpu_panic && flags.cpu_panic {
            self.rearm_anim_timer();
            let cpu_s = format!("{:.0}", stats.cpu_percent);
            if let Some(msg) =
                self.persona
                    .try_sys_reaction(skin, "sys_cpu_high", &[("cpu", &cpu_s)], level)
            {
                self.say(&msg, 3000);
            }
        } else if !self.prev_sys_flags.gpu_tired && flags.gpu_tired {
            self.rearm_anim_timer();
            let gpu_s = format!("{:.0}", stats.gpu_percent);
            if let Some(msg) =
                self.persona
                    .try_sys_reaction(skin, "sys_gpu_high", &[("gpu", &gpu_s)], level)
            {
                self.say(&msg, 3000);
            }
        } else if !self.prev_sys_flags.ram_tired && flags.ram_tired {
            self.rearm_anim_timer();
            let ram_s = format!("{:.0}", stats.ram_percent);
            if let Some(msg) =
                self.persona
                    .try_sys_reaction(skin, "sys_ram_high", &[("ram", &ram_s)], level)
            {
                self.say(&msg, 3000);
            }
        } else if !self.prev_sys_flags.disk_tired && flags.disk_tired {
            self.rearm_anim_timer();
            let disk_s = format!("{:.0}", stats.disk_percent);
            if let Some(msg) =
                self.persona
                    .try_sys_reaction(skin, "sys_disk_high", &[("disk", &disk_s)], level)
            {
                self.say(&msg, 3200);
            }
        }
        self.prev_sys_flags = flags;

        {
            let mut st = self.shared.lock().unwrap();
            st.latest_stats = stats;
        }
        if let Some((all_drives, added, removed)) = self.sys_monitor.poll_drive_changes() {
            let mut st = self.shared.lock().unwrap();
            st.cleaner_drives = all_drives;
            if st.hub_visible {
                st.request_hub_repaint();
            }
            drop(st);

            if !added.is_empty() {
                let picked = added
                    .iter()
                    .find(|d| d.is_removable)
                    .unwrap_or(&added[0]);
                let label = picked.name.trim().to_string();
                self.shared
                    .lock()
                    .unwrap()
                    .push_log(&format!("🔌 Подключён носитель: {}", label));
                if self.visible
                    && !self.stealth_active
                    && self.stealth_hide_at.is_none()
                    && self.exiting_until.is_none()
                {
                    let line = self
                        .persona
                        .pick_formatted(skin, "usb_inserted", &[("drive", &label)]);
                    self.state_machine.set_sleeping(false);
                    self.state_machine.trigger_transient(MascotState::Curious, 2800);
                    self.rearm_anim_timer();
                    self.trigger_jump(1);
                    self.say(&line, 3800);
                }
            } else if !removed.is_empty() {
                let label = removed[0].trim().to_string();
                self.shared
                    .lock()
                    .unwrap()
                    .push_log(&format!("🔌 Отключён носитель: {}", label));
                if self.visible
                    && !self.stealth_active
                    && self.stealth_hide_at.is_none()
                    && self.exiting_until.is_none()
                {
                    let line = self
                        .persona
                        .pick_formatted(skin, "usb_removed", &[("drive", &label)]);
                    self.say(&line, 2800);
                }
            }
        }
        self.update_tray_tooltip();

        // Периодические напоминания
        if rem_en && rem_min > 0 && !rem_list.is_empty() {
            let interval = Duration::from_secs(rem_min as u64 * 60);
            if self.last_reminder_at.elapsed() >= interval {
                self.last_reminder_at = Instant::now();
                let mut rng = rand::thread_rng();
                let msg = &rem_list[rng.gen_range(0..rem_list.len())];
                self.say(&format!("💬 {}", msg), 4500);
                let mut st = self.shared.lock().unwrap();
                st.push_log(&format!("Напоминание: {}", msg));
            }
        }
    }

    pub(super) fn on_timer_countdown_tick(&mut self) {
        let (finished, had_active) = {
            let mut st = self.shared.lock().unwrap();
            let had = !st.timers.timers.is_empty();
            let done = st.timers.tick_all();
            if had || !done.is_empty() {
                st.request_hub_repaint();
            }
            (done, had)
        };

        if had_active {
            self.update_tray_tooltip();
        }
        self.sync_timer_hud();

        if finished.is_empty() {
            return;
        }

        if !self.visible || self.hide_after_fade {
            self.set_visibility_with_options(true, false, false);
        }
        unsafe {
            let _ = MessageBeep(MB_ICONASTERISK);
        }

        let skin = self.current_skin();
        let names: Vec<String> = finished.iter().map(|t| t.label.clone()).collect();
        let joined = names.join(" + ");
        let shout = self
            .persona
            .pick_formatted(skin, "timer_done", &[("label", &joined)]);

        self.state_machine.set_sleeping(false);
        self.state_machine.trigger_transient(MascotState::Happy, 4500);
        self.rearm_anim_timer();
        self.trigger_jump(3);
        self.say(&shout, 5500);

        let mut st = self.shared.lock().unwrap();
        for t in &finished {
            st.push_log(&format!("⏰ Таймер «{}» сработал!", t.label));
        }
        st.request_hub_repaint();
    }

    pub(super) fn on_context_and_ambient_tick(&mut self) {
        if self.exiting_until.is_some() {
            return;
        }
        let (app_en, ctx_en, amb_en, stealth_en, chatter_str, skin) = {
            let st = self.shared.lock().unwrap();
            (
                st.settings.app_reactions_enabled,
                st.settings.context_reactions_enabled,
                st.settings.ambient_chatter_enabled,
                st.settings.auto_stealth_enabled,
                st.settings.chatter_level.clone(),
                crate::assets::SkinId::from_str(&st.settings.skin),
            )
        };
        let level = crate::persona::ChatterLevel::from_str(&chatter_str);

        // Один опрос процессов за тик: используется и для реакций на запуск, и для авто-стелса OBS
        let launched_opt = if app_en {
            self.process_watcher
                .poll_new_launch(crate::persona::classify_process_category)
        } else {
            if stealth_en {
                self.process_watcher.refresh_snapshot();
            }
            None
        };

        // Авто-стелс: 1) Ножницы / скриншотер, 2) OBS, 3) Полноэкранные игры
        if stealth_en {
            let stealth_trigger = if self
                .win_tracker
                .detect_screenshot_tool(self.hwnd.0 as isize)
                .is_some()
            {
                Some(("screenshot", "Ножницы / скриншотер".to_string()))
            } else if self
                .process_watcher
                .has_running_process(&["obs64", "obs32", "streamlabs"])
            {
                Some(("OBS", "OBS".to_string()))
            } else {
                self.win_tracker
                    .is_foreground_fullscreen(self.hwnd.0 as isize)
                    .map(|p| ("fullscreen", p))
            };

            if let Some((kind, detail)) = stealth_trigger {
                if self.visible && !self.stealth_active && self.stealth_hide_at.is_none() {
                    self.stealth_reason = Some(kind.to_string());
                    if kind == "screenshot" {
                        let line = self
                            .persona
                            .pick_formatted(skin, "stealth_screenshot", &[]);
                        self.state_machine.trigger_transient(MascotState::Panic, 700);
                        self.rearm_anim_timer();
                        self.trigger_jump(1);
                        self.say(&line, 700);
                        self.stealth_hide_at = Some(Instant::now() + Duration::from_millis(500));
                        self.shared
                            .lock()
                            .unwrap()
                            .push_log(&format!("📸 Ножницы / скриншот ({}): спрятался!", detail));
                    } else {
                        let msg = if kind == "OBS" {
                            "🎥 Вижу OBS — ухожу в стелс, чтобы не мешать записи! 🥷"
                        } else {
                            "🎮 Полноэкранный режим — ухожу в стелс, удачной катки! 🥷"
                        };
                        self.state_machine.trigger_transient(MascotState::Portal, 1100);
                        self.rearm_anim_timer();
                        self.say(msg, 1200);
                        self.stealth_hide_at = Some(Instant::now() + Duration::from_millis(1100));
                        self.shared
                            .lock()
                            .unwrap()
                            .push_log(&format!("🥷 Авто-стелс: скрылся ({})", detail));
                    }
                }
                return;
            } else {
                self.stealth_hide_at = None;
                if self.stealth_active {
                    self.stealth_active = false;
                    let prev = self.stealth_reason.take().unwrap_or_default();
                    if !self.user_hidden && (!self.visible || self.hide_after_fade) {
                        self.set_visibility_with_options(true, false, false);
                        let back_msg = if prev == "screenshot" {
                            self.persona
                                .pick_formatted(skin, "stealth_screenshot_back", &[])
                        } else if prev == "OBS" {
                            "🎥 OBS закрыт — вылезаю обратно! ✨".to_string()
                        } else {
                            "🎮 Вышел из полного экрана — я снова с тобой! ✨".to_string()
                        };
                        self.say(&back_msg, 2800);
                        self.shared
                            .lock()
                            .unwrap()
                            .push_log("🥷 Авто-стелс: вернулся на рабочий стол");
                    }
                    return;
                }
            }
        } else {
            self.stealth_hide_at = None;
            if self.stealth_active {
                self.stealth_active = false;
                self.stealth_reason = None;
                if !self.user_hidden && (!self.visible || self.hide_after_fade) {
                    self.set_visibility_with_options(true, false, false);
                }
            }
        }

        if !self.visible || self.stealth_hide_at.is_some() {
            return;
        }

        // Активный поиск только что запущенных процессов (реакция за ~1с даже до фокуса)
        if let Some(launched) = launched_opt {
            if let Some(react) =
                self.persona
                    .on_process_launched(skin, launched.category, level)
            {
                self.shared
                    .lock()
                    .unwrap()
                    .push_log(&format!("👀 Заметил запуск {}", launched.proc_name));
                self.apply_persona_reaction(react);
                return;
            }
        }

        if app_en || ctx_en {
            if let Some(win) = self.win_tracker.get_active_window(true) {
                if win.hwnd != self.hwnd.0 as isize && !win.title.contains("Claude-Limitoed") {
                    let ctx_in = crate::persona::ActiveWindowCtx {
                        hwnd: win.hwnd,
                        proc_name: &win.process_name,
                        exe_path: &win.exe_path,
                        title: &win.title,
                        app_reactions_enabled: app_en,
                        context_reactions_enabled: ctx_en,
                        level,
                    };
                    if let Some(react) = self.persona.on_active_window(skin, &ctx_in) {
                        self.apply_persona_reaction(react);
                        return;
                    }
                }
            }
        }

        if self.visible
            && !self.state_machine.is_sleeping
            && !self.dragging
            && self.jump_bounces_left == 0
        {
            if let Some(line) = self.persona.maybe_ambient(skin, amb_en, level) {
                self.say(&line, 3400);
            }
        }
    }
}
