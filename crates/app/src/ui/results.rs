//! Lista de resultados y pie de la ventana.

use iced::widget::{
    button, column, container, mouse_area, rich_text, row, scrollable, space, span, text,
};
use iced::{Border, Center, Color, Element, Length, Padding};
use lupa_core::search::Hit;
use lupa_core::store::NewerIndex;
use lupa_core::text::{Segment, highlight};

use super::clip::clip;
use super::{App, MEDIUM, Message, SEMIBOLD, Screen, list_id, mono, style};
use crate::format;
use crate::theme::Palette;

/// Todas las filas miden lo mismo: así se sabe dónde está cada una.
pub const ROW: f32 = 62.0;
/// Margen de la lista por arriba.
pub const HEADER: f32 = 6.0;

type Span<'a> = iced::widget::text::Span<'a, (), iced::Font>;

/// Lo encontrado, pasado con rotulador.
pub fn marked<'a>(p: Palette, segments: Vec<Segment>) -> Vec<Span<'a>> {
    segments
        .into_iter()
        .map(|s| {
            let piece = span(s.text);
            if s.hit { piece.color(p.on_marker).background(p.marker) } else { piece }
        })
        .collect()
}

impl App {
    pub(super) fn result_list(&self) -> Element<'_, Message> {
        let p = self.palette;
        if self.results.hits.is_empty() {
            return self.empty_list();
        }
        let now = jiff::ZonedDateTime::now();
        let rows =
            self.results.hits.iter().enumerate().map(|(i, hit)| self.result_row(i, hit, &now));
        let list = scrollable(column(rows).padding(Padding {
            top: HEADER,
            bottom: HEADER,
            ..Padding::ZERO
        }))
        .id(list_id())
        .on_scroll(Message::Scrolled)
        .direction(style::thin_bar())
        .style(style::scroll(p))
        .height(Length::Fill);

        match &self.results.corrected {
            Some(fixed) => column![
                container(
                    text(format!("{} «{fixed}».", self.s().showing_instead))
                        .size(12)
                        .color(p.muted)
                )
                .padding([9, 20]),
                style::line(p),
                list
            ]
            .into(),
            None => list.into(),
        }
    }

    fn result_row<'a>(
        &'a self,
        index: usize,
        hit: &'a Hit,
        now: &jiff::ZonedDateTime,
    ) -> Element<'a, Message> {
        let p = self.palette;
        let selected = index == self.selected;

        // La extensión, con el color de su familia, hace de icono.
        let mut ext: String = hit.ext.chars().take(5).collect::<String>().to_uppercase();
        if ext.is_empty() {
            ext.push('·');
        }
        let badge = container(text(ext).size(11).font(mono()).color(p.kind(hit.kind)))
            .width(46)
            .padding(Padding { top: 3.0, ..Padding::ZERO });

        // Se acorta por el medio para que se vea la extensión: quitando
        // márgenes, extensión y hora, en 430 puntos caben 42 letras.
        let room = ((self.list_width() - 122.0) / 7.3) as usize;
        let shown = format::shorten(&hit.name, room.clamp(20, 42));
        let name = highlight(&shown, &self.results.query.name_needles(), false);
        let title = row![
            clip(rich_text(marked(p, name)).size(14).font(MEDIUM).wrapping(text::Wrapping::None)),
            text(format::when(hit.mtime, self.lang, now)).size(11).color(p.muted),
        ]
        .spacing(10)
        .align_y(Center);

        let detail: Element<'_, Message> = if hit.snippet.is_empty() {
            text(format::shorten(&format::place(&hit.dir), 54))
                .size(12)
                .color(p.muted)
                .wrapping(text::Wrapping::None)
                .into()
        } else {
            rich_text(marked(p, hit.snippet.clone()))
                .size(12)
                .color(p.muted)
                .wrapping(text::Wrapping::None)
                .into()
        };

        let content = row![badge, column![title, clip(detail)].spacing(5)];
        button(content)
            .on_press(Message::Select(index))
            .width(Length::Fill)
            .height(ROW)
            .padding(Padding { top: 11.0, right: 16.0, bottom: 0.0, left: 20.0 })
            .style(move |_, status| button::Style {
                background: if selected {
                    Some(p.selection.into())
                } else if matches!(status, button::Status::Hovered) {
                    Some(p.surface.into())
                } else {
                    None
                },
                text_color: p.text,
                border: Border::default(),
                ..Default::default()
            })
            .into()
    }

    fn empty_list(&self) -> Element<'_, Message> {
        let p = self.palette;
        let s = self.s();
        let message: Element<'_, Message> = if let Some(problem) = &self.problem {
            let say = if problem.is::<NewerIndex>() {
                s.index_newer.to_owned()
            } else {
                format!("{} {problem:#}", s.index_error)
            };
            text(say).size(14).color(p.danger).into()
        } else if self.config.folders.is_empty() {
            column![
                text(s.no_folders).size(14),
                style::primary(p, s.choose_folders).on_press(Message::Go(Screen::Settings)),
            ]
            .spacing(14)
            .into()
        } else if self.status.counts.files == 0 {
            text(s.empty_index).size(14).color(p.muted).into()
        } else if !self.searched {
            // Dura unos milisegundos; un texto aquí solo parpadearía.
            space().into()
        } else {
            let what = if self.input.trim().is_empty() {
                self.filter.label(s).to_owned()
            } else {
                format::shorten(self.input.trim(), 60)
            };
            column![
                text(format!("{} «{what}».", s.nothing_for)).size(14),
                text(s.nothing_hint).size(13).color(p.muted),
            ]
            .spacing(6)
            .into()
        };
        container(message).padding([22, 20]).width(Length::Fill).height(Length::Fill).into()
    }

    pub(super) fn footer(&self) -> Element<'_, Message> {
        let p = self.palette;
        let s = self.s();
        let key = |keys: &'static str, label: &'static str| -> Element<'_, Message> {
            row![
                text(keys).size(11).font(SEMIBOLD).color(p.text),
                text(label).size(11).color(p.muted)
            ]
            .spacing(5)
            .into()
        };
        let help = mouse_area(key("F1", s.key_help)).on_press(Message::Go(Screen::Help));
        let settings =
            mouse_area(key("Ctrl ,", s.key_settings)).on_press(Message::Go(Screen::Settings));
        let bar = row![
            container(self.activity()).width(Length::Fill).clip(true),
            key("↵", s.key_open),
            key("Ctrl ↵", s.key_folder),
            key("Tab", s.key_filter),
            help.interaction(iced::mouse::Interaction::Pointer),
            settings.interaction(iced::mouse::Interaction::Pointer),
        ]
        .spacing(16)
        .align_y(Center);
        container(bar).padding([9, 20]).into()
    }

    /// Qué está haciendo Lupa ahora mismo, en una línea.
    fn activity(&self) -> Element<'_, Message> {
        let p = self.palette;
        let s = self.s();
        let small = |content: String, color: Color| {
            text(content).size(11).color(color).wrapping(text::Wrapping::None)
        };
        if let Some((notice, _)) = self.notice {
            return small(notice.to_owned(), p.accent).into();
        }
        if !self.shortcut_works {
            return row![
                small(format!("{}: {}", s.shortcut_off, self.config.shortcut), p.danger),
                style::link(p, s.change).on_press(Message::Go(Screen::Settings))
            ]
            .spacing(10)
            .align_y(Center)
            .into();
        }
        let status = &self.status;
        let counts = status.counts;
        let count = |n, words| format::count(n, words, self.lang);
        if counts.pending_text > 0 {
            let current = status.current.as_deref().map(|c| format::shorten(c, 34));
            let left = count(counts.pending_text, s.left);
            return small(
                match current {
                    Some(name) => format!("{} {name}  ·  {left}", s.reading),
                    None => left,
                },
                p.muted,
            )
            .into();
        }
        if status.scanning {
            return small(format!("{}  ·  {}", s.looking, count(counts.files, s.files)), p.muted)
                .into();
        }
        if counts.pending_ocr > 0 && status.ocr_enabled && status.ocr.ready {
            let label = if status.ocr_paused || status.ocr_waiting {
                let why = if status.ocr_paused { s.ocr_paused } else { s.ocr_waiting };
                format!("{why}  ·  {}", count(counts.pending_ocr, s.ocr_pending))
            } else {
                count(counts.pending_ocr, s.ocr_pending)
            };
            let action = if status.ocr_paused { s.resume } else { s.pause };
            return row![
                small(label, p.muted),
                style::link(p, action).on_press(Message::ToggleOcrPause)
            ]
            .spacing(10)
            .align_y(Center)
            .into();
        }
        small(count(counts.files, s.files), p.muted).into()
    }
}
