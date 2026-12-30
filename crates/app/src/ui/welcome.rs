//! Lo primero que se ve: en qué carpetas buscar. Hasta que se acepta no se mira
//! ningún archivo.

use std::path::PathBuf;

use iced::widget::{column, container, mouse_area, operation, row, scrollable, space, text};
use iced::{Border, Center, Element, Length, Task};
use lupa_core::config::default_folders;

use super::{App, MEDIUM, Message, SEMIBOLD, Screen, mono, page_id, search_id, style};
use crate::format;

/// Una carpeta de la lista y si está elegida.
pub(super) type Choice = (PathBuf, bool);

/// Las de costumbre, ya elegidas.
pub(super) fn choices() -> Vec<Choice> {
    default_folders().into_iter().map(|folder| (folder, true)).collect()
}

/// Añade una carpeta, o la elige si ya estaba.
pub(super) fn add(choices: &mut Vec<Choice>, folder: PathBuf) {
    match choices.iter_mut().find(|(known, _)| *known == folder) {
        Some((_, chosen)) => *chosen = true,
        None => choices.push((folder, true)),
    }
}

impl App {
    pub(super) fn chosen(&self) -> impl Iterator<Item = &PathBuf> {
        self.choices.iter().filter(|(_, on)| *on).map(|(folder, _)| folder)
    }

    /// Guarda la elección y empieza a leer. Sin ninguna carpeta no hace nada.
    pub(super) fn begin(&mut self) -> Task<Message> {
        let folders: Vec<PathBuf> = self.chosen().cloned().collect();
        if folders.is_empty() {
            return Task::none();
        }
        self.config.folders = folders;
        self.choices.clear();
        self.apply_config();
        self.screen = Screen::Search;
        Task::batch([self.search(), operation::focus(search_id())])
    }

    pub(super) fn welcome_page<'a>(&'a self) -> Element<'a, Message> {
        let p = self.palette;
        let s = self.s();
        let title = column![
            row![style::lens(p, 22.0), text(s.welcome).size(21).font(SEMIBOLD)]
                .spacing(14)
                .align_y(Center),
            text(s.welcome_hint).size(13).color(p.muted),
        ]
        .spacing(10);

        let mut list = column![].spacing(8);
        for (index, (folder, chosen)) in self.choices.iter().enumerate() {
            let place = format::place(&folder.to_string_lossy());
            let name = folder.file_name().map_or(place.clone(), |n| n.to_string_lossy().into());
            let line = row![
                column![
                    text(name).size(14).font(MEDIUM),
                    text(place).size(12).font(mono()).color(p.muted)
                ]
                .spacing(3)
                .width(Length::Fill),
                style::toggle(p, *chosen, move |on| Message::Choose(index, on)),
            ]
            .spacing(16)
            .align_y(Center);
            let card = container(line).padding([10, 14]).width(Length::Fill).style(move |_| {
                container::Style {
                    background: Some(p.surface.into()),
                    border: Border { radius: p.radius.into(), ..Default::default() },
                    ..Default::default()
                }
            });
            // Vale pulsar en cualquier sitio de la fila.
            list = list.push(mouse_area(card).on_press(Message::Choose(index, !chosen)));
        }
        list = list.push(style::secondary(p, s.add_folder).on_press(Message::AddFolder));

        let ready = self.chosen().next().is_some();
        let bar = row![
            text(if ready { s.welcome_default } else { s.welcome_none })
                .size(12)
                .color(p.muted)
                .width(Length::Fill),
            style::primary(p, s.welcome_start).on_press_maybe(ready.then_some(Message::Begin)),
        ]
        .spacing(20)
        .align_y(Center);

        // En una ventana ancha, las filas de lado a lado no se leen bien.
        let centered = |piece: Element<'a, Message>| {
            container(container(piece).max_width(720)).center_x(Length::Fill)
        };
        column![
            mouse_area(centered(container(title).padding([22, 28]).width(Length::Fill).into()))
                .on_press(Message::Drag),
            scrollable(centered(container(list).padding([0, 28]).width(Length::Fill).into()))
                .id(page_id())
                .direction(style::thin_bar())
                .style(style::scroll(p))
                .height(Length::Fill),
            space().height(12),
            style::line(p),
            centered(container(bar).padding([14, 28]).into()),
        ]
        .into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_folder_is_listed_once() {
        let mut choices = vec![(PathBuf::from("/a"), false)];
        add(&mut choices, "/a".into());
        add(&mut choices, "/b".into());
        assert_eq!(choices, [("/a".into(), true), ("/b".into(), true)]);
    }
}
