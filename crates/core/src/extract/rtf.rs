//! Lector mínimo de RTF: texto, acentos y saltos de línea.

/// Grupos con datos internos que no son texto del documento.
const HIDDEN: &[&str] = &[
    "fonttbl",
    "colortbl",
    "stylesheet",
    "info",
    "pict",
    "object",
    "themedata",
    "datastore",
    "latentstyles",
    "listtable",
    "listoverridetable",
    "rsidtbl",
    "generator",
    "filetbl",
];

pub fn strip(src: &[u8]) -> String {
    let mut out = String::new();
    // Por cada grupo abierto: si está oculto y cuántos caracteres sustitutos
    // siguen a cada `\u`.
    let mut stack: Vec<(bool, usize)> = Vec::new();
    let mut hidden = false;
    let mut fallback_len = 1;
    let mut skip = 0;
    let mut surrogate: Option<u16> = None;
    let mut i = 0;

    while i < src.len() {
        match src[i] {
            b'{' => {
                stack.push((hidden, fallback_len));
                i += 1;
            }
            b'}' => {
                (hidden, fallback_len) = stack.pop().unwrap_or((false, 1));
                i += 1;
            }
            b'\\' => {
                i += 1;
                let Some(&c) = src.get(i) else { break };
                if c == b'\'' {
                    let hex = src.get(i + 1..i + 3).and_then(|h| std::str::from_utf8(h).ok());
                    if let Some(byte) = hex.and_then(|h| u8::from_str_radix(h, 16).ok()) {
                        if skip > 0 {
                            skip -= 1;
                        } else if !hidden {
                            out.push_str(&encoding_rs::WINDOWS_1252.decode(&[byte]).0);
                        }
                    }
                    i += 3;
                } else if c.is_ascii_alphabetic() {
                    let start = i;
                    while src.get(i).is_some_and(u8::is_ascii_alphabetic) {
                        i += 1;
                    }
                    let word = std::str::from_utf8(&src[start..i]).unwrap_or("");
                    let start = i;
                    if src.get(i) == Some(&b'-') {
                        i += 1;
                    }
                    while src.get(i).is_some_and(u8::is_ascii_digit) {
                        i += 1;
                    }
                    let arg: Option<i32> =
                        std::str::from_utf8(&src[start..i]).ok().and_then(|n| n.parse().ok());
                    if src.get(i) == Some(&b' ') {
                        i += 1;
                    }
                    match word {
                        "par" | "line" | "row" | "sect" | "page" if !hidden => out.push('\n'),
                        "tab" | "cell" if !hidden => out.push(' '),
                        "uc" => fallback_len = arg.unwrap_or(1).max(0) as usize,
                        "u" => {
                            // Fuera del plano básico llega como dos mitades UTF-16.
                            let unit = arg.unwrap_or(0) as u16;
                            let units = surrogate.take().into_iter().chain([unit]);
                            match char::decode_utf16(units).next() {
                                Some(Ok(ch)) if !hidden => out.push(ch),
                                Some(Err(_)) => surrogate = Some(unit),
                                _ => {}
                            }
                            skip = fallback_len;
                        }
                        w if HIDDEN.contains(&w) => hidden = true,
                        _ => {}
                    }
                } else {
                    match c {
                        b'*' => hidden = true,
                        b'~' if !hidden => out.push(' '),
                        b'\\' | b'{' | b'}' if !hidden => out.push(c as char),
                        _ => {}
                    }
                    i += 1;
                }
            }
            b'\r' | b'\n' => i += 1,
            byte => {
                if skip > 0 {
                    skip -= 1;
                } else if !hidden {
                    out.push_str(&encoding_rs::WINDOWS_1252.decode(&[byte]).0);
                }
                i += 1;
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_text_and_accents() {
        let src = br"{\rtf1\ansi{\fonttbl{\f0 Arial;}}{\*\generator X;}\f0 A\'f1o \u8364?uro\par Dos \{x\}}";
        assert_eq!(strip(src), "Año €uro\nDos {x}");
    }

    #[test]
    fn truncated_input_does_not_panic() {
        let src = br"{\rtf1 \u-10179?\u-8704? \'f";
        for end in 0..src.len() {
            strip(&src[..end]);
        }
        assert!(strip(src).contains('😀'));
    }
}
