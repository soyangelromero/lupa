//! Recorta de verdad lo que se sale. El recorte de `container` corta las letras
//! pero no el fondo de un resaltado, que se pintaría encima de lo de al lado.

use iced::advanced::widget::Tree;
use iced::advanced::{Layout, Renderer as _, Widget, layout, mouse, renderer};
use iced::{Element, Length, Rectangle, Renderer, Size, Theme};

use super::Message;

const MARGIN: f32 = 2.0;

struct Clip<'a>(Element<'a, Message>);

/// Solo para contenido que se mira: no reparte clics ni teclas.
pub fn clip<'a>(content: impl Into<Element<'a, Message>>) -> Element<'a, Message> {
    Element::new(Clip(content.into()))
}

impl Widget<Message, Theme, Renderer> for Clip<'_> {
    fn size(&self) -> Size<Length> {
        Size::new(Length::Fill, Length::Shrink)
    }

    fn children(&self) -> Vec<Tree> {
        vec![Tree::new(&self.0)]
    }

    fn diff(&self, tree: &mut Tree) {
        tree.diff_children(std::slice::from_ref(&self.0));
    }

    fn layout(
        &mut self,
        tree: &mut Tree,
        renderer: &Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        let limits = limits.width(Length::Fill);
        let content = self.0.as_widget_mut().layout(&mut tree.children[0], renderer, &limits);
        let size = limits.resolve(Length::Fill, Length::Shrink, content.size());
        layout::Node::with_children(size, vec![content])
    }

    fn draw(
        &self,
        tree: &Tree,
        renderer: &mut Renderer,
        theme: &Theme,
        style: &renderer::Style,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
    ) {
        let bounds = layout.bounds();
        // Algo más alta que el texto: `iced` solo repinta lo que cambia, y con
        // la capa justa quedaría sin limpiar la última línea de píxeles.
        let area =
            Rectangle { y: bounds.y - MARGIN, height: bounds.height + 2.0 * MARGIN, ..bounds };
        let (Some(area), Some(content)) = (area.intersection(viewport), layout.children().next())
        else {
            return;
        };
        renderer.with_layer(area, |renderer| {
            self.0.as_widget().draw(
                &tree.children[0],
                renderer,
                theme,
                style,
                content,
                cursor,
                &area,
            );
        });
    }
}
