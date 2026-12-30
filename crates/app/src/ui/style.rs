//! Piezas y estilos compartidos.

use iced::widget::{
    Button, button, column, container, row, rule, scrollable, svg, text, text_input, toggler,
};
use iced::{Background, Border, Color, Element, Length, Padding, Shadow};

use super::{MEDIUM, Message};
use crate::theme::Palette;

fn hairline(p: Palette) -> impl Fn(&iced::Theme) -> rule::Style {
    move |_| rule::Style {
        color: p.line,
        radius: 0.0.into(),
        fill_mode: rule::FillMode::Full,
        snap: true,
    }
}

pub fn line<'a>(p: Palette) -> Element<'a, Message> {
    rule::horizontal(1).style(hairline(p)).into()
}

pub fn column_line<'a>(p: Palette) -> Element<'a, Message> {
    rule::vertical(1).style(hairline(p)).into()
}

/// Borde de la ventana, donde no lo pone el escritorio.
pub fn framed(p: Palette, body: Element<'_, Message>) -> Element<'_, Message> {
    column![line(p), row![column_line(p), body, column_line(p)].height(Length::Fill), line(p)]
        .into()
}

/// Bordes de los que tirar para cambiar el tamaño: una ventana sin marco no los
/// trae.
pub fn with_edges(body: Element<'_, Message>) -> Element<'_, Message> {
    use iced::mouse::Interaction;
    use iced::widget::{mouse_area, space, stack};
    use iced::window::Direction;

    const GRIP: f32 = 5.0;
    let grip = |width: Length, height: Length, direction, interaction| {
        mouse_area(space().width(width).height(height))
            .on_press(Message::DragEdge(direction))
            .interaction(interaction)
    };
    let (thin, long) = (Length::Fixed(GRIP), Length::Fill);
    let (down, up) = (Interaction::ResizingDiagonallyDown, Interaction::ResizingDiagonallyUp);
    let (across, along) = (Interaction::ResizingHorizontally, Interaction::ResizingVertically);
    stack![
        body,
        column![
            row![
                grip(thin, thin, Direction::NorthWest, down),
                grip(long, thin, Direction::North, along),
                grip(thin, thin, Direction::NorthEast, up),
            ],
            row![
                grip(thin, long, Direction::West, across),
                space().width(long),
                grip(thin, long, Direction::East, across),
            ]
            .height(long),
            row![
                grip(thin, thin, Direction::SouthWest, up),
                grip(long, thin, Direction::South, along),
                grip(thin, thin, Direction::SouthEast, down),
            ],
        ],
    ]
    .into()
}

pub fn lens<'a>(p: Palette, size: f32) -> Element<'a, Message> {
    svg(svg::Handle::from_memory(include_bytes!("../../assets/lens.svg").as_slice()))
        .width(size)
        .height(size)
        .style(move |_, _| svg::Style { color: Some(p.accent) })
        .into()
}

pub fn bare_input(p: Palette) -> text_input::Style {
    text_input::Style {
        background: Color::TRANSPARENT.into(),
        border: Border::default(),
        icon: p.muted,
        placeholder: p.muted,
        value: p.text,
        selection: p.marker,
    }
}

pub fn field(p: Palette, status: text_input::Status) -> text_input::Style {
    let focused = matches!(status, text_input::Status::Focused { .. });
    text_input::Style {
        background: p.surface.into(),
        border: Border {
            color: if focused { p.accent } else { p.line },
            width: 1.0,
            radius: p.radius.into(),
        },
        ..bare_input(p)
    }
}

/// Pestaña de texto; la activa va subrayada.
pub fn tab<'a>(p: Palette, label: &'a str, active: bool) -> Button<'a, Message> {
    let label = text(label).size(13).font(MEDIUM);
    let mark = container(iced::widget::space().width(Length::Fill).height(2)).style(move |_| {
        container::Style { background: active.then(|| p.accent.into()), ..Default::default() }
    });
    // El subrayado mide lo que el texto, así que va en su misma columna.
    let content = iced::widget::stack![
        container(label).padding(Padding { bottom: 10.0, ..Padding::ZERO }),
        container(mark).height(Length::Fill).align_y(iced::Bottom),
    ];
    button(content).padding(Padding { top: 2.0, right: 9.0, bottom: 0.0, left: 9.0 }).style(
        move |_, status| button::Style {
            background: None,
            text_color: if active || matches!(status, button::Status::Hovered) {
                p.text
            } else {
                p.muted
            },
            ..Default::default()
        },
    )
}

pub fn primary<'a>(p: Palette, label: &'a str) -> Button<'a, Message> {
    boxed(label).style(move |_, status| button::Style {
        background: Some(Background::Color(match status {
            button::Status::Hovered | button::Status::Pressed => p.accent.scale_alpha(0.88),
            _ => p.accent,
        })),
        text_color: p.on_accent,
        border: Border { radius: p.radius.into(), ..Default::default() },
        shadow: Shadow::default(),
        snap: true,
    })
}

pub fn secondary<'a>(p: Palette, label: &'a str) -> Button<'a, Message> {
    boxed(label).style(move |_, status| button::Style {
        background: Some(Background::Color(match status {
            button::Status::Hovered | button::Status::Pressed => p.selection,
            _ => p.surface,
        })),
        text_color: p.text,
        border: Border { color: p.line, width: 1.0, radius: p.radius.into() },
        shadow: Shadow::default(),
        snap: true,
    })
}

pub fn toggle<'a>(
    p: Palette,
    on: bool,
    message: impl Fn(bool) -> Message + 'a,
) -> Element<'a, Message> {
    toggler(on)
        .size(20)
        .on_toggle(message)
        .style(move |_, _| toggler::Style {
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
        .into()
}

fn boxed(label: &str) -> Button<'_, Message> {
    button(text(label).size(13).font(MEDIUM).wrapping(text::Wrapping::None)).padding([7, 13])
}

/// Botón sin caja, para acciones menores dentro de un texto.
pub fn link<'a>(p: Palette, label: &'a str) -> Button<'a, Message> {
    button(text(label).size(12).font(MEDIUM)).padding(0).style(move |_, status| button::Style {
        background: None,
        text_color: match status {
            button::Status::Hovered | button::Status::Pressed => p.text,
            _ => p.accent,
        },
        ..Default::default()
    })
}

pub fn scroll(p: Palette) -> impl Fn(&iced::Theme, scrollable::Status) -> scrollable::Style {
    move |theme, status| {
        let mut style = scrollable::default(theme, status);
        let active = !matches!(status, scrollable::Status::Active { .. });
        for rail in [&mut style.vertical_rail, &mut style.horizontal_rail] {
            rail.background = None;
            rail.border = Border::default();
            rail.scroller.background = if active { p.muted } else { p.selection }.into();
            rail.scroller.border = Border { radius: 3.0.into(), ..Default::default() };
        }
        style.container = container::Style::default();
        style
    }
}

/// Barra fina que no tapa el contenido.
pub fn thin_bar() -> scrollable::Direction {
    scrollable::Direction::Vertical(
        scrollable::Scrollbar::new().width(6).scroller_width(6).margin(2),
    )
}
