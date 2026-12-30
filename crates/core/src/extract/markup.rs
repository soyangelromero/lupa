//! Quita etiquetas de HTML y XML.
//!
//! Es un recorrido tolerante, no un analizador: los documentos reales vienen
//! mal formados y aquí solo interesa el texto.

#[derive(Clone, Copy)]
pub struct Rules {
    /// Etiquetas que cortan la línea.
    breaks: &'static [&'static str],
    /// Etiquetas que separan palabras.
    spaces: &'static [&'static str],
    /// Etiquetas cuyo contenido no se muestra.
    skip: &'static [&'static str],
    /// Si no está vacío, solo cuenta el texto dentro de estas etiquetas.
    only: &'static [&'static str],
}

pub const HTML: Rules = Rules {
    breaks: &[
        "p", "div", "br", "li", "tr", "h1", "h2", "h3", "h4", "h5", "h6", "section", "article",
        "header", "footer", "blockquote", "pre", "title", "ul", "ol", "table", "hr", "option",
    ],
    spaces: &["td", "th", "img"],
    skip: &["script", "style", "noscript", "template", "svg"],
    only: &[],
};

pub const OOXML: Rules =
    Rules { breaks: &["p", "br", "cr", "tr"], spaces: &["tab", "tc"], skip: &[], only: &["t"] };

pub const ODF: Rules = Rules {
    breaks: &["p", "h", "line-break", "table-row"],
    spaces: &["tab", "s", "table-cell"],
    skip: &["automatic-styles", "font-face-decls", "scripts", "tracked-changes"],
    only: &["p", "h"],
};

pub fn strip(src: &str, rules: Rules) -> String {
    let mut out = String::with_capacity(src.len() / 3);
    let mut rest = src;
    let mut inside = 0usize;

    while !rest.is_empty() {
        let Some(open) = rest.find('<') else {
            push_text(&mut out, rest, rules, inside);
            break;
        };
        push_text(&mut out, &rest[..open], rules, inside);
        rest = &rest[open..];

        if let Some(after) = rest.strip_prefix("<!--") {
            rest = after.split_once("-->").map_or("", |(_, r)| r);
            continue;
        }
        if let Some(after) = rest.strip_prefix("<![CDATA[") {
            let (data, tail) = after.split_once("]]>").unwrap_or((after, ""));
            if rules.only.is_empty() || inside > 0 {
                out.push_str(data);
            }
            rest = tail;
            continue;
        }
        // Un `<` suelto, como en «a < b», es texto.
        if !rest[1..].starts_with(|c: char| c.is_ascii_alphabetic() || matches!(c, '/' | '!' | '?'))
        {
            push_text(&mut out, "<", rules, inside);
            rest = &rest[1..];
            continue;
        }

        let end = tag_end(rest);
        let tag = &rest[1..end];
        rest = rest.get(end + 1..).unwrap_or("");

        let closing = tag.starts_with('/');
        let empty = tag.ends_with('/');
        let name = tag
            .trim_start_matches('/')
            .split(|c: char| c.is_whitespace() || c == '/')
            .next()
            .unwrap_or("");
        let name = name.rsplit(':').next().unwrap_or(name).to_ascii_lowercase();
        let name = name.as_str();

        if rules.skip.contains(&name) && !closing && !empty {
            rest = after_closing(rest, name);
            continue;
        }
        if rules.only.contains(&name) && !empty {
            inside = if closing { inside.saturating_sub(1) } else { inside + 1 };
        }
        if rules.breaks.contains(&name) {
            // En XML el salto va al cerrar el párrafo; en HTML, a ambos lados.
            if closing || empty || rules.only.is_empty() {
                out.push('\n');
            }
        } else if rules.spaces.contains(&name) {
            out.push(' ');
        }
    }
    out
}

/// Posición del `>` que cierra la etiqueta, saltando los que van entre comillas.
fn tag_end(tag: &str) -> usize {
    let mut quote = None;
    for (i, b) in tag.bytes().enumerate() {
        match (quote, b) {
            (Some(q), _) if b == q => quote = None,
            (None, b'"' | b'\'') => quote = Some(b),
            (None, b'>') => return i,
            _ => {}
        }
    }
    // Comillas sin cerrar: se acepta el primer `>` que haya.
    tag.find('>').unwrap_or(tag.len())
}

fn after_closing<'a>(src: &'a str, name: &str) -> &'a str {
    let mut from = 0;
    while let Some(i) = src[from..].find("</") {
        let at = from + i + 2;
        let tail = &src[at..];
        let end = tail.find('>').unwrap_or(tail.len());
        let found = tail[..end].trim();
        if found.rsplit(':').next().is_some_and(|f| f.eq_ignore_ascii_case(name)) {
            return tail.get(end + 1..).unwrap_or("");
        }
        from = at;
    }
    ""
}

fn push_text(out: &mut String, text: &str, rules: Rules, inside: usize) {
    if !rules.only.is_empty() && inside == 0 {
        return;
    }
    let mut rest = text;
    while let Some(amp) = rest.find('&') {
        out.push_str(&rest[..amp]);
        rest = &rest[amp..];
        let entity = rest[1..]
            .find(';')
            .filter(|end| *end <= 10)
            .and_then(|end| Some((entity(&rest[1..=end])?, end + 2)));
        match entity {
            Some((c, len)) => {
                out.push(c);
                rest = &rest[len..];
            }
            None => {
                out.push('&');
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);
}

fn entity(name: &str) -> Option<char> {
    if let Some(num) = name.strip_prefix('#') {
        let code = match num.strip_prefix(['x', 'X']) {
            Some(hex) => u32::from_str_radix(hex, 16).ok()?,
            None => num.parse().ok()?,
        };
        return char::from_u32(code);
    }
    Some(match name {
        "amp" => '&',
        "lt" => '<',
        "gt" => '>',
        "quot" => '"',
        "apos" => '\'',
        "nbsp" => ' ',
        "aacute" => 'á',
        "eacute" => 'é',
        "iacute" => 'í',
        "oacute" => 'ó',
        "uacute" => 'ú',
        "uuml" => 'ü',
        "ntilde" => 'ñ',
        "Aacute" => 'Á',
        "Eacute" => 'É',
        "Iacute" => 'Í',
        "Oacute" => 'Ó',
        "Uacute" => 'Ú',
        "Ntilde" => 'Ñ',
        "iquest" => '¿',
        "iexcl" => '¡',
        "euro" => '€',
        "copy" => '©',
        "reg" => '®',
        "deg" => '°',
        "ordm" => 'º',
        "ordf" => 'ª',
        "laquo" => '«',
        "raquo" => '»',
        "ldquo" => '“',
        "rdquo" => '”',
        "lsquo" => '‘',
        "rsquo" => '’',
        "ndash" => '–',
        "mdash" => '—',
        "hellip" => '…',
        "middot" => '·',
        "bull" => '•',
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::text::tidy;

    #[test]
    fn html_drops_scripts_and_decodes_entities() {
        let src = r#"<title>Hola</title><script>if (a < b) { "</p>" }</script>
            <p title="a > b">Espa&ntilde;a &amp; m&aacute;s</p><!-- no --><p>1 < 2</p>"#;
        assert_eq!(tidy(&strip(src, HTML)).replace("\n\n", "\n"), "Hola\nEspaña & más\n1 < 2");
    }

    #[test]
    fn malformed_input_does_not_panic() {
        for src in
            ["<", "<a", "<p title=\"", "&", "&#xZZ;", "<script>", "<![CDATA[x", "a<ñ", "&ñandú;"]
        {
            strip(src, HTML);
            strip(src, OOXML);
        }
    }

    #[test]
    fn odf_joins_spans() {
        let src = "<office:body><text:p>Uno<text:s/><text:span>dos</text:span></text:p><text:h>Tres</text:h></office:body>";
        assert_eq!(tidy(&strip(src, ODF)), "Uno dos\nTres");
    }
}
