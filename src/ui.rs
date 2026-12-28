use crate::{
    App as Core, Request, ResultUi, desktop,
    devices::{self, Device},
    inventory::{self, Row},
    messages::{expiry, translate},
};
use gpui_kit::component::{
    ActiveTheme, Disableable, Icon, IconName, Sizable, Theme, WindowExt,
    button::{Button, ButtonVariants},
    input::{Input, InputEvent, InputState},
    switch::Switch,
    tooltip::Tooltip,
};
use gpui_kit::{
    Bounds, Entity, ExternalPaths, FontWeight, Image, ImageFormat, TitlebarOptions, Window,
    WindowBounds, WindowOptions, div, img, prelude::*, px, rgb, size,
};
use std::{
    path::PathBuf,
    sync::Arc,
    time::{Duration, Instant},
};
use tokio::sync::{mpsc, oneshot};

mod dialogs;

pub enum Event {
    Show,
    Hide,
    Quit,
    Tick,
    Loaded(ResultUi<String>, ResultUi<u64>),
    DevicesChanged,
    Scanned(ResultUi<Vec<Device>>, bool),
    History(String, u64, ResultUi<Vec<Row>>),
    Picked(Option<PathBuf>),
    Wifi(ResultUi<()>),
    Verify(oneshot::Sender<String>),
    Reauth(String, oneshot::Sender<Option<zeroize::Zeroizing<String>>>),
    #[cfg(windows)]
    DownloadCoreAdi(oneshot::Sender<()>),
    Stage(String),
    Batch(usize, String),
    Finished(Result<String, String>, bool),
    AutoStart(String),
    AutoFinish(Option<String>),
    NotificationError,
}

enum Action {
    Install,
    Renew(String),
    All,
}

struct Ferry {
    core: Arc<Core>,
    tray: desktop::Tray,
    loaded: bool,
    hidden: bool,
    ru: bool,
    phones: Vec<Device>,
    selected: Option<String>,
    connection: &'static str,
    scanning: bool,
    rescan: bool,
    syncing: bool,
    revision: u64,
    last_sync: Option<Instant>,
    jobs: Vec<Row>,
    show_missing: bool,
    path: Option<PathBuf>,
    picking: bool,
    email: Entity<InputState>,
    password: Entity<InputState>,
    code: Entity<InputState>,
    reauth_password: Entity<InputState>,
    reply: Option<oneshot::Sender<String>>,
    reauth: Option<oneshot::Sender<Option<zeroize::Zeroizing<String>>>>,
    #[cfg(windows)]
    download: Option<oneshot::Sender<()>>,
    auto: bool,
    manual: bool,
    background: Option<String>,
    batch: String,
    status: String,
    error: bool,
    notification_error: bool,
    startup: Result<bool, ()>,
    renewal_hours: Option<u64>,
    renewal_error: Option<&'static str>,
    wifi: String,
    checking: bool,
    boat: Arc<Image>,
}

pub fn launch(core: Arc<Core>, mut rx: mpsc::UnboundedReceiver<Event>, hidden: bool) {
    let app = gpui_kit::application().with_assets(gpui_kit::assets::Assets);
    #[cfg(target_os = "macos")]
    {
        let events = core.events.clone();
        app.on_reopen(move |_| {
            let _ = events.send(Event::Show);
        });
    }
    app.run(move |cx| {
        gpui_kit::init(cx);
        let Ok(tray) = desktop::Tray::new(core.events.clone()) else {
            desktop::startup_error();
            return cx.quit();
        };
        let options = WindowOptions {
            titlebar: Some(TitlebarOptions {
                title: Some("Ferry".into()),
                ..Default::default()
            }),
            window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
                None,
                size(px(680.), px(574.)),
                cx,
            ))),
            window_min_size: Some(size(px(610.), px(480.))),
            show: !hidden,
            focus: !hidden,
            ..Default::default()
        };
        let opening = gpui_kit::open_window(options, cx, move |w, cx| {
            let events = core.events.clone();
            #[cfg(feature = "sandbox")]
            if std::env::args_os().any(|a| a == "--demo") {
                cx.observe_keystrokes(|event, w, _| {
                    if event.keystroke.key == "f8"
                        && let Ok(image) = w.render_to_image()
                    {
                        let _ = image.save("fixture.png");
                    }
                })
                .detach();
            }
            w.on_window_should_close(cx, move |_, _| {
                let _ = events.send(Event::Hide);
                false
            });
            cx.new(|cx| {
                let mut view = Ferry::new(core, tray, hidden, w, cx);
                cx.spawn_in(w, async move |view, cx| {
                    while let Some(event) = rx.recv().await {
                        if view
                            .update_in(cx, |v, w, cx| v.handle(event, w, cx))
                            .is_err()
                        {
                            break;
                        }
                    }
                })
                .detach();
                let events = view.core.events.clone();
                if !cfg!(feature = "sandbox") || !std::env::args_os().any(|a| a == "--demo") {
                    tokio::spawn(desktop::monitor(view.core.clone()));
                }
                tokio::spawn(async move {
                    loop {
                        tokio::time::sleep(Duration::from_secs(10)).await;
                        if events.send(Event::Tick).is_err() {
                            break;
                        }
                    }
                });
                let core = view.core.clone();
                tokio::task::spawn_blocking(move || {
                    let lang = crate::language(&core, None);
                    let hours = core.renewal_hours();
                    let _ = core.events.send(Event::Loaded(lang, hours));
                });
                view.scan(true);
                view
            })
        });
        cx.spawn(async move |cx| {
            if opening.await.is_err() {
                desktop::startup_error();
                cx.update(|cx| cx.quit());
            }
        })
        .detach();
    });
}

fn theme(w: &mut Window, cx: &mut gpui_kit::App) {
    Theme::sync_system_appearance(Some(w), cx);
    #[cfg(feature = "sandbox")]
    if std::env::args_os().any(|a| a == "--light") {
        Theme::change(gpui_kit::component::ThemeMode::Light, Some(w), cx);
    }
    Theme::update(cx, |t| {
        #[cfg(windows)]
        {
            t.font_family = "Segoe UI".into();
        }
        t.radius = px(6.);
    });
}

fn selected(phones: &[Device], previous: Option<&str>) -> Option<String> {
    previous.map(str::to_owned).or_else(|| {
        if let [phone] = phones {
            Some(phone.3.clone())
        } else {
            None
        }
    })
}

fn valid_code(s: &str) -> bool {
    s.len() <= 6 && s.bytes().all(|c| c.is_ascii_digit())
}

impl Ferry {
    fn new(
        core: Arc<Core>,
        tray: desktop::Tray,
        hidden: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        theme(w, cx);
        cx.observe_window_appearance(w, |_, w, cx| theme(w, cx))
            .detach();
        tray.localize(false);
        let password = cx.new(|cx| InputState::new(w, cx).masked(true));
        let code = cx.new(|cx| InputState::new(w, cx).validate(|s, _| valid_code(s)));
        let reauth_password = cx.new(|cx| InputState::new(w, cx).masked(true));
        cx.subscribe_in(&password, w, |this, _, e: &InputEvent, w, cx| {
            if matches!(e, InputEvent::PressEnter { .. }) {
                this.start(Action::Install, w, cx);
            }
        })
        .detach();
        cx.subscribe_in(&code, w, |this, _, e: &InputEvent, w, cx| {
            if matches!(e, InputEvent::PressEnter { .. }) && this.answer(true, w, cx) {
                w.close_dialog(cx);
            }
        })
        .detach();
        cx.subscribe_in(&reauth_password, w, |this, _, e: &InputEvent, w, cx| {
            if matches!(e, InputEvent::PressEnter { .. }) && this.answer_reauth(true, w, cx) {
                w.close_dialog(cx);
            }
        })
        .detach();
        Self {
            core,
            tray,
            loaded: false,
            hidden,
            ru: false,
            phones: vec![],
            selected: None,
            connection: "",
            scanning: false,
            rescan: false,
            syncing: false,
            revision: 0,
            last_sync: None,
            jobs: vec![],
            show_missing: false,
            path: None,
            picking: false,
            email: cx.new(|cx| InputState::new(w, cx)),
            password,
            code,
            reauth_password,
            reply: None,
            reauth: None,
            #[cfg(windows)]
            download: None,
            auto: false,
            manual: false,
            background: None,
            batch: String::new(),
            error: false,
            status: String::new(),
            notification_error: false,
            startup: Ok(false),
            renewal_hours: None,
            renewal_error: None,
            wifi: String::new(),
            checking: false,
            boat: Arc::new(Image::from_bytes(
                ImageFormat::Svg,
                include_bytes!("../icons/boat.svg").to_vec(),
            )),
        }
    }

    fn t(&self, en: &'static str, ru: &'static str) -> &'static str {
        if self.ru { ru } else { en }
    }
    fn busy(&self) -> bool {
        self.manual || self.background.is_some()
    }
    fn phone(&self) -> Option<&Device> {
        self.phones
            .iter()
            .find(|p| Some(&p.3) == self.selected.as_ref())
    }
    fn notice(&mut self, s: impl Into<String>, error: bool) {
        self.status = s.into();
        self.error = error;
    }
    fn fail(&mut self, s: &str) {
        self.notice(translate(s, self.ru), true);
    }
    fn clear_password(&self, w: &mut Window, cx: &mut Context<Self>) {
        self.password
            .update(cx, |input, cx| input.set_value("", w, cx));
    }
    fn scan(&mut self, force: bool) {
        if self.hidden || self.busy() {
            return;
        }
        if self.scanning || self.syncing {
            self.rescan = true;
            return;
        }
        self.rescan = false;
        #[cfg(feature = "sandbox")]
        if std::env::args_os().any(|a| a == "--demo") {
            self.demo();
            return;
        }
        self.scanning = true;
        let events = self.core.events.clone();
        tokio::spawn(async move {
            let _ = events.send(Event::Scanned(devices::devices().await, force));
        });
    }
    fn history(&mut self) {
        let Some(device) = self.phone().map(|p| p.3.clone()) else {
            return;
        };
        self.revision += 1;
        let revision = self.revision;
        self.syncing = true;
        let core = self.core.clone();
        tokio::spawn(async move {
            let rows = inventory::rows(&core, &device).await;
            let _ = core.events.send(Event::History(device, revision, rows));
        });
    }
    fn changed_phone(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.jobs.clear();
        self.auto = false;
        self.last_sync = None;
        self.show_missing = false;
        self.clear_password(w, cx);
        self.revision += 1;
        self.syncing = false;
        self.notice("", false);
    }
    fn select_file(&mut self, paths: &[PathBuf]) {
        if self.busy() || self.picking {
            return;
        }
        self.path = None;
        if let [file] = paths
            && crate::ipa::local_ipa(file)
        {
            self.path = Some(file.clone());
            self.notice("", false);
        } else {
            self.notice(
                self.t(
                    "Choose one local .ipa file.",
                    "Выберите один локальный файл .ipa.",
                ),
                true,
            );
        }
    }
    fn handle(&mut self, event: Event, w: &mut Window, cx: &mut Context<Self>) {
        match event {
            Event::Quit if !self.manual && self.core.lock.try_lock().is_ok() => return cx.quit(),
            Event::Show | Event::Quit => {
                self.hidden = false;
                desktop::visible(w, true, cx);
                self.scan(true);
            }
            Event::Hide => {
                self.hidden = true;
                #[cfg(windows)]
                self.download.take();
                self.clear_password(w, cx);
                self.answer(false, w, cx);
                self.answer_reauth(false, w, cx);
                w.close_all_dialogs(cx);
                desktop::visible(w, false, cx);
            }
            Event::Tick => {
                if self.hidden
                    || w.has_active_dialog(cx)
                    || self.scanning
                    || self.syncing
                    || self
                        .last_sync
                        .is_some_and(|t| t.elapsed() < Duration::from_secs(55))
                {
                    return;
                }
                self.scan(false);
            }
            Event::Loaded(lang, hours) => {
                self.loaded = true;
                self.ru = lang.as_deref() == Ok("ru");
                self.tray.localize(self.ru);
                self.renewal_hours = hours.ok();
                self.renewal_error = hours.err();
                if let Some(error) = lang.err().or(self.renewal_error)
                    && self.status.is_empty()
                {
                    self.fail(error);
                }
            }
            Event::DevicesChanged => self.scan(true),
            Event::Scanned(result, force) => {
                self.scanning = false;
                if self.busy() {
                    return;
                }
                let previous = self.phone().map(|p| p.3.clone());
                self.connection = result.as_ref().err().copied().unwrap_or_default();
                self.phones = result.unwrap_or_default();
                self.selected = selected(&self.phones, self.selected.as_deref());
                if previous.as_ref() != self.phone().map(|p| &p.3) {
                    self.changed_phone(w, cx);
                }
                if self.rescan {
                    self.scan(true);
                } else if force
                    || self
                        .last_sync
                        .is_none_or(|t| t.elapsed() >= Duration::from_secs(55))
                {
                    self.history();
                }
            }
            Event::History(device, revision, result) => {
                if revision != self.revision || !self.phone().is_some_and(|p| p.3 == device) {
                    return;
                }
                self.syncing = false;
                self.last_sync = Some(Instant::now());
                match result {
                    Ok(rows) => self.jobs = rows,
                    Err(e) => {
                        self.jobs.clear();
                        self.fail(e);
                    }
                }
                if self.rescan {
                    self.scan(true);
                }
            }
            Event::Picked(file) => {
                self.picking = false;
                if let Some(path) = file {
                    self.select_file(&[path]);
                }
            }
            Event::Verify(reply) => {
                self.hidden = false;
                desktop::visible(w, true, cx);
                self.reply = Some(reply);
                self.verify_dialog(w, cx);
            }
            Event::Reauth(email, reply) => {
                self.hidden = false;
                desktop::visible(w, true, cx);
                self.reauth = Some(reply);
                self.reauth_dialog(&email, w, cx);
            }
            #[cfg(windows)]
            Event::DownloadCoreAdi(reply) => {
                if self.manual
                    && self.background.is_none()
                    && !self.hidden
                    && !w.has_active_dialog(cx)
                {
                    self.download = Some(reply);
                    self.download_dialog(w, cx);
                }
            }
            Event::Wifi(result) => {
                self.checking = false;
                self.wifi = match result {
                    Ok(()) => self
                        .t(
                            "Wi-Fi connected. Installation services are available.",
                            "Связь по Wi-Fi есть. Службы установки доступны.",
                        )
                        .into(),
                    Err(e) => translate(e, self.ru),
                };
                cx.refresh_windows();
            }
            Event::Stage(text) => self.notice(translate(&text, self.ru), false),
            Event::Batch(i, name) => self.batch = format!("{} · {name} · ", i + 1),
            Event::Finished(result, install) => {
                self.manual = false;
                if self.reply.is_some() {
                    self.answer(false, w, cx);
                    w.close_dialog(cx);
                }
                if self.reauth.is_some() {
                    self.answer_reauth(false, w, cx);
                    w.close_dialog(cx);
                }
                match result {
                    Ok(message) => {
                        if install {
                            self.path = None;
                            self.auto = false;
                        }
                        self.notice(message, false);
                    }
                    Err(e) => {
                        self.notice(format!("{}{}", self.batch, translate(&e, self.ru)), true)
                    }
                }
                self.batch.clear();
                self.scan(true);
            }
            Event::AutoStart(device) => {
                self.background = Some(device);
                self.notice(self.t("Renewing…", "Автопродление…"), false);
            }
            Event::AutoFinish(error) => {
                let other = self.background.take() != self.selected;
                if let Some(e) = error {
                    let prefix = if other {
                        self.t("Another iPhone · ", "Другой iPhone · ")
                    } else {
                        ""
                    };
                    self.notice(format!("{prefix}{}", translate(&e, self.ru)), true);
                } else {
                    self.notice(
                        if other {
                            self.t(
                                "Renewed on another iPhone.",
                                "Подпись продлена на другом iPhone.",
                            )
                        } else {
                            self.t("Signature renewed.", "Подпись продлена.")
                        },
                        false,
                    );
                }
                self.scan(true);
            }
            Event::NotificationError => self.notification_error = true,
        }
        cx.notify();
    }

    fn start(&mut self, action: Action, w: &mut Window, cx: &mut Context<Self>) {
        if self.busy() || self.picking || self.syncing || w.has_active_dialog(cx) {
            return;
        }
        let Some(device) = self.phone().map(|p| p.3.clone()) else {
            return;
        };
        let install = matches!(action, Action::Install);
        if install && self.path.is_none() {
            return;
        }
        #[cfg(feature = "sandbox")]
        if std::env::args_os().any(|a| a == "--demo") {
            let (send, _) = oneshot::channel();
            self.reply = Some(send);
            self.verify_dialog(w, cx);
            return;
        }
        let mut active = self
            .jobs
            .iter()
            .filter(|j| j.device == device && j.installed == Some(true));
        let (ids, login) = match &action {
            Action::Install => (vec![], true),
            Action::Renew(id) => {
                let Some(row) = active.find(|j| j.id == *id) else {
                    return;
                };
                (vec![], !row.auto)
            }
            Action::All => {
                let login = active.clone().any(|j| !j.auto);
                (active.map(|j| j.id.clone()).collect::<Vec<_>>(), login)
            }
        };
        let (email, password) = if login {
            let email = self.email.read(cx).value().trim().to_owned();
            if email.is_empty() || self.password.read(cx).value().is_empty() {
                self.fail(crate::LOGIN);
                let field = if email.is_empty() {
                    &self.email
                } else {
                    &self.password
                };
                field.update(cx, |s, cx| s.focus(w, cx));
                cx.notify();
                return;
            }
            (
                Some(email),
                Some(zeroize::Zeroizing::new(
                    self.password.read(cx).value().to_string(),
                )),
            )
        } else {
            (None, None)
        };
        self.clear_password(w, cx);
        self.manual = true;
        self.notice(
            self.t("Checking connection…", "Проверяем подключение…"),
            false,
        );
        let core = self.core.clone();
        let ru = self.ru;
        let path = self.path.clone();
        let auto = self.auto;
        tokio::spawn(async move {
            let result = if matches!(action, Action::All) {
                let count = ids.len();
                crate::renew_all(&core, device, ids, email, password)
                    .await
                    .map(|()| {
                        if ru {
                            format!("Продлено: {count}.")
                        } else {
                            format!("Renewed: {count}.")
                        }
                    })
            } else {
                let renew = if let Action::Renew(id) = action {
                    Some(id)
                } else {
                    None
                };
                let req = Request {
                    interactive: true,
                    device,
                    path,
                    email,
                    password,
                    renew,
                    auto: install.then_some(auto),
                };
                crate::install(&core, req)
                    .await
                    .map(|name| match (ru, install) {
                        (false, true) => {
                            format!("{name} installed. Enable Developer Mode on iOS 16 or later.")
                        }
                        (true, true) => format!(
                            "Установлено: {name}. На iOS 16 и новее включите режим разработчика."
                        ),
                        (true, false) => format!("Подпись {name} продлена."),
                        (false, false) => format!("{name} renewed."),
                    })
            };
            let _ = core.events.send(Event::Finished(result, install));
        });
        cx.notify();
    }
}

fn row() -> gpui_kit::Div {
    div().flex().items_center().gap_2()
}
fn column() -> gpui_kit::Div {
    div().flex().flex_col()
}

impl Render for Ferry {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let compact = w.viewport_size().height < px(520.);
        let t = |en, ru| self.t(en, ru);
        let busy = self.busy();
        let muted = if cx.theme().is_dark() {
            rgb(0xb7b7b7)
        } else {
            rgb(0x606060)
        };
        let border = cx.theme().border;
        let phone = self.phone();
        let choose = self.phones.len() > 1 || (phone.is_none() && !self.phones.is_empty());
        let refresh = t("Rescan devices", "Найти iPhone");
        let settings = t("Settings", "Настройки");
        let header = row()
            .justify_between()
            .min_h(px(48.))
            .child(
                row()
                    .flex_1()
                    .min_w_0()
                    .child(
                        Icon::empty()
                            .data(include_bytes!("../icons/phone.svg"))
                            .size(px(19.)),
                    )
                    .when(choose, |el| {
                        el.child(
                            Button::new("device")
                                .ghost()
                                .max_w(px(185.))
                                .dropdown_caret(true)
                                .label(phone.map(|p| p.0.clone()).unwrap_or_else(|| {
                                    t("Choose iPhone", "Выберите iPhone").into()
                                }))
                                .disabled(busy)
                                .on_click(cx.listener(|v, _, w, cx| v.devices_dialog(w, cx))),
                        )
                    })
                    .when(!choose, |el| {
                        el.child(div().truncate().font_weight(FontWeight::SEMIBOLD).child(
                            phone.map(|p| p.0.clone()).unwrap_or_else(|| {
                                if self.connection.is_empty() {
                                    t("Looking for iPhone…", "Поиск iPhone…")
                                } else {
                                    t("No iPhone connected", "iPhone не подключён")
                                }
                                .into()
                            }),
                        ))
                    })
                    .when_some(phone, |el, p| {
                        el.child(div().text_size(px(14.)).text_color(muted).child(format!(
                            "iOS {} · {}",
                            p.1,
                            if p.2 { "USB" } else { "Wi-Fi" }
                        )))
                    })
                    .child(
                        Button::new("refresh")
                            .ghost()
                            .small()
                            .icon(IconName::RefreshCw)
                            .accessibility_label(refresh)
                            .tooltip(refresh)
                            .disabled(busy || self.scanning || self.syncing)
                            .on_click(cx.listener(|v, _, _, cx| {
                                v.scan(true);
                                cx.notify();
                            })),
                    ),
            )
            .child(
                row()
                    .gap_1()
                    .child(
                        Button::new("language")
                            .ghost()
                            .label(t("RU", "EN"))
                            .disabled(busy || !self.loaded)
                            .on_click(cx.listener(|v, _, _, cx| {
                                let locale = v.t("ru", "en");
                                match crate::language(&v.core, Some(locale.into())) {
                                    Ok(_) => {
                                        v.ru = !v.ru;
                                        v.tray.localize(v.ru);
                                        v.notice("", false);
                                    }
                                    Err(e) => v.fail(e),
                                }
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new("privacy")
                            .ghost()
                            .label(t("Privacy", "Данные"))
                            .disabled(busy || !self.loaded)
                            .on_click(cx.listener(|v, _, w, cx| v.privacy_dialog(w, cx))),
                    )
                    .child(
                        Button::new("settings")
                            .ghost()
                            .icon(IconName::Settings)
                            .accessibility_label(settings)
                            .tooltip(settings)
                            .disabled(busy || !self.loaded)
                            .on_click(cx.listener(|v, _, w, cx| v.settings_dialog(w, cx))),
                    ),
            );
        let pick = t("Choose IPA", "Выберите IPA");
        let file = self
            .path
            .as_ref()
            .and_then(|p| p.file_name())
            .map(|s| s.to_string_lossy().into_owned());
        let dropzone = div()
            .id("drop")
            .w_full()
            .rounded_lg()
            .border_1()
            .border_color(border)
            .bg(if cx.theme().is_dark() {
                rgb(0x242424)
            } else {
                rgb(0xf9f9f9)
            })
            .drag_over::<ExternalPaths>(|el, _, _, cx| {
                el.bg(cx.theme().accent).border_color(cx.theme().foreground)
            })
            .child(
                Button::new("browse")
                    .ghost()
                    .w_full()
                    .h(px(if compact { 64. } else { 82. }))
                    .accessibility_label(pick)
                    .disabled(busy || self.picking)
                    .child(
                        row()
                            .gap_3()
                            .child(img(self.boat.clone()).w(px(40.)).h(px(26.)))
                            .when_some(file, |el, s| {
                                el.child(div().max_w(px(280.)).truncate().child(s))
                            })
                            .child(div().underline().child(if self.path.is_some() {
                                t("Replace", "Заменить")
                            } else {
                                pick
                            }))
                            .when(self.path.is_none(), |el| {
                                el.child(
                                    div()
                                        .text_color(muted)
                                        .child(t("or drop it here", "или перетащите сюда")),
                                )
                            }),
                    )
                    .on_click(cx.listener(|v, _, _, cx| {
                        v.picking = true;
                        let events = v.core.events.clone();
                        tokio::spawn(async move {
                            let _ = events.send(Event::Picked(crate::browse().await));
                        });
                        cx.notify();
                    })),
            );
        let field = |label: &'static str, input: &Entity<InputState>| {
            column()
                .gap_1()
                .flex_1()
                .min_w_0()
                .child(
                    div()
                        .text_size(px(14.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(label),
                )
                .child(
                    Input::new(input)
                        .aria_label(label)
                        .disabled(busy)
                        .h(px(38.)),
                )
        };
        let install = t("Install on iPhone", "Установить на iPhone");
        let actions = row()
            .justify_between()
            .min_h(px(42.))
            .child(
                column()
                    .flex_1()
                    .gap(px(6.))
                    .child(
                        Switch::new("auto")
                            .label(t("Auto-renew", "Автопродление"))
                            .checked(self.auto)
                            .disabled(busy)
                            .on_change(cx.listener(|v, checked: &bool, _, cx| {
                                v.auto = *checked;
                                cx.notify();
                            })),
                    )
                    .when(self.auto, |el| {
                        el.child(
                            div()
                                .text_size(px(13.))
                                .line_height(px(18.))
                                .text_color(muted)
                                .child(t(
                                    "Saves your Apple ID and developer token on this computer.",
                                    "Сохранит Apple ID и токен разработчика на этом компьютере.",
                                )),
                        )
                    }),
            )
            .child(
                Button::new("install")
                    .primary()
                    .h(px(38.))
                    .px_5()
                    .label(install)
                    .disabled(
                        busy || self.syncing
                            || self.picking
                            || phone.is_none()
                            || self.path.is_none(),
                    )
                    .on_click(cx.listener(|v, _, w, cx| v.start(Action::Install, w, cx))),
            );
        let active = self
            .jobs
            .iter()
            .filter(|j| j.installed == Some(true))
            .count();
        let missing = self
            .jobs
            .iter()
            .filter(|j| j.installed == Some(false))
            .count();
        let mut apps = column()
            .border_t_1()
            .border_color(border)
            .pt_3()
            .child(
                row()
                    .justify_between()
                    .h(px(42.))
                    .child(
                        div()
                            .text_size(px(18.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(t("My apps", "Мои приложения")),
                    )
                    .when(active > 1, |el| {
                        el.child(
                            Button::new("all")
                                .label(t("Renew All", "Продлить все"))
                                .disabled(busy || self.syncing)
                                .on_click(cx.listener(|v, _, w, cx| v.start(Action::All, w, cx))),
                        )
                    }),
            )
            .when(self.jobs.len() == missing, |el| {
                el.child(
                    div()
                        .py_3()
                        .text_size(px(14.))
                        .line_height(px(21.))
                        .text_color(muted)
                        .child(if self.syncing {
                            t("Checking apps…", "Проверка приложений…").into()
                        } else if phone.is_some() {
                            t(
                                "No apps installed with Ferry on this iPhone.",
                                "На этом iPhone нет приложений, установленных через Ferry.",
                            )
                            .into()
                        } else if choose {
                            t(
                                "Choose an iPhone above to see its apps.",
                                "Выберите iPhone вверху, чтобы увидеть приложения.",
                            )
                            .into()
                        } else if self.connection.is_empty() {
                            String::new()
                        } else {
                            translate(self.connection, self.ru)
                        }),
                )
            })
            .when(self.jobs.iter().any(|j| j.installed.is_none()), |el| {
                el.child(
                    div()
                        .text_color(muted)
                        .child(translate(inventory::UNAVAILABLE, self.ru)),
                )
            });
        let now = chrono::Utc::now().timestamp().max(0) as u64;
        let cutoff = desktop::renewal_cutoff(now, self.renewal_hours.unwrap_or(0));
        for absent in [false, true] {
            if absent && missing > 0 {
                apps = apps.child(
                    row().child(
                        Button::new("missing")
                            .ghost()
                            .small()
                            .dropdown_caret(true)
                            .label(format!(
                                "{} ({missing})",
                                t("Not on this iPhone", "Нет на этом iPhone")
                            ))
                            .on_click(cx.listener(|v, _, _, cx| {
                                v.show_missing = !v.show_missing;
                                cx.notify();
                            })),
                    ),
                );
                if !self.show_missing {
                    break;
                }
            }
            for (i, j) in self
                .jobs
                .iter()
                .enumerate()
                .filter(|(_, j)| (j.installed == Some(false)) == absent)
            {
                let id = j.id.clone();
                let remove = (j.device.clone(), j.id.clone(), j.name.clone());
                let title = format!("{} · {}", j.name, j.id);
                let date = j
                    .expires
                    .and_then(|ts| chrono::DateTime::from_timestamp(ts.try_into().ok()?, 0))
                    .map(|date| {
                        date.with_timezone(&chrono::Local)
                            .format("%d.%m.%Y %H:%M")
                            .to_string()
                    });
                let version = j.version.as_ref().filter(|s| !s.trim().is_empty());
                let renew = t("Renew", "Продлить");
                let forget = t("Remove from history", "Убрать из истории");
                apps = apps.child(
                    row()
                        .min_h(px(44.))
                        .child(
                            row()
                                .flex_1()
                                .min_w_0()
                                .id(("app", i))
                                .tooltip(move |w, cx| Tooltip::new(title.clone()).build(w, cx))
                                .child(div().truncate().child(j.name.clone()))
                                .when_some(version, |el, s| {
                                    el.child(
                                        div()
                                            .flex_shrink_0()
                                            .max_w(px(90.))
                                            .truncate()
                                            .rounded_full()
                                            .px_2()
                                            .py(px(2.))
                                            .text_size(px(12.))
                                            .text_color(muted)
                                            .bg(cx.theme().muted)
                                            .child(s.clone()),
                                    )
                                })
                                .when(j.auto && !absent, |el| {
                                    el.child(
                                        Icon::empty()
                                            .data(include_bytes!("../icons/repeat.svg"))
                                            .small()
                                            .text_color(muted),
                                    )
                                }),
                        )
                        .when(!absent, |el| {
                            el.child(
                                div()
                                    .id(("expiry", i))
                                    .w(px(180.))
                                    .text_size(px(14.))
                                    .text_color(muted)
                                    .when_some(date, |el, date| {
                                        el.tooltip(move |w, cx| {
                                            Tooltip::new(date.clone()).build(w, cx)
                                        })
                                    })
                                    .when(j.expires.is_some_and(|end| end <= cutoff), |el| {
                                        el.font_weight(FontWeight::SEMIBOLD)
                                            .text_color(cx.theme().foreground)
                                    })
                                    .child(if j.installed == Some(true) {
                                        expiry(j.expires, now, self.ru)
                                    } else {
                                        t("Unverified", "Не проверено").into()
                                    }),
                            )
                            .child(
                                Button::new(("renew", i))
                                    .ghost()
                                    .label(renew)
                                    .accessibility_label(format!("{renew} {}", j.name))
                                    .disabled(busy || self.syncing || j.installed != Some(true))
                                    .on_click(cx.listener(move |v, _, w, cx| {
                                        v.start(Action::Renew(id.clone()), w, cx)
                                    })),
                            )
                        })
                        .child(
                            Button::new(("remove", i))
                                .ghost()
                                .small()
                                .tooltip(forget)
                                .accessibility_label(format!("{forget}: {}", j.name))
                                .icon(Icon::empty().data(include_bytes!("../icons/trash.svg")))
                                .disabled(busy)
                                .on_click(cx.listener(move |v, _, w, cx| {
                                    v.remove_dialog(Some(remove.clone()), w, cx)
                                })),
                        ),
                );
            }
        }
        let prefix = if self
            .background
            .as_ref()
            .is_some_and(|id| Some(id) != self.selected.as_ref())
        {
            t("Another iPhone · ", "Другой iPhone · ")
        } else {
            ""
        };
        column()
            .id("main")
            .size_full()
            .overflow_y_scroll()
            .bg(cx.theme().background)
            .text_color(cx.theme().foreground)
            .text_size(px(15.))
            .on_drop(cx.listener(|v, paths: &ExternalPaths, w, cx| {
                if !w.has_active_dialog(cx) {
                    v.select_file(&paths.0);
                    cx.notify();
                }
            }))
            .child(
                column()
                    .flex_shrink_0()
                    .px(px(28.))
                    .pt(px(12.))
                    .pb_5()
                    .gap_4()
                    .when(compact, |el| el.gap_3().pt_1().pb_2())
                    .child(header)
                    .child(dropzone)
                    .child(
                        row()
                            .gap_4()
                            .child(field("Apple ID", &self.email))
                            .child(field(t("Password", "Пароль"), &self.password)),
                    )
                    .child(actions)
                    .when(!self.status.is_empty(), |el| {
                        let error = if self.error {
                            t("Error: ", "Ошибка: ")
                        } else {
                            ""
                        };
                        el.child(
                            div()
                                .text_size(px(14.))
                                .line_height(px(21.))
                                .when(self.error, |el| el.font_weight(FontWeight::SEMIBOLD))
                                .child(format!("{prefix}{error}{}{}", self.batch, self.status)),
                        )
                    })
                    .when(self.notification_error, |el| {
                        el.child(t(
                            "Could not show a notification.",
                            "Не удалось показать уведомление.",
                        ))
                    })
                    .child(apps),
            )
    }
}

#[cfg(feature = "sandbox")]
impl Ferry {
    fn demo(&mut self) {
        if !self.phones.is_empty() {
            return;
        }
        self.phones = vec![("My iPhone".into(), "27.2".into(), true, "demo".into())];
        self.selected = Some("demo".into());
        self.jobs = [
            ("Orchard", "1.4.0", 144),
            ("Field Notes", "2.3", 13),
            ("Radio", "1.0", 72),
        ]
        .into_iter()
        .map(|(name, version, hours)| Row {
            name: name.into(),
            id: name.into(),
            device: "demo".into(),
            expires: Some(chrono::Utc::now().timestamp() as u64 + 3600 * hours),
            installed: Some(true),
            version: Some(version.into()),
            auto: name == "Orchard",
        })
        .collect();
    }
}

#[cfg(test)]
mod tests {
    use super::{selected, valid_code};
    #[test]
    fn disconnect_never_redirects_an_install() {
        let phone = |id: &str| ("iPhone".into(), "17".into(), true, id.to_owned());
        assert_eq!(selected(&[phone("a"), phone("b")], None), None);
        assert_eq!(selected(&[phone("b")], Some("a")).as_deref(), Some("a"));
        assert_eq!(selected(&[phone("b")], None).as_deref(), Some("b"));
    }
    #[test]
    fn verification_accepts_only_up_to_six_ascii_digits() {
        assert!(valid_code("001203"));
        assert!(!valid_code("1234567") && !valid_code("1 2") && !valid_code("４"));
    }
}
