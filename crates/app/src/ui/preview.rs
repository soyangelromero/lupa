//! Panel de la derecha: el archivo elegido y dónde aparece lo buscado.

use iced::widget::{column, container, image, rich_text, row, scrollable, space, span, text};
use iced::{Border, Center, ContentFit, Element, Length, Padding};
use lupa_core::Kind;
use lupa_core::kind::{Reader, classify};
use lupa_core::preview::{Passage, Preview};
use lupa_core::search::Hit;
use lupa_core::store::State;

use super::results::marked;
use super::{App, Loaded, Message, SEMIBOLD, mono, preview_id, style};
use crate::format;

impl App {
    pub(super) fn preview_pane(&self) -> Element<'_, Message> {
        let Some(hit) = self.hit() else { return space().into() };
        // Mientras llega la vista del nuevo, no se enseña la del anterior.
        let loaded = self.preview.as_ref().filter(|(id, _)| *id == hit.id).map(|(_, l)| l);
        column![
            self.preview_header(hit, loaded),
            style::line(self.palette),
            match loaded {
                Some(loaded) => self.preview_body(hit, loaded),
                None => space().into(),
            }
        ]
        .into()
    }

    fn preview_header<'a>(&'a self, hit: &'a Hit, loaded: Option<&Loaded>) -> Element<'a, Message> {
        let p = self.palette;
        let s = self.s();

        let mut facts = vec![format::size(hit.size, self.lang), format::full_date(hit.mtime, self.lang)];
        if let Some(Loaded { text: preview, .. }) = loaded {
            if preview.pages > 1 {
                facts.push(format!(
                    "{} {} {} {}",
                    s.page,
                    preview.first_page + 1,
                    s.of,
                    preview.pages
                ));
            }
            if preview.matches > 0 {
                let word = if preview.matches == 1 { s.match_one } else { s.match_many };
                facts.push(format!("{} {word}", format::number(preview.matches as u64, self.lang)));
            }
        }

        let mut actions = row![
            style::primary(p, s.open).on_press(Message::Open),
            style::secondary(p, s.folder).on_press(Message::Reveal),
            style::secondary(p, s.copy_path).on_press(Message::CopyPath),
        ]
        .spacing(8);
        if matches!(hit.state, State::Ocr | State::Text) {
            actions = actions.push(style::secondary(p, s.copy_text).on_press(Message::CopyText));
        }

        container(
            column![
                text(&hit.name).size(17).font(SEMIBOLD).wrapping(text::Wrapping::WordOrGlyph),
                text(format::shorten(&format::place(&hit.dir), 76))
                    .size(12)
                    .font(mono())
                    .color(p.muted),
                text(facts.join("  ·  ")).size(12).color(p.muted),
                container(actions).padding(Padding { top: 8.0, ..Padding::ZERO }),
            ]
            .spacing(6),
        )
        .padding([18, 22])
        .into()
    }

    fn preview_body<'a>(&'a self, hit: &'a Hit, loaded: &'a Loaded) -> Element<'a, Message> {
        let p = self.palette;
        let s = self.s();
        let mut body = column![].spacing(16).width(Length::Fill);

        if let Some(picture) = &loaded.picture {
            // En un PDF manda el texto encontrado; en una imagen, la imagen.
            let height = if hit.kind == Kind::Image { 330 } else { 300 };
            body = body.push(
                container(
                    image(picture.clone())
                        .content_fit(ContentFit::ScaleDown)
                        .height(Length::Shrink)
                        .width(Length::Shrink),
                )
                .max_height(height)
                .center_x(Length::Fill)
                .style(move |_| container::Style {
                    background: Some(p.surface.into()),
                    border: Border { radius: p.radius.into(), ..Default::default() },
                    ..Default::default()
                }),
            );
        }

        let note = if !loaded.exists {
            Some(s.gone)
        } else {
            match hit.state {
                State::Failed => Some(s.unreadable),
                State::PendingText => Some(s.waiting_text),
                State::PendingOcr => Some(s.waiting_ocr),
                State::NameOnly if loaded.picture.is_none() => Some(s.no_text),
                _ => None,
            }
        };
        if let Some(note) = note {
            body = body.push(text(note).size(13).color(p.muted));
        }

        let code = hit.kind == Kind::Code || matches!(classify(&hit.ext).1, Reader::Plain)
            && matches!(hit.ext.as_str(), "log" | "csv" | "tsv" | "");
        for passage in &loaded.text.passages {
            body = body.push(self.passage(&loaded.text, passage, code));
        }
        if loaded.text.partial {
            body = body.push(text(s.more_text).size(12).color(p.muted));
        }

        scrollable(container(body).padding([18, 22]))
            .id(preview_id())
            .direction(style::thin_bar())
            .style(style::scroll(p))
            .width(Length::Fill)
            .height(Length::Fill)
            .into()
    }

    /// Un pasaje: con número de línea en el código, como texto corrido en lo
    /// demás.
    fn passage<'a>(
        &'a self,
        preview: &Preview,
        passage: &'a Passage,
        code: bool,
    ) -> Element<'a, Message> {
        let p = self.palette;
        let lines = passage.lines.iter().map(|line| -> Element<'a, Message> {
            let mut spans = marked(p, line.segments.clone());
            if spans.is_empty() {
                spans.push(span(" "));
            }
            if code {
                row![
                    container(text(line.number).size(11).font(mono()).color(p.muted))
                        .width(34)
                        .align_x(iced::Right)
                        .padding(Padding { top: 1.0, ..Padding::ZERO }),
                    rich_text(spans).size(12).font(mono()).width(Length::Fill),
                ]
                .spacing(12)
                .into()
            } else {
                rich_text(spans).size(13).line_height(1.5).width(Length::Fill).into()
            }
        });
        let block = column(lines).spacing(if code { 3 } else { 2 });

        let framed = container(block).width(Length::Fill).padding([12, 14]).style(move |_| {
            container::Style {
                background: Some(p.surface.into()),
                border: Border { radius: p.radius.into(), ..Default::default() },
                ..Default::default()
            }
        });
        if preview.pages > 1 {
            column![
                row![
                    text(format!("{} {}", self.s().page, passage.page + 1)).size(11).color(p.muted)
                ]
                .align_y(Center),
                framed
            ]
            .spacing(6)
            .into()
        } else {
            framed.into()
        }
    }
}
