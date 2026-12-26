//! Campos de texto en los que Ctrl con una tecla nunca escribe. Los de `iced`
//! meterían una coma al pulsar Ctrl+, para abrir los ajustes.

use iced::advanced::widget::{Operation, Tree, tree};
use iced::advanced::{Clipboard, Layout, Shell, Widget, layout, mouse, renderer};
use iced::keyboard::{Event as Keyboard, Modifiers};
use iced::{Element, Event, Length, Rectangle, Renderer, Size, Theme};

use super::Message;

struct Typing<'a>(Element<'a, Message>);

pub fn typing<'a>(input: impl Into<Element<'a, Message>>) -> Element<'a, Message> {
    Element::new(Typing(input.into()))
}

/// AltGr llega en Windows como Ctrl+Alt, y con él sí se escribe: @, #, €...
fn writes(modifiers: Modifiers) -> bool {
    !modifiers.control() || modifiers.alt()
}

impl Widget<Message, Theme, Renderer> for Typing<'_> {
    fn tag(&self) -> tree::Tag {
        self.0.as_widget().tag()
    }

    fn state(&self) -> tree::State {
        self.0.as_widget().state()
    }

    fn children(&self) -> Vec<Tree> {
        self.0.as_widget().children()
    }

    fn diff(&self, tree: &mut Tree) {
        self.0.as_widget().diff(tree);
    }

    fn size(&self) -> Size<Length> {
        self.0.as_widget().size()
    }

    fn layout(
        &mut self,
        tree: &mut Tree,
        renderer: &Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        self.0.as_widget_mut().layout(tree, renderer, limits)
    }

    fn operate(
        &mut self,
        tree: &mut Tree,
        layout: Layout<'_>,
        renderer: &Renderer,
        operation: &mut dyn Operation,
    ) {
        self.0.as_widget_mut().operate(tree, layout, renderer, operation);
    }

    fn update(
        &mut self,
        tree: &mut Tree,
        event: &Event,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        renderer: &Renderer,
        clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, Message>,
        viewport: &Rectangle,
    ) {
        let mut event = event.clone();
        if let Event::Keyboard(Keyboard::KeyPressed { text, modifiers, .. }) = &mut event
            && !writes(*modifiers)
        {
            *text = None;
        }
        let input = self.0.as_widget_mut();
        input.update(tree, &event, layout, cursor, renderer, clipboard, shell, viewport);
    }

    fn mouse_interaction(
        &self,
        tree: &Tree,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
        renderer: &Renderer,
    ) -> mouse::Interaction {
        self.0.as_widget().mouse_interaction(tree, layout, cursor, viewport, renderer)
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
        self.0.as_widget().draw(tree, renderer, theme, style, layout, cursor, viewport);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_plain_ctrl_stops_writing() {
        assert!(!writes(Modifiers::CTRL));
        assert!(!writes(Modifiers::CTRL | Modifiers::SHIFT));
        assert!(writes(Modifiers::CTRL | Modifiers::ALT));
        assert!(writes(Modifiers::SHIFT));
    }
}
