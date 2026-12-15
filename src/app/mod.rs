//! 메뉴 막대 앱(3판 4·5절, 4판 3.4·4.5). 메인 스레드: tao 이벤트 루프·메뉴·단축키. 작업 스레드: 창 적용.

pub mod controller;
pub mod fronts;
pub mod hotkeys;
pub mod log;
pub mod state;
pub mod worker;

use crate::core::apply::{Job, Outcome};
use crate::core::config;
use crate::core::layout::ScreenInfo;
use crate::platform::macos::{permissions, screens};
use controller::{Controller, Env};
use global_hotkey::hotkey::HotKey;
use global_hotkey::{GlobalHotKeyEvent, GlobalHotKeyManager, HotKeyState};
use hotkeys::{Registrar, hotkey_ok, register_all};
use log::FileLog;
use objc2::MainThreadMarker;
use state::{
    MenuItemSpec, OPEN_CONFIG_LABEL, PERMISSION_LABEL, QUIT_LABEL, REAPPLY_LABEL, menu_model,
};
use std::path::PathBuf;
use std::str::FromStr;
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};
use tao::event::{Event, StartCause};
use tao::event_loop::{ControlFlow, EventLoopBuilder};
use tao::platform::macos::{ActivationPolicy, EventLoopExtMacOS};
use tray_icon::menu::{CheckMenuItem, Menu, MenuEvent, MenuId, MenuItem, PredefinedMenuItem};
use tray_icon::{TrayIcon, TrayIconBuilder, TrayIconEvent};
use worker::Worker;

enum UserEvent {
    Hotkey(GlobalHotKeyEvent),
    Menu(MenuEvent),
    TrayClicked,
    /// 요청 번호와 결과(None이면 작업 스레드가 전환 중 멈춤).
    Applied(Option<Outcome>, u128, u64),
}

#[derive(Clone)]
enum Action {
    Tab(usize),
    Reapply,
    OpenPermission,
    OpenConfig,
    Quit,
}

struct GlobalRegistrar<'a>(&'a GlobalHotKeyManager);

impl Registrar for GlobalRegistrar<'_> {
    fn register(&mut self, hotkey: &str) -> Option<u32> {
        let hk = HotKey::from_str(hotkey).ok()?;
        self.0.register(hk).ok().map(|_| hk.id())
    }
}

struct MacEnv<'a> {
    mtm: MainThreadMarker,
    worker: &'a Worker,
}

impl Env for MacEnv<'_> {
    fn trusted(&mut self) -> bool {
        permissions::is_trusted()
    }
    fn frontmost_bundle(&mut self) -> Option<String> {
        screens::frontmost_bundle_id(self.mtm)
    }
    fn screens(&mut self) -> Vec<ScreenInfo> {
        screens::screens(self.mtm)
    }
    fn submit(&mut self, job: Job, seq: u64) {
        self.worker.submit(job, seq);
    }
}

fn config_path() -> Option<PathBuf> {
    Some(dirs::home_dir()?.join("Library/Application Support/pairdesk/config.toml"))
}

/// 메뉴 내용(`menu_model`)으로 실제 메뉴를 만들고, 항목 ID → 동작 표를 돌려준다.
fn build_menu(items: &[MenuItemSpec]) -> (Menu, Vec<(MenuId, Action)>) {
    let menu = Menu::new();
    let mut actions = Vec::new();
    for item in items {
        let id = match item {
            MenuItemSpec::Tab {
                index,
                label,
                accel,
                checked,
            } => {
                let it = CheckMenuItem::new(format!("{label}\t{accel}"), true, *checked, None);
                let _ = menu.append(&it);
                Some((it.id().clone(), Action::Tab(*index)))
            }
            MenuItemSpec::Reapply { enabled } => {
                let it = MenuItem::new(REAPPLY_LABEL, *enabled, None);
                let _ = menu.append(&it);
                Some((it.id().clone(), Action::Reapply))
            }
            MenuItemSpec::Warning(text) => {
                let _ = menu.append(&MenuItem::new(text, false, None));
                None
            }
            MenuItemSpec::OpenPermission => {
                let it = MenuItem::new(PERMISSION_LABEL, true, None);
                let _ = menu.append(&it);
                Some((it.id().clone(), Action::OpenPermission))
            }
            MenuItemSpec::OpenConfig => {
                let it = MenuItem::new(OPEN_CONFIG_LABEL, true, None);
                let _ = menu.append(&it);
                Some((it.id().clone(), Action::OpenConfig))
            }
            MenuItemSpec::Quit => {
                let it = MenuItem::new(QUIT_LABEL, true, None);
                let _ = menu.append(&it);
                Some((it.id().clone(), Action::Quit))
            }
            MenuItemSpec::Separator => {
                let _ = menu.append(&PredefinedMenuItem::separator());
                None
            }
        };
        actions.extend(id);
    }
    (menu, actions)
}

fn now_ms() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis())
}

pub fn run() {
    let mut event_loop = EventLoopBuilder::<UserEvent>::with_user_event().build();
    event_loop.set_activation_policy(ActivationPolicy::Accessory);
    let proxy = Mutex::new(event_loop.create_proxy());
    let send = move |e: UserEvent| {
        let _ = proxy
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .send_event(e);
    };
    let send = std::sync::Arc::new(send);
    {
        let s = send.clone();
        GlobalHotKeyEvent::set_event_handler(Some(move |e| s(UserEvent::Hotkey(e))));
        let s = send.clone();
        MenuEvent::set_event_handler(Some(std::sync::Arc::new(move |e: MenuEvent| {
            s(UserEvent::Menu(e))
        })));
        let s = send.clone();
        TrayIconEvent::set_event_handler(Some(move |e| {
            if matches!(e, TrayIconEvent::Click { .. }) {
                s(UserEvent::TrayClicked);
            }
        }));
    }
    let s = send.clone();
    let worker = Worker::spawn(move |o, ms, seq| s(UserEvent::Applied(o, ms, seq)));

    // 메인 스레드에서 만든다(03 L1-3). 등록을 유지하려고 이벤트 루프가 끝날 때까지 붙잡아 둔다.
    let manager = GlobalHotKeyManager::new().ok();
    let path = config_path();
    let file_log = FileLog::default_path().map(FileLog::new);
    let mut ctl: Option<Controller> = None;
    let mut hotkey_ids: Vec<Option<u32>> = Vec::new();
    let mut tray: Option<TrayIcon> = None;
    let mut actions: Vec<(MenuId, Action)> = Vec::new();
    let mut shown: Vec<MenuItemSpec> = Vec::new();

    event_loop.run(move |event, _, flow| {
        *flow = ControlFlow::Wait;
        let Some(mtm) = MainThreadMarker::new() else {
            return;
        };
        match event {
            Event::NewEvents(StartCause::Init) => {
                let loaded = match &path {
                    Some(p) => config::load_or_create(p, hotkey_ok),
                    None => config::parse(config::DEFAULT_TOML, hotkey_ok),
                };
                let hotkeys: Vec<&str> = loaded
                    .config
                    .tabs
                    .iter()
                    .map(|t| t.hotkey.as_str())
                    .collect();
                hotkey_ids = match &manager {
                    Some(m) => register_all(&mut GlobalRegistrar(m), &hotkeys),
                    None => vec![None; hotkeys.len()],
                };
                let ok = hotkey_ids.iter().map(Option::is_some).collect();
                let errors = loaded.errors.iter().map(ToString::to_string).collect();
                let mut c = Controller::new(loaded.config, errors, ok);
                c.menu.trusted = permissions::is_trusted();
                ctl = Some(c);
            }
            Event::UserEvent(e) => {
                let Some(c) = ctl.as_mut() else { return };
                let mut env = MacEnv {
                    mtm,
                    worker: &worker,
                };
                match e {
                    UserEvent::Hotkey(h) if h.state == HotKeyState::Pressed => {
                        if let Some(i) = hotkey_ids.iter().position(|id| *id == Some(h.id)) {
                            c.switch(&mut env, i);
                        }
                    }
                    UserEvent::Hotkey(_) => {}
                    UserEvent::TrayClicked => c.menu_opened(&mut env),
                    UserEvent::Menu(m) => {
                        match actions
                            .iter()
                            .find(|(id, _)| *id == m.id)
                            .map(|(_, a)| a.clone())
                        {
                            Some(Action::Tab(i)) => c.switch(&mut env, i),
                            Some(Action::Reapply) => c.reapply(&mut env),
                            Some(Action::OpenPermission) => {
                                permissions::prompt();
                                permissions::open_settings();
                            }
                            Some(Action::OpenConfig) => {
                                if let Some(p) = &path {
                                    let _ = std::process::Command::new("/usr/bin/open")
                                        .arg("-t")
                                        .arg(p)
                                        .spawn();
                                }
                            }
                            Some(Action::Quit) => *flow = ControlFlow::Exit,
                            None => {}
                        }
                    }
                    UserEvent::Applied(Some(o), ms, seq) => {
                        let entries = c.applied(&o, seq);
                        if let Some(l) = &file_log
                            && !o.cancelled
                        {
                            l.write(now_ms(), ms, o.tab_index, &entries);
                        }
                    }
                    UserEvent::Applied(None, _, seq) => c.failed(seq),
                }
            }
            _ => {}
        }
        // 메뉴 내용이 바뀔 때만 다시 만든다(열려 있는 메뉴를 쓸데없이 바꾸지 않도록, 리뷰 I1).
        let Some(c) = &ctl else { return };
        let items = menu_model(&c.menu);
        if tray.is_none() || items != shown {
            let (menu, acts) = build_menu(&items);
            actions = acts;
            shown = items;
            // 아이콘 느낌표는 menu_model과 같은 상태(권한·경고)에서 나오므로 함께 바꾼다.
            let title = if c.menu.alert() { "▣!" } else { "▣" };
            match &tray {
                Some(t) => {
                    t.set_menu(Some(Box::new(menu)));
                    t.set_title(Some(title));
                }
                None => {
                    tray = TrayIconBuilder::new()
                        .with_title(title)
                        .with_menu(Box::new(menu))
                        .build()
                        .ok()
                }
            }
        }
    });
}
