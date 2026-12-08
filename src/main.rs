#![cfg_attr(not(test), windows_subsystem = "windows")]

mod archive_watcher;
mod assets;
mod bubble;
mod cleaner;
mod config;
mod hotkeys;
mod hub;
mod overlay;
mod persona;
mod process_watcher;
mod shared;
mod state_machine;
mod system_monitor;
mod timers;
mod window_tracker;

use crate::shared::SharedState;
use std::path::{Path, PathBuf};
use windows::Win32::UI::HiDpi::{
    SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};

fn enable_dpi_awareness() {
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }
}

fn resolve_initial_scan() -> Option<PathBuf> {
    if let Some(arg_dir) = std::env::args()
        .skip(1)
        .filter(|a| !a.starts_with('-'))
        .map(PathBuf::from)
        .find(|p| p.is_dir())
    {
        return Some(arg_dir);
    }
    let exe_dir = config::data_root();
    if cleaner::should_auto_scan_exe_dir(&exe_dir) {
        return Some(exe_dir);
    }
    None
}

fn main() {
    enable_dpi_awareness();

    if std::env::args().any(|a| a == "--smoke-test") {
        let mut bank = assets::AssetBank::load_embedded();
        for &skin in assets::SkinId::ALL {
            for &state in state_machine::MascotState::ALL {
                let frame = bank
                    .get_scaled_frame(skin, state, 0, 0.5, false)
                    .expect("missing mascot animation frame");
                assert!(frame.width > 0 && frame.height > 0);
            }
        }
        let persona = persona::PersonaEngine::load();
        assert!(persona.total_phrase_count() >= 100);
        assert!(Path::new(".").is_dir());
        return;
    }

    let initial_scan = resolve_initial_scan();
    let shared = SharedState::new();
    overlay::run(shared, initial_scan);
}

#[cfg(test)]
mod tests {
    use crate::archive_watcher::{check_archive_encryption, is_wrong_password_text};
    use crate::assets::{AssetBank, SkinId, NUM_FRAMES};
    use crate::config::{migrate_settings, Settings};
    use crate::hotkeys::parse_hotkey;
    use crate::persona::{classify_window_category, PersonaEngine};
    use crate::shared::format_size;
    use crate::state_machine::{MascotState, StateMachine};
    use crate::timers::{TimerManager, MAX_ACTIVE_TIMERS};
    use std::fs::{self, File};
    use std::io::Write;
    use std::time::{SystemTime, UNIX_EPOCH};
    use windows::Win32::UI::Input::KeyboardAndMouse::{
        MOD_ALT, MOD_CONTROL, MOD_NOREPEAT, MOD_SHIFT, MOD_WIN,
    };
    use zip::write::SimpleFileOptions;
    use zip::ZipWriter;

    fn temp_dir(tag: &str) -> std::path::PathBuf {
        let ns = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("claude_limitoed_test_{}_{}", tag, ns));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn test_embedded_assets_all_skins_and_states() {
        let mut bank = AssetBank::load_embedded();
        assert_eq!(SkinId::ALL.len(), 4);
        assert_eq!(SkinId::VibeCoder.display_name(), "Вайбкодер");
        assert_eq!(MascotState::ALL.len(), 13);

        for &skin in SkinId::ALL {
            for &state in MascotState::ALL {
                for idx in 0..NUM_FRAMES {
                    let frame = bank
                        .get_scaled_frame(skin, state, idx, 0.5, idx % 2 == 1)
                        .expect("frame must exist");
                    assert!(frame.width >= 24 && frame.height >= 24);
                    assert_eq!(frame.bgra.len(), (frame.width * frame.height * 4) as usize);
                    for px in frame.bgra.as_chunks::<4>().0 {
                        let a = px[3];
                        assert!(px[0] <= a && px[1] <= a && px[2] <= a);
                    }
                }
            }
        }
    }

    #[test]
    fn test_state_machine_priorities() {
        let mut sm = StateMachine::new();
        assert_eq!(sm.current, MascotState::Idle);

        sm.set_sitting(true);
        assert_eq!(sm.current, MascotState::Sit);

        sm.trigger_transient(MascotState::Guard, 2000);
        assert_eq!(sm.current, MascotState::Guard);

        sm.set_manual_override(Some(MascotState::Curious));
        assert_eq!(sm.current, MascotState::Curious);

        sm.set_manual_override(None);
        sm.set_system_flags(true, true, true, true);
        sm.trigger_transient(MascotState::Idle, 0);
        assert_eq!(sm.resolve(), MascotState::Panic);

        sm.set_sitting(false);
        sm.set_system_flags(false, false, true, false);
        assert_eq!(sm.resolve(), MascotState::Tired);
    }

    #[test]
    fn test_settings_default_and_v5_migration() {
        let def = Settings::default();
        assert_eq!(def.config_version, 5);
        assert_eq!(def.skin, "vibecoder");
        assert!(def.random_skin_on_open);

        let mut old = Settings {
            config_version: 4,
            skin: "worker".to_string(),
            chatter_level: "invalid".to_string(),
            ..Settings::default()
        };
        assert!(migrate_settings(&mut old));
        assert_eq!(old.config_version, 5);
        assert_eq!(old.skin, "vibecoder");
        assert_eq!(old.chatter_level, "normal");
    }

    #[test]
    fn test_hotkey_parser() {
        let (mods, vk) = parse_hotkey("Ctrl+Shift+M").unwrap();
        assert_eq!(mods, MOD_NOREPEAT | MOD_CONTROL | MOD_SHIFT);
        assert_eq!(vk, 'M' as u32);

        let (mods2, vk2) = parse_hotkey("Alt+F4").unwrap();
        assert_eq!(mods2, MOD_NOREPEAT | MOD_ALT);
        assert_eq!(vk2, 0x73);

        let (mods3, vk3) = parse_hotkey("Win+Shift+H").unwrap();
        assert_eq!(mods3, MOD_NOREPEAT | MOD_WIN | MOD_SHIFT);
        assert_eq!(vk3, 'H' as u32);

        assert!(parse_hotkey("").is_none());
        assert!(parse_hotkey("Ctrl+Shift").is_none());
    }

    #[test]
    fn test_archive_encryption_detection_and_wrong_password() {
        let dir = temp_dir("arch");
        let plain_zip = dir.join("plain.zip");
        {
            let f = File::create(&plain_zip).unwrap();
            let mut zw = ZipWriter::new(f);
            zw.start_file("hello.txt", SimpleFileOptions::default()).unwrap();
            zw.write_all(b"secret without password").unwrap();
            zw.finish().unwrap();
        }
        assert_eq!(check_archive_encryption(&plain_zip), Some(false));

        // Недописанный .7z должен возвращать None (не вызывать ложную тревогу)
        let incomplete_7z = dir.join("writing.7z");
        {
            let mut data = vec![0x37, 0x7A, 0xBC, 0xAF, 0x27, 0x1C, 0x00, 0x04];
            data.extend_from_slice(&[0u8; 4]); // CRC
            data.extend_from_slice(&1000u64.to_le_bytes()); // NextHeaderOffset далеко за концом файла
            data.extend_from_slice(&64u64.to_le_bytes()); // NextHeaderSize
            data.extend_from_slice(&[0u8; 12]);
            fs::write(&incomplete_7z, &data).unwrap();
        }
        assert_eq!(check_archive_encryption(&incomplete_7z), None);

        // Завершённый .7z с AES-кодером
        let aes_7z = dir.join("locked.7z");
        {
            let mut data = vec![0x37, 0x7A, 0xBC, 0xAF, 0x27, 0x1C, 0x00, 0x04];
            data.extend_from_slice(&[0u8; 4]); // CRC
            data.extend_from_slice(&4u64.to_le_bytes()); // NextHeaderOffset = 4
            data.extend_from_slice(&16u64.to_le_bytes()); // NextHeaderSize = 16
            data.extend_from_slice(&[0u8; 4]); // StartHeaderCRC + padding
            data.extend_from_slice(&[0u8; 4]); // 4 bytes payload
            data.extend_from_slice(&[0x06, 0xF1, 0x07, 0x01]); // AES-256 coder ID
            data.extend_from_slice(&[0u8; 12]);
            fs::write(&aes_7z, &data).unwrap();
        }
        assert_eq!(check_archive_encryption(&aes_7z), Some(true));

        // Повреждённый RAR5 заголовок не должен вызывать панику
        let broken_rar5 = dir.join("broken.rar");
        {
            let mut data = vec![0x52, 0x61, 0x72, 0x21, 0x1A, 0x07, 0x01, 0x00];
            data.extend_from_slice(&[0u8; 4]); // CRC32
            data.push(0x02); // hdr_size = 2 (намеренно короче заголовка)
            data.push(0x02); // hdr_type = 2 (HEAD_FILE)
            data.extend_from_slice(&[0x80, 0x80, 0x80]); // незавершённый vint flags
            fs::write(&broken_rar5, &data).unwrap();
        }
        let _ = check_archive_encryption(&broken_rar5);

        assert!(is_wrong_password_text("7-zip: неверный пароль для файла secret.txt"));
        assert!(is_wrong_password_text("winrar diagnostic: wrong password or checksum error"));
        assert!(!is_wrong_password_text("7-zip file manager"));

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_cleaner_drive_and_auto_scan_detection() {
        use crate::cleaner::{is_drive_root, should_auto_scan_exe_dir};
        use std::path::Path;

        assert!(is_drive_root(Path::new(r"C:\")));
        assert!(is_drive_root(Path::new(r"D:\")));
        assert!(is_drive_root(Path::new("E:")));
        assert!(!is_drive_root(Path::new(r"C:\Users\User")));

        assert!(!should_auto_scan_exe_dir(Path::new(r"C:\")));
        assert!(!should_auto_scan_exe_dir(Path::new(
            r"C:\Users\User\Desktop\ForkShukLimitoed"
        )));
        assert!(!should_auto_scan_exe_dir(Path::new(
            r"C:\Users\User\Desktop\ForkShukLimitoed\target\release"
        )));
        assert!(should_auto_scan_exe_dir(Path::new(r"D:\")));
        assert!(should_auto_scan_exe_dir(Path::new(r"D:\RandomTrashFolder")));
    }

    #[test]
    fn test_cleaner_scan_and_safe_cleanup() {
        use crate::cleaner::{classify_file, execute_clean, scan_target, CleanCategory};
        use std::path::Path;
        use std::sync::atomic::AtomicBool;

        // 0-байтный файл вне Temp не автовыделяется
        let non_temp_zero = classify_file(Path::new(r"C:\Projects\MyApp\zero.txt"), 0).unwrap();
        assert_eq!(non_temp_zero.0, CleanCategory::SafeJunk);
        assert!(!non_temp_zero.2);

        let dir = temp_dir("cleaner");
        let tmp_file = dir.join("old_temp.tmp");
        let empty_file = dir.join("zero.txt");
        let keep_marker = dir.join(".gitkeep");
        let keep_file = dir.join("important_doc.txt");
        let copy_file = dir.join("video (1).mp4");
        let large_file = dir.join("big_video.mkv");

        fs::write(&tmp_file, vec![b'A'; 4096]).unwrap();
        fs::write(&empty_file, b"").unwrap();
        fs::write(&keep_marker, b"").unwrap();
        fs::write(&keep_file, b"keep this user file!").unwrap();
        fs::write(&copy_file, vec![b'B'; 1_200_000]).unwrap();
        File::create(&large_file)
            .unwrap()
            .set_len(55 * 1024 * 1024)
            .unwrap();

        // Обычная папка "target" без Cargo.toml не должна попадать в BuildCache
        let fake_target = dir.join("target");
        fs::create_dir_all(&fake_target).unwrap();
        fs::write(fake_target.join("photo.jpg"), vec![1u8; 300_000]).unwrap();

        let sub = dir.join("NestedCache");
        fs::create_dir_all(&sub).unwrap();
        fs::write(sub.join("Thumbs.db"), vec![1u8; 512]).unwrap();

        // Системные файлы подкачки и активный Code Cache не должны удаляться автоматически
        fs::write(dir.join("pagefile.sys"), vec![0u8; 4096]).unwrap();
        let code_cache = dir.join("Code Cache");
        fs::create_dir_all(&code_cache).unwrap();
        fs::write(code_cache.join("data_0"), vec![2u8; 300 * 1024]).unwrap();

        let cancel = AtomicBool::new(false);
        let report = scan_target(&dir, &cancel, |_| {});

        assert!(report.has_results);
        assert_eq!(format_size(1024), "1.0 КБ");
        assert!(report
            .items
            .iter()
            .any(|i| i.name == "old_temp.tmp" && i.category == CleanCategory::SafeJunk && i.selected));
        // Внутри %TEMP% пустой zero.txt автовыделяется
        assert!(report
            .items
            .iter()
            .any(|i| i.name == "zero.txt" && i.category == CleanCategory::SafeJunk && i.selected));
        assert!(!report.items.iter().any(|i| i.name == ".gitkeep"));
        assert!(!report.items.iter().any(|i| i.name == "pagefile.sys"));
        assert!(!report.items.iter().any(|i| i.name == "target"));
        assert!(report.items.iter().any(|i| {
            i.name.starts_with("Code Cache")
                && i.category == CleanCategory::BuildCache
                && !i.selected
        }));
        assert!(report
            .items
            .iter()
            .any(|i| i.name == "big_video.mkv" && i.category == CleanCategory::LargeFile));
        assert!(report
            .items
            .iter()
            .any(|i| i.name == "Thumbs.db" && i.category == CleanCategory::SafeJunk && i.selected));
        assert!(!report.items.iter().any(|i| i.name == "important_doc.txt"));

        let (ok, err, freed, _, _) = execute_clean(&report.items, true);
        assert_eq!(err, 0);
        assert_eq!(ok, 3); // old_temp.tmp + zero.txt (в Temp) + Thumbs.db
        assert!(code_cache.exists());
        assert!(freed >= 4096 + 512);
        assert!(!tmp_file.exists());
        assert!(!empty_file.exists());
        assert!(keep_file.exists());
        assert!(copy_file.exists());

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_cleaner_export_desktop_lists() {
        use crate::cleaner::{export_cleanup_lists, scan_target};
        use std::sync::atomic::AtomicBool;

        let dir = temp_dir("export_scan");
        let out_base = temp_dir("export_out");

        fs::write(dir.join("junk.tmp"), vec![b'x'; 2048]).unwrap();
        File::create(dir.join("big_video.mkv"))
            .unwrap()
            .set_len(55 * 1024 * 1024)
            .unwrap();

        let cancel = AtomicBool::new(false);
        let report = scan_target(&dir, &cancel, |_| {});
        let report_folder = export_cleanup_lists(&report, Some(&out_base))
            .expect("export_cleanup_lists must create folder");

        let md = report_folder.join("ДЛЯ_ИИ_ПОЛНЫЙ_ОТЧЁТ.md");
        let del = report_folder.join("МОЖНО_УДАЛЯТЬ.txt");
        let keep = report_folder.join("НЕЖЕЛАТЕЛЬНО_УДАЛЯТЬ.txt");
        let js = report_folder.join("ОТЧЁТ_СТРУКТУРА.json");

        assert!(md.exists() && del.exists() && keep.exists() && js.exists());
        let md_txt = fs::read_to_string(&md).unwrap();
        assert!(md_txt.contains("РАЗДЕЛ 1: МОЖНО УДАЛЯТЬ"));
        assert!(md_txt.contains("РАЗДЕЛ 3: НЕЖЕЛАТЕЛЬНО УДАЛЯТЬ"));

        let _ = fs::remove_dir_all(&dir);
        let _ = fs::remove_dir_all(&out_base);
    }

    #[test]
    fn test_persona_escalation_and_app_classification() {
        use crate::persona::classify_process_category;

        let mut engine = PersonaEngine::load();
        assert!(engine.total_phrase_count() >= 220);

        assert_eq!(
            classify_window_category("steam.exe", r"C:\Steam\steam.exe", "Steam"),
            Some("app_steam")
        );
        assert_eq!(
            classify_window_category("cs2.exe", r"C:\Games\cs2.exe", "Counter-Strike 2"),
            Some("app_games")
        );
        assert_eq!(
            classify_window_category("Spotify.exe", "", "Spotify Premium"),
            Some("app_music")
        );
        assert_eq!(
            classify_window_category("chrome.exe", "", "Яндекс Музыка — Плейлист"),
            Some("app_music")
        );
        assert_eq!(
            classify_window_category("chrome.exe", "", "rust-lang/rust - GitHub - Google Chrome"),
            Some("app_dev_sites")
        );
        assert_eq!(
            classify_window_category("chrome.exe", "", "Twitch - Live Stream"),
            Some("app_twitch")
        );
        assert_eq!(
            classify_window_category("chrome.exe", "", "Ozon — маркетплейс"),
            Some("app_shopping")
        );
        assert_eq!(
            classify_window_category("chrome.exe", "", "Пикабу — горячее"),
            Some("app_social_feed")
        );
        assert_eq!(
            classify_window_category("chrome.exe", "", "YouTube - CS2 Highlights"),
            Some("app_video")
        );
        assert_eq!(
            classify_window_category("chrome.exe", "", "Claude - Chat"),
            Some("app_ai_vibecode")
        );
        assert_eq!(
            classify_window_category("Antigravity.exe", "", "login.rs - ForkShukLimitoed"),
            Some("app_ai_vibecode")
        );
        assert_eq!(
            classify_window_category("Taskmgr.exe", "", "Диспетчер задач"),
            Some("app_taskmgr")
        );
        assert_eq!(
            classify_window_category("7zFM.exe", "", "Enter password"),
            Some("app_password")
        );
        assert_eq!(
            classify_process_category("HiroVPN.exe", r"C:\Program Files\HiroVPN\HiroVPN.exe"),
            Some("app_vpn")
        );
        assert_eq!(
            classify_process_category("obs64.exe", ""),
            Some("app_obs_stream")
        );
        assert_eq!(
            classify_process_category("Adobe Premiere Pro.exe", ""),
            Some("app_montage_design")
        );
        assert_eq!(
            classify_process_category("qbittorrent.exe", ""),
            Some("app_torrent")
        );
        assert_eq!(
            classify_process_category("chrome.exe", ""),
            Some("app_browser")
        );

        let react_music = engine.on_active_window(
            SkinId::VibeCoder,
            &crate::persona::ActiveWindowCtx {
                hwnd: 101,
                proc_name: "Spotify.exe",
                exe_path: "",
                title: "Spotify Free",
                app_reactions_enabled: true,
                context_reactions_enabled: true,
                level: crate::persona::ChatterLevel::Normal,
            },
        );
        assert!(react_music.is_some());

        // Запущенный процесс реагирует мгновенно без задержки переключения окон
        let react_vpn = engine.on_process_launched(
            SkinId::VibeCoder,
            "app_vpn",
            crate::persona::ChatterLevel::Normal,
        );
        assert!(react_vpn.is_some());
        assert_eq!(react_vpn.unwrap().state, Some(MascotState::Guard));

        let bye = engine.pick_formatted(SkinId::VibeCoder, "goodbye", &[]);
        assert!(!bye.is_empty() && bye != "...");
        let usb = engine.pick_formatted(SkinId::VibeCoder, "usb_inserted", &[("drive", "E: (USB)")]);
        assert!(!usb.is_empty() && usb != "...");
        let shy = engine.pick_formatted(SkinId::VibeCoder, "stealth_screenshot", &[]);
        assert!(!shy.is_empty() && shy != "...");

        let r1 = engine.on_tap(SkinId::VibeCoder);
        let _r2 = engine.on_tap(SkinId::VibeCoder);
        let r3 = engine.on_tap(SkinId::VibeCoder);
        let _r4 = engine.on_tap(SkinId::VibeCoder);
        let r5 = engine.on_tap(SkinId::VibeCoder);
        assert_eq!(r1.state, Some(MascotState::Happy));
        assert_eq!(r3.state, Some(MascotState::Scold));
        assert_eq!(r5.state, Some(MascotState::Scold));
        assert!(!r1.text.is_empty() && !r3.text.is_empty() && !r5.text.is_empty());
    }

    #[test]
    fn test_named_timers_parallel_limit() {
        let mut mgr = TimerManager::default();
        assert!(mgr.add_timer("Учёба", 60).is_ok());
        assert!(mgr.add_timer("Покушац", 120).is_ok());
        assert!(mgr.add_timer("Фокус", 180).is_ok());
        assert_eq!(mgr.timers.len(), MAX_ACTIVE_TIMERS);
        assert!(mgr.add_timer("Четвёртый", 10).is_err());

        let first_id = mgr.timers[0].id;
        assert_eq!(mgr.toggle_pause(first_id), Some(true));
        mgr.add_seconds(first_id, 30);
        assert_eq!(mgr.timers[0].remaining_secs, 90);
        assert!(mgr.nearest_summary().is_some());
        let hud = mgr.active_hud_summary();
        assert!(hud.contains("Учёба") && hud.contains("Покушац") && hud.starts_with("⏱ "));
    }
}
