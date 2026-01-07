use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use clap::Parser;
use glide_wm::actor::layout::LayoutManager;
use glide_wm::actor::mouse::{self, Mouse};
use glide_wm::actor::notification_center::NotificationCenter;
use glide_wm::actor::reactor::{self, Reactor};
use glide_wm::actor::wm_controller::{self, WmController};
use glide_wm::config::{Config, config_file, restore_file};
use glide_wm::log;
use glide_wm::sys::executor::Executor;
use notify_debouncer_mini::notify::RecursiveMode;
use notify_debouncer_mini::{DebounceEventResult, DebouncedEventKind, new_debouncer};
use tokio::join;

#[derive(Parser)]
struct Cli {
    /// Only run the window manager on the current space.
    #[arg(long)]
    one: bool,

    /// Disable new spaces by default.
    ///
    /// Ignored if --one is used.
    #[arg(long)]
    default_disable: bool,

    /// Disable animations.
    #[arg(long)]
    no_animate: bool,

    /// Check whether the restore file can be loaded without actually starting
    /// the window manager.
    #[arg(long)]
    validate: bool,

    /// Restore the configuration saved with the save_and_exit command. This is
    /// only useful within the same session.
    #[arg(long)]
    restore: bool,

    /// Record reactor events to the specified file path. Overwrites the file if
    /// exists.
    #[arg(long)]
    record: Option<PathBuf>,
}

fn main() {
    let opt: Cli = Parser::parse();

    if std::env::var_os("RUST_BACKTRACE").is_none() {
        // SAFETY: We are single threaded at this point.
        unsafe { std::env::set_var("RUST_BACKTRACE", "1") };
    }
    log::init_logging();
    install_panic_hook();

    let cfg_file = config_file()

    let mut config = if cfg_file.exists() {
        Config::read(&cfg_file).unwrap()
    } else {
        Config::default()
    };
    config.settings.animate &= !opt.no_animate;
    config.settings.default_disable |= opt.default_disable;
    let config = Arc::new(Mutex::new(config));

    let watcher_config = config.clone();
    let watcher_config_path = cfg_file.clone();
    let mut debouncer =
        new_debouncer(
            Duration::from_millis(100),
            move |res: DebounceEventResult| match res {
                Ok(events) => events.iter().for_each(|e| {
                    if e.kind == DebouncedEventKind::Any {
                        let mut config = watcher_config.lock().unwrap();

                            if let Ok(cfg) = Config::read(&watcher_config_path) {

                                *config = cfg
                            }
                            else{
                                // TODO: log exact error
                                println!("Failed to hotreload config");
                            }
                    }
                }),
                Err(e) => println!("Config file watcher error: {:?}", e),
            },
        )
        .unwrap();
    debouncer.watcher().watch(&cfg_file, RecursiveMode::NonRecursive).unwrap();

    if opt.validate {
        LayoutManager::load(restore_file()).unwrap();
        return;
    }

    let layout = if opt.restore {
        LayoutManager::load(restore_file()).unwrap()
    } else {
        LayoutManager::new()
    };
    let (mouse_tx, mouse_rx) = mouse::channel();
    let events_tx = Reactor::spawn(
        config.clone(),
        layout,
        reactor::Record::new(opt.record.as_deref()),
        mouse_tx.clone(),
    );

    let wm_config = wm_controller::Config {
        one_space: opt.one,
        restore_file: restore_file(),
        config: config.clone(),
    };
    let (wm_controller, wm_controller_sender) =
        WmController::new(wm_config, events_tx.clone(), mouse_tx.clone());
    let notification_center = NotificationCenter::new(wm_controller_sender);
    let mouse = Mouse::new(config.clone(), events_tx, mouse_rx);

    Executor::run(async move {
        join!(
            wm_controller.run(),
            notification_center.watch_for_notifications(),
            mouse.run(),
        );
    });
}

#[cfg(panic = "unwind")]
fn install_panic_hook() {
    // Abort on panic instead of propagating panics to the main thread.
    // See Cargo.toml for why we don't use panic=abort everywhere.
    let original_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        original_hook(info);
        std::process::abort();
    }));
}

#[cfg(not(panic = "unwind"))]
fn install_panic_hook() {}
