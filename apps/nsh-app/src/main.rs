//! Direct native entry points for desktop and UIKit.

#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]

#[cfg(target_os = "linux")]
use nsh_platform_linux as platform;
#[cfg(target_os = "macos")]
use nsh_platform_macos as platform;
#[cfg(target_os = "windows")]
use nsh_platform_windows as platform;

#[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
fn main() -> impl std::process::Termination {
    env_logger::init();
    platform::run_app(
        platform::AppSource::Rust(platform::Root::of::<omnibox_nsh::App>()),
        platform::AppOptions {
            title: "Dragonfly · 蜻蜓".to_owned(),
            #[cfg(any(target_os = "linux", target_os = "windows"))]
            app_id: "dev.dragonfly.app".to_owned(),
            size: (1280, 820),
            ..Default::default()
        },
    )
}

#[cfg(target_os = "ios")]
fn main() {
    use nsh_platform_ios as platform;

    env_logger::init();
    platform::set_ui_sets(vec![
        nsh_base::registry(),
        omnibox_nsh::__nsh_native_module(),
    ]);
    let root = platform::Root::of::<omnibox_nsh::App>()
        .tokens(
            nsh_base::Theme::from_json(include_str!("../theme.json"))
                .expect("nsh.json: theme")
                .into_tokens(),
        )
        .app_id("dev.dragonfly.app")
        .app_info_json(include_str!("../nsh.json"))
        .appearance(nsh_core::element::Appearance::Dark);
    platform::run_app(
        platform::AppSource::Rust(root),
        platform::AppOptions::default(),
    )
}

#[cfg(not(any(
    target_os = "ios",
    target_os = "linux",
    target_os = "macos",
    target_os = "windows"
)))]
compile_error!("This target requires a platform host. Use nsh run for Android.");
