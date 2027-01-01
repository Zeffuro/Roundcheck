use super::*;

type Text = Vec<(Box2, String)>;
thread_local! { static LABELS:RefCell<Option<Text>>=const{RefCell::new(None)}; }

pub(in crate::ui) fn begin() {
    LABELS.with_borrow_mut(|labels| *labels = Some(Vec::new()));
}

pub(in crate::ui) fn restart() {
    LABELS.with_borrow_mut(|labels| {
        if let Some(labels) = labels {
            labels.clear()
        }
    });
}

pub(in crate::ui) fn push(b: Box2, s: &str) {
    LABELS.with_borrow_mut(|labels| {
        if let Some(labels) = labels {
            labels.push((b, s.to_owned()));
        }
    });
}

fn within([x, y, w, h]: Box2, b: Box2) -> bool {
    inside(b, (x + w / 2, y + h / 2))
}

pub(super) fn collect(a: &App) -> Vec<Item> {
    let labels = LABELS.take().unwrap_or_default();
    let mut items = Vec::new();
    let mut commands = a.commands.iter().peekable();
    for &hit in &a.hits {
        let (b, action) = hit;
        if let Some(it) = describe(a, hit, &mut commands) {
            items.push(it);
        } else if action != Action::Seek {
            let text = labels
                .iter()
                .filter(|(r, _)| within(*r, b))
                .map(|(_, s)| s.as_str())
                .collect::<Vec<_>>()
                .join(", ");
            if !text.is_empty() {
                items.push(Item {
                    id: 0,
                    rect: b,
                    action: Some(action),
                    title: text,
                    selected: action == Action::SearchItem(a.search.at),
                    enabled: a.scan.is_none(),
                });
            }
        }
    }
    let buttons = items.len();
    for (rect, title) in labels {
        if items[..buttons].iter().any(|it| within(rect, it.rect)) {
            continue;
        }
        items.push(Item {
            id: 0,
            rect,
            title,
            action: None,
            selected: false,
            enabled: true,
        });
    }
    items
}
