//! Ajustes y ayuda. Los cambios se guardan al momento: no hay botón de
//! aceptar.

use iced::widget::{column, container, row, scrollable, space, text, text_input, toggler};
use iced::{Border, Center, Element, Length, Padding};
use lupa_core::config::{Appearance, Language};

use super::typing::typing;
use super::{App, MEDIUM, Message, SEMIBOLD, Screen, mono, style, toggle_command};
use crate::{format, platform};

const LABEL: f32 = 250.0;

impl App {
    fn page<'a>(&'a self, title: &'a str, body: Element<'a, Message>) -> Element<'a, Message> {
        let p = self.palette;
        let bar = row![
            text(title).size(18).font(SEMIBOLD),
            space::horizontal(),
            style::secondary(p, self.s().back).on_press(Message::Go(Screen::Search)),
        ]
        .align_y(Center);
        column![
            iced::widget::mouse_area(container(bar).padding([15, 28])).on_press(Message::Drag),
            style::line(p),
            scrollable(container(body).padding([24, 28]).width(Length::Fill))
                .direction(style::thin_bar())
                .style(style::scroll(p))
                .height(Length::Fill)
        ]
        .into()
    }

    pub(super) fn settings_page(&self) -> Element<'_, Message> {
        let s = self.s();
        let sections = column![
            self.section(s.folders, self.folder_settings()),
            self.section(s.contents, self.content_settings()),
            self.section(s.general, self.general_settings()),
            self.section(s.index, self.index_settings()),
        ]
        .spacing(34);
        self.page(s.settings, sections.into())
    }

    /// Título a la izquierda y controles a la derecha.
    fn section<'a>(&self, title: &'a str, body: Element<'a, Message>) -> Element<'a, Message> {
        row![
            container(text(title).size(14).font(SEMIBOLD)).width(LABEL * 0.72),
            container(body).width(Length::Fill)
        ]
        .into()
    }

    fn folder_settings(&self) -> Element<'_, Message> {
        let p = self.palette;
        let s = self.s();
        let mut list = column![text(s.folders_hint).size(13).color(p.muted)].spacing(8);
        for folder in &self.config.folders {
            let missing = self.status.missing.contains(folder);
            let mut line = row![
                text(format::place(&folder.to_string_lossy())).size(13).font(mono())
            ]
            .spacing(12)
            .align_y(Center);
            if missing {
                line = line.push(text(s.missing).size(12).color(p.danger));
            }
            line = line.push(space::horizontal());
            line = line
                .push(style::link(p, s.remove).on_press(Message::RemoveFolder(folder.clone())));
            list = list.push(container(line).padding([9, 13]).width(Length::Fill).style(move |_| {
                container::Style {
                    background: Some(p.surface.into()),
                    border: Border { radius: p.radius.into(), ..Default::default() },
                    ..Default::default()
                }
            }));
        }
        list.push(style::secondary(p, s.add_folder).on_press(Message::AddFolder)).into()
    }

    fn content_settings(&self) -> Element<'_, Message> {
        let p = self.palette;
        let s = self.s();
        let ocr_hint = if self.status.ocr.ready {
            format!("{} {}", s.ocr_ready, self.status.ocr.languages.join(", "))
        } else {
            s.ocr_missing.to_owned()
        };
        column![
            self.switch(s.ocr, Some(ocr_hint), self.config.ocr, Message::SetOcr),
            self.switch(
                s.hidden,
                Some(s.hidden_hint.into()),
                self.config.include_hidden,
                Message::SetHidden
            ),
            self.switch(
                s.gitignore,
                Some(s.gitignore_hint.into()),
                self.config.respect_gitignore,
                Message::SetGitignore
            ),
            column![
                text(s.excluded).size(14),
                text(s.excluded_hint).size(12).color(p.muted),
                typing(
                    text_input("", &self.excluded_input)
                        .on_input(Message::ExcludedInput)
                        .on_submit(Message::SaveExcluded)
                        .size(13)
                        .font(mono())
                        .padding([8, 11])
                        .style(move |_, status| style::field(p, status))
                ),
            ]
            .spacing(6),
        ]
        .spacing(18)
        .into()
    }

    fn general_settings(&self) -> Element<'_, Message> {
        let p = self.palette;
        let s = self.s();
        let shortcut: Element<'_, Message> = if platform::OWNS_SHORTCUT {
            let mut field = column![
                text(s.shortcut).size(14),
                typing(
                    text_input("Alt+Space", &self.shortcut_input)
                        .on_input(Message::ShortcutInput)
                        .on_submit(Message::SaveShortcut)
                        .size(13)
                        .width(220)
                        .padding([8, 11])
                        .style(move |_, status| style::field(p, status))
                ),
            ]
            .spacing(6);
            if !self.shortcut_ok {
                field = field.push(text(s.shortcut_bad).size(12).color(p.danger));
            }
            field.into()
        } else {
            column![
                text(s.shortcut).size(14),
                text(s.shortcut_hint).size(12).color(p.muted),
                row![
                    text(toggle_command()).size(13).font(mono()),
                    style::link(p, s.copy).on_press(Message::CopyCommand)
                ]
                .spacing(12)
                .align_y(Center),
            ]
            .spacing(6)
            .into()
        };
        column![
            shortcut,
            self.choice(
                s.language,
                [
                    (s.automatic, Language::Auto),
                    ("Español", Language::Es),
                    ("English", Language::En)
                ],
                self.config.language,
                Message::SetLanguage
            ),
            self.choice(
                s.appearance,
                [
                    (s.automatic, Appearance::Auto),
                    (s.dark, Appearance::Dark),
                    (s.light, Appearance::Light)
                ],
                self.config.appearance,
                Message::SetAppearance
            ),
            self.switch(
                s.autostart,
                Some(s.autostart_hint.into()),
                self.autostart,
                Message::SetAutostart
            ),
            self.switch(s.hide_on_blur, None, self.config.hide_on_blur, Message::SetHideOnBlur),
        ]
        .spacing(18)
        .into()
    }

    fn index_settings(&self) -> Element<'_, Message> {
        let p = self.palette;
        let s = self.s();
        let c = self.status.counts;
        let n = |n| format::number(n, self.lang);
        let mut facts = vec![
            format!("{} {}", n(c.files), s.files),
            format!("{} {}", n(c.readable), s.index_with_text),
        ];
        if c.pending_text > 0 {
            facts.push(format!("{} {}", n(c.pending_text), s.left));
        }
        if c.pending_ocr > 0 {
            facts.push(format!("{} {}", n(c.pending_ocr), s.ocr_pending));
        }
        if c.failed > 0 {
            facts.push(format!("{} {}", n(c.failed), s.index_failed));
        }
        let mut body = column![text(facts.join("  ·  ")).size(13)].spacing(12);
        if self.status.watch_limited {
            body = body.push(text(s.watch_limited).size(12).color(p.danger));
        }
        body.push(
            row![
                style::secondary(p, s.refresh).on_press(Message::Refresh),
                style::secondary(p, s.rebuild).on_press(Message::Rebuild)
            ]
            .spacing(8),
        )
        .push(text(concat!("Lupa ", env!("CARGO_PKG_VERSION"))).size(12).color(p.muted))
        .into()
    }

    fn switch<'a>(
        &self,
        label: &'a str,
        hint: Option<String>,
        on: bool,
        message: fn(bool) -> Message,
    ) -> Element<'a, Message> {
        let p = self.palette;
        let mut words = column![text(label).size(14)].spacing(3).width(Length::Fill);
        if let Some(hint) = hint {
            words = words.push(text(hint).size(12).color(p.muted));
        }
        row![
            words,
            toggler(on).size(20).on_toggle(message).style(move |_, _| toggler::Style {
                background: if on { p.accent } else { p.selection }.into(),
                background_border_width: 0.0,
                background_border_color: p.line,
                foreground: if on { p.on_accent } else { p.muted }.into(),
                foreground_border_width: 0.0,
                foreground_border_color: p.line,
                text_color: None,
                border_radius: Some((if p.radius == 0.0 { 0.0 } else { 10.0 }).into()),
                padding_ratio: 0.15,
            })
        ]
        .spacing(20)
        .align_y(Center)
        .into()
    }

    fn choice<'a, T: Copy + PartialEq + 'a>(
        &self,
        label: &'a str,
        options: [(&'a str, T); 3],
        current: T,
        message: fn(T) -> Message,
    ) -> Element<'a, Message> {
        let p = self.palette;
        let buttons = options.map(|(name, value)| {
            let button = if value == current {
                style::primary(p, name)
            } else {
                style::secondary(p, name)
            };
            button.on_press(message(value)).into()
        });
        row![text(label).size(14).width(Length::Fill), row(buttons).spacing(6)]
            .align_y(Center)
            .into()
    }

    pub(super) fn help_page(&self) -> Element<'_, Message> {
        let s = self.s();
        let body = row![
            self.help_table(s.help_keys_title, s.help_keys, false),
            self.help_table(s.help_filters_title, s.help_filters, true),
        ]
        .spacing(48);
        self.page(s.help, body.into())
    }

    fn help_table<'a>(
        &self,
        title: &'a str,
        rows: &'a [(&'a str, &'a str)],
        code: bool,
    ) -> Element<'a, Message> {
        let p = self.palette;
        let lines = rows.iter().map(|(left, right)| -> Element<'a, Message> {
            let left = if code {
                text(*left).size(13).font(mono())
            } else {
                text(*left).size(13).font(MEDIUM)
            };
            row![
                container(left).width(if code { 230 } else { 120 }),
                text(*right).size(13).color(p.muted)
            ]
            .into()
        });
        column![
            container(text(title).size(14).font(SEMIBOLD))
                .padding(Padding { bottom: 6.0, ..Padding::ZERO }),
            column(lines).spacing(11)
        ]
        .spacing(8)
        .width(if code { Length::FillPortion(6) } else { Length::FillPortion(4) })
        .into()
    }
}
