pub(super) const SLUGS: [&str; roundcheck::CHARACTERS.len()] = [
    "sol", "kyk", "may", "axl", "chp", "pot", "fau", "mll", "zat", "ram", "leo", "nag", "gio",
    "anji", "ino", "gld", "jko", "cos", "bkn", "tst", "bgt", "sin", "bed", "ask", "jhn", "elp",
    "aba", "sly", "dzy", "ven", "uni", "luc", "jam", "rbk", "ragna",
];

pub(super) fn url(html: &str, id: usize) -> Option<&str> {
    let slug = SLUGS.get(id)?;
    let key = format!("/ggst/en/character/{slug}/");
    for link in html.split("<a").skip(1) {
        let Some((tag, body)) = link.split_once('>') else {
            continue;
        };
        if attribute(tag, "href") != Some(key.as_str()) {
            continue;
        }
        let image = body
            .split_once("</a>")?
            .0
            .split_once("<img")?
            .1
            .split_once('>')?
            .0;
        let path = attribute(image, "src")?;
        let relative = path.strip_prefix("/ggst/en/wordpress/wp-content/uploads/")?;
        if relative.ends_with(".jpg")
            && !relative.contains("..")
            && relative
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"/_-.".contains(&b))
        {
            return Some(path);
        }
    }
    None
}

fn attribute<'a>(tag: &'a str, key: &str) -> Option<&'a str> {
    let value = tag
        .split_ascii_whitespace()
        .find_map(|s| s.strip_prefix(&format!("{key}=")))?
        .trim_matches(['"', '\'']);
    Some(
        value
            .strip_prefix("https://www.guiltygear.com")
            .unwrap_or(value),
    )
}

pub(super) fn jpeg(data: &[u8]) -> bool {
    dimensions(data).is_some_and(|(w, h)| {
        (32..=1024).contains(&w) && (32..=1024).contains(&h) && w.abs_diff(h) <= 8
    })
}

fn dimensions(data: &[u8]) -> Option<(u16, u16)> {
    let mut bytes = data.strip_prefix(&[255, 216])?.strip_suffix(&[255, 217])?;
    let mut size = None;
    while let Some((&marker, body)) = bytes.strip_prefix(&[255])?.split_first() {
        let len = usize::from(u16::from_be_bytes(body.first_chunk::<2>()?.to_owned()));
        if len < 2 {
            return None;
        }
        let segment = body.get(2..len)?;
        match marker {
            0xc0..=0xc2 if size.is_none() => {
                let [8, a, b, c, d, ..] = *segment else {
                    return None;
                };
                size = Some((u16::from_be_bytes([c, d]), u16::from_be_bytes([a, b])));
            }
            0xda => return size.filter(|_| body.len() > len),
            0xe0..=0xef | 0xfe | 0xc4 | 0xdb | 0xdd => (),
            _ => return None,
        }
        bytes = &body[len..];
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn uses_exact_slug_and_scopes_image_to_link() {
        let html = r#"<a href="/ggst/en/character/sol/"></a>
        <a
           href="https://www.guiltygear.com/ggst/en/character/kyk/"
        ><span><img src="/ggst/en/wordpress/wp-content/uploads/2020/09/archive_kyk.jpg"></span></a>"#;
        assert!(url(html, 0).is_none());
        assert!(url(html, 1).unwrap().ends_with("archive_kyk.jpg"));
        assert!(url(&html.replace("/2020/", "/../"), 1).is_none());
        assert!(url(&html.replace("src=\"/", "src=\"https://example.com/"), 1).is_none());
        assert!(url(html, 35).is_none());
    }

    #[test]
    fn requires_bounded_square_dimensions_and_scan() {
        let mut bytes = [
            255, 216, 255, 192, 0, 8, 8, 1, 50, 1, 50, 1, 255, 218, 0, 2, 1, 255, 217,
        ];
        assert!(jpeg(&bytes));
        assert!(!jpeg(&bytes[..16]));
        bytes[7] = 30;
        assert!(!jpeg(&bytes));
        bytes[5] = 0;
        assert!(!jpeg(&bytes));
    }
}
