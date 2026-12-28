use super::*;
use gpui_kit::component::{
    Selectable,
    button::{ButtonGroup, ButtonVariant},
    dialog::{Dialog, DialogButtonProps},
};

fn panel(dialog: Dialog, title: &'static str) -> Dialog {
    dialog.centered().w(px(504.)).px_6().py_5().title(title)
}

fn body(cx: &gpui_kit::App) -> gpui_kit::Div {
    column()
        .flex_shrink_0()
        .pt_2()
        .gap_3()
        .text_size(px(14.))
        .line_height(px(21.))
        .text_color(if cx.theme().is_dark() {
            rgb(0xc4c4c4)
        } else {
            rgb(0x505050)
        })
}

fn done(label: &'static str) -> Button {
    Button::new("done")
        .primary()
        .min_w(px(80.))
        .label(label)
        .on_click(|_, w, cx| w.close_dialog(cx))
}

impl Ferry {
    #[cfg(windows)]
    pub(super) fn download_dialog(&self, w: &mut Window, cx: &mut Context<Self>) {
        let title = self.t("Download CoreADI?", "Скачать CoreADI?");
        let text = self.t(
            "Ferry needs this Apple component to sign in. Download it once from sharebin.eu (3.5 MB)? This third-party site sees your IP address. Ferry sends no account or device details and checks the file before use.",
            "Для входа нужен компонент Apple. Скачать его один раз с sharebin.eu (3,5 МБ)? Сторонний сайт увидит ваш IP-адрес. Ferry не отправляет ему данные аккаунта или телефона и проверит файл перед запуском.",
        );
        let ok = self.t("Download", "Скачать");
        let cancel = self.t("Cancel", "Отмена");
        let view = cx.entity();
        w.open_alert_dialog(cx, move |dialog, _, _| {
            let approve = view.clone();
            let dismiss = view.clone();
            dialog
                .confirm()
                .centered()
                .px_6()
                .py_5()
                .title(title)
                .description(text)
                .button_props(
                    DialogButtonProps::default()
                        .ok_text(ok)
                        .cancel_text(cancel)
                        .ok_variant(ButtonVariant::Secondary),
                )
                .on_ok(move |_, _, cx| {
                    if let Some(send) = approve.update(cx, |v, _| v.download.take()) {
                        let _ = send.send(());
                    }
                    true
                })
                .on_close(move |_, _, cx| dismiss.update(cx, |v, _| v.download = None))
        });
    }

    pub(super) fn answer(&mut self, submit: bool, w: &mut Window, cx: &mut Context<Self>) -> bool {
        let value = if submit {
            self.code.read(cx).value().to_string()
        } else {
            String::new()
        };
        if submit && (value.len() != 6 || !valid_code(&value)) {
            return false;
        }
        self.code.update(cx, |field, cx| field.set_value("", w, cx));
        if let Some(reply) = self.reply.take() {
            let _ = reply.send(value);
        }
        true
    }

    pub(super) fn verify_dialog(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let view = cx.entity();
        let code = self.code.clone();
        let title = self.t("Verify your Apple ID", "Подтвердите вход");
        let text = self.t(
            "Enter the six-digit code from your trusted device.",
            "Введите шестизначный код с доверенного устройства.",
        );
        let cancel = self.t("Cancel", "Отмена");
        let verify = self.t("Verify", "Подтвердить");
        w.open_dialog(cx, move |dialog, _, cx| {
            let send = view.clone();
            let abort = view.clone();
            panel(dialog, title)
                .w(px(430.))
                .overlay_closable(false)
                .child(
                    body(cx)
                        .pt_1()
                        .child(text)
                        .child(Input::new(&code).aria_label(text)),
                )
                .on_ok({
                    let view = view.clone();
                    move |_, w, cx| view.update(cx, |v, cx| v.answer(true, w, cx))
                })
                .footer(
                    row()
                        .justify_end()
                        .child(
                            Button::new("cancel")
                                .label(cancel)
                                .on_click(move |_, w, cx| {
                                    abort.update(cx, |v, cx| v.answer(false, w, cx));
                                    w.close_dialog(cx);
                                }),
                        )
                        .child(Button::new("verify").label(verify).primary().on_click(
                            move |_, w, cx| {
                                if send.update(cx, |v, cx| v.answer(true, w, cx)) {
                                    w.close_dialog(cx);
                                }
                            },
                        )),
                )
                .on_cancel({
                    let view = view.clone();
                    move |_, w, cx| view.update(cx, |v, cx| v.answer(false, w, cx))
                })
        });
        self.code.update(cx, |field, cx| field.focus(w, cx));
    }

    pub(super) fn answer_reauth(
        &mut self,
        submit: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let value = if submit {
            let pass = self.reauth_password.read(cx).value().to_string();
            if pass.is_empty() {
                return false;
            }
            Some(zeroize::Zeroizing::new(pass))
        } else {
            None
        };
        self.reauth_password
            .update(cx, |field, cx| field.set_value("", w, cx));
        if let Some(reply) = self.reauth.take() {
            let _ = reply.send(value);
        }
        true
    }

    pub(super) fn reauth_dialog(&mut self, email: &str, w: &mut Window, cx: &mut Context<Self>) {
        let view = cx.entity();
        let password = self.reauth_password.clone();
        let title = self.t("Sign in again", "Войдите повторно");
        let text = if self.ru {
            format!("Сессия Apple ID ({email}) истекла. Введите пароль для продолжения.")
        } else {
            format!("Your Apple ID session ({email}) expired. Enter your password to continue.")
        };
        let cancel = self.t("Cancel", "Отмена");
        let ok = self.t("Sign in", "Войти");
        w.open_dialog(cx, move |dialog, _, cx| {
            let send = view.clone();
            let abort = view.clone();
            panel(dialog, title)
                .w(px(430.))
                .overlay_closable(false)
                .child(
                    body(cx)
                        .pt_1()
                        .child(text.clone())
                        .child(Input::new(&password).aria_label(text.clone())),
                )
                .on_ok({
                    let view = view.clone();
                    move |_, w, cx| view.update(cx, |v, cx| v.answer_reauth(true, w, cx))
                })
                .footer(
                    row()
                        .justify_end()
                        .child(
                            Button::new("cancel")
                                .label(cancel)
                                .on_click(move |_, w, cx| {
                                    abort.update(cx, |v, cx| v.answer_reauth(false, w, cx));
                                    w.close_dialog(cx);
                                }),
                        )
                        .child(Button::new("signin").label(ok).primary().on_click(
                            move |_, w, cx| {
                                if send.update(cx, |v, cx| v.answer_reauth(true, w, cx)) {
                                    w.close_dialog(cx);
                                }
                            },
                        )),
                )
                .on_cancel({
                    let view = view.clone();
                    move |_, w, cx| view.update(cx, |v, cx| v.answer_reauth(false, w, cx))
                })
        });
        self.reauth_password
            .update(cx, |field, cx| field.focus(w, cx));
    }

    pub(super) fn devices_dialog(&self, w: &mut Window, cx: &mut Context<Self>) {
        let view = cx.entity();
        let title = self.t("Choose iPhone", "Выберите iPhone");
        w.open_dialog(cx, move |dialog, _, cx| {
            let mut list = column()
                .gap_2()
                .max_h(px(250.))
                .id("phones")
                .overflow_y_scroll();
            for (i, p) in view.read(cx).phones.iter().enumerate() {
                let id = p.3.clone();
                let tail = &id[id.char_indices().rev().nth(3).map_or(0, |(index, _)| index)..];
                let label = format!("{} · {} · {}", p.0, tail, if p.2 { "USB" } else { "Wi-Fi" });
                let view = view.clone();
                list = list.child(Button::new(("device", i)).label(label).on_click(
                    move |_, w, cx| {
                        view.update(cx, |v, cx| {
                            if !v.busy() && v.phones.iter().any(|p| p.3 == id) {
                                v.selected = Some(id.clone());
                                v.changed_phone(w, cx);
                                v.history();
                                cx.notify();
                            }
                        });
                        w.close_dialog(cx);
                    },
                ));
            }
            panel(dialog, title).child(list.pt_2())
        });
    }

    pub(super) fn settings_dialog(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.startup = desktop::startup(None);
        self.wifi.clear();
        let view = cx.entity();
        w.open_dialog(cx, move |dialog, _, cx| {
            let v = view.read(cx);
            let t = |en, ru| v.t(en, ru);
            let toggle = view.clone();
            let check = view.clone();
            let change = view.clone();
            let startup = t("Start Ferry at login", "Запускать Ferry при входе");
            let status = if v.checking {
                t("Checking Wi-Fi…", "Проверяем Wi-Fi…").into()
            } else {
                v.wifi.clone()
            };
            let heading = || row().justify_between()
                .text_size(px(15.)).line_height(px(22.))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(cx.theme().foreground);
            let switch = Switch::new("startup")
                .accessibility_label(startup)
                .checked(v.startup == Ok(true))
                .on_change(move |on, _, cx| toggle.update(cx, |v, cx| {
                    v.startup = desktop::startup(Some(*on));
                    cx.refresh_windows();
                }));
            let label = t("Auto-renew before expiry", "Автопродление за");
            let choices = ButtonGroup::new("renewal-hours")
                .disabled(v.busy())
                .children(crate::RENEWAL_HOURS.into_iter().map(|hours| {
                    let unit = t("h", "ч");
                    let selected = v.renewal_hours == Some(hours);
                    Button::new(("hours", hours as usize))
                        .label(format!("{hours} {unit}"))
                        .accessibility_label(format!("{label} {hours} {unit}"))
                        .selected(selected)
                        .when(selected, |button| button.primary())
                        .w(px(56.))
                }))
                .on_click(move |indices, _, cx| {
                    let Some(&hours) = indices.first().and_then(|&i| crate::RENEWAL_HOURS.get(i)) else { return };
                    change.update(cx, |v, cx| {
                        match v.core.set_renewal_hours(hours) {
                            Ok(()) => {
                                v.renewal_hours = Some(hours);
                                v.renewal_error = None;
                            }
                            Err(e) => v.renewal_error = Some(e),
                        }
                        cx.refresh_windows();
                    });
                });
            let launch = column().gap(px(8.))
                .child(heading().child(startup).child(switch))
                .when(v.startup.is_err(), |el| el.child(t(
                    "Cannot access startup settings.",
                    "Нет доступа к настройкам автозапуска.",
                )))
                .child(heading().child(label).child(choices))
                .when_some(v.renewal_error, |el, e| el.child(translate(e, v.ru)))
                .child(t(
                    "Checks on connection and every 5 minutes in the background.",
                    "Проверка при подключении и каждые 5 минут в фоне.",
                ));
            let wifi = column().gap(px(6.))
                .border_t_1().border_color(cx.theme().border).pt_4()
                .child(heading().child(t("Wi-Fi connection", "Подключение по Wi-Fi")))
                .child(t(
                    "Connect over USB. In Apple Devices or Finder, enable “Show this iPhone when on Wi-Fi” under General. Click Apply, unplug the cable and keep both devices on the same network.",
                    "Подключите iPhone по USB. В «Устройствах Apple» или Finder откройте «Основные» и включите показ по Wi-Fi. Нажмите «Применить», отсоедините кабель и оставьте устройства в одной сети.",
                ))
                .when(!status.is_empty(), |el| el.child(
                    div().pt_1().text_color(cx.theme().foreground).child(status),
                ));
            let test = Button::new("wifi").px_4()
                .label(t("Check Wi-Fi", "Проверить Wi-Fi"))
                .disabled(v.checking || v.busy() || (!v.phones.is_empty() && v.phone().is_none()))
                .on_click(move |_, _, cx| check.update(cx, |v, cx| {
                    v.checking = true;
                    let id = v.selected.clone();
                    let events = v.core.events.clone();
                    tokio::spawn(async move {
                        let _ = events.send(Event::Wifi(devices::check_wifi(id).await));
                    });
                    cx.refresh_windows();
                }));
            panel(dialog, t("Settings", "Настройки"))
                .child(body(cx).gap_4().child(launch).child(wifi))
                .footer(row().justify_between().child(test).child(done(t("Done", "Готово"))))
        });
    }

    pub(super) fn privacy_dialog(&self, w: &mut Window, cx: &mut Context<Self>) {
        let view = cx.entity();
        w.open_dialog(cx,move |dialog,_,cx|{
            let v=view.read(cx);
            let t=|en,ru|v.t(en,ru);
            let erase=view.clone();
            panel(dialog,t("Privacy & data","Данные и доступ"))
                .child(body(cx)
                .child(t("Apple receives sign-in data, your device name and ID, and app registration details. Ferry signs the IPA on this computer and never saves your password.",
                    "Apple получает данные входа, имя и идентификатор устройства, сведения о приложении для регистрации. Ferry подписывает IPA на этом компьютере и не сохраняет пароль."))
                .child(if cfg!(target_os="macos") {t("AOSKit provides this Mac’s device ID to Apple. Keychain protects the signing key, history and settings. Auto-renew also saves your Apple ID and developer token.","Ferry получает идентификатор Mac из AOSKit и передаёт его Apple. Связка ключей защищает ключ подписи, историю и настройки. Автопродление также сохраняет Apple ID и токен разработчика.")} else {t("Windows DPAPI protects your signing key, local Anisette data, history and settings. Auto-renew also saves your Apple ID and developer token. Programs running as you can read this data.",
                    "Windows DPAPI защищает ключ подписи, данные локального Anisette, историю и настройки. Автопродление также сохраняет Apple ID и токен. Программы с вашими правами могут прочитать эти данные.")})
                .child(t("Ferry checks apps and profiles on your iPhone. Renewal needs the original IPA and USB or Wi-Fi. Closing the window keeps Ferry running. Choose Quit from the Ferry icon to stop it.",
                    "Ferry сверяет приложения и профили на iPhone. Для продления нужны исходный IPA и USB или Wi-Fi. Крестик скрывает окно. Для выхода выберите «Выйти» в меню значка Ferry.")))
                .footer(row().justify_between().child(Button::new("erase").label(t("Clear local data…","Удалить данные…"))
                    .on_click(move |_,w,cx|{
                        w.close_dialog(cx);
                        erase.update(cx,|v,cx|v.remove_dialog(None,w,cx));
                    })).child(done(t("Done","Готово"))))
        });
    }

    pub(super) fn remove_dialog(
        &self,
        job: Option<(String, String, String)>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let view = cx.entity();
        let (title, details, ok) = if let Some((_, _, name)) = &job {
            (
                self.t("Remove from history?", "Убрать из истории?"),
                if self.ru {
                    format!(
                        "Ferry забудет {name} и перестанет продлевать подпись. Приложение останется на iPhone."
                    )
                } else {
                    format!(
                        "Ferry will forget {name} and stop renewing it. The app will stay on your iPhone."
                    )
                },
                self.t("Remove", "Убрать"),
            )
        } else {
            (self.t("Clear local data?","Удалить локальные данные?"),
              self.t("This clears Ferry’s local data, including history and tokens for all iPhones and the signing key. Language and renewal timing reset. You may need a new certificate. Apps stay installed.",
                  "Из хранилища Ferry удалятся история и токены всех iPhone, ключ подписи и другие локальные данные. Язык и срок автопродления сбросятся. Может понадобиться новый сертификат. Приложения останутся на устройствах.").to_owned(),
             self.t("Clear data","Удалить данные"))
        };
        let cancel = self.t("Cancel", "Отмена");
        w.open_alert_dialog(cx, move |dialog, _, _| {
            let view = view.clone();
            let job = job.clone();
            dialog
                .confirm()
                .centered()
                .px_6()
                .py_5()
                .title(title)
                .description(details.clone())
                .button_props(
                    DialogButtonProps::default()
                        .ok_text(ok)
                        .cancel_text(cancel)
                        .ok_variant(ButtonVariant::Secondary),
                )
                .on_ok(move |_, w, cx| {
                    view.update(cx, |v, cx| {
                        if v.busy() {
                            return false;
                        }
                        let result = if let Some((device, id, _)) = &job {
                            if v.phone().map(|p| &p.3) != Some(device) {
                                return true;
                            }
                            crate::forget(&v.core, Some(id.clone()), Some(device.clone()))
                        } else {
                            crate::forget(&v.core, None, None)
                        };
                        match result {
                            Err(e) => v.fail(e),
                            Ok(()) => {
                                if job.is_none() {
                                    v.email.update(cx, |s, cx| s.set_value("", w, cx));
                                    v.clear_password(w, cx);
                                    v.auto = false;
                                    v.renewal_hours = Some(crate::DEFAULT_HOURS);
                                    v.renewal_error = None;
                                    v.path = None;
                                    v.ru = false;
                                    v.tray.localize(false);
                                }
                                v.jobs.retain(|row| {
                                    job.as_ref().is_some_and(|(_, id, _)| id != &row.id)
                                });
                                v.notice(
                                    if job.is_some() {
                                        v.t("Removed from history.", "Запись удалена из истории.")
                                    } else {
                                        "Local data cleared."
                                    },
                                    false,
                                );
                                v.history();
                            }
                        }
                        cx.notify();
                        true
                    })
                })
        });
    }
}
