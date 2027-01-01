use super::*;
pub(super) mod labels;
use std::sync::Mutex;
use windows::{
    Win32::{
        Foundation::{E_OUTOFMEMORY, HWND as Window, LPARAM as L, WPARAM as W},
        System::{
            Com::SAFEARRAY,
            Ole::*,
            Variant::{VARIANT, VT_I4},
        },
        UI::Accessibility::*,
    },
    core::{Error, HRESULT, IUnknown, IUnknownImpl, Interface, Result, implement},
};

pub(super) const REQUEST: u32 = WM_APP + 0x104;

#[derive(Clone)]
struct Item {
    id: usize,
    rect: Box2,
    action: Option<Action>,
    title: String,
    selected: bool,
    enabled: bool,
}

#[derive(Default)]
struct Tree {
    hwnd: usize,
    serial: usize,
    focus: Option<usize>,
    items: Vec<Item>,
}

// Providers can outlive a repaint and be queried from other threads.
// Only the window thread resolves an action against the current hit list.
static TREE: Mutex<Tree> = Mutex::new(Tree {
    hwnd: 0,
    serial: 0,
    focus: None,
    items: Vec::new(),
});
fn tree() -> std::sync::MutexGuard<'static, Tree> {
    TREE.lock().unwrap_or_else(|e| e.into_inner())
}

fn unavailable() -> Error {
    Error::from_hresult(HRESULT(UIA_E_ELEMENTNOTAVAILABLE as i32))
}

impl Tree {
    fn item(&self, id: usize) -> Result<&Item> {
        self.items
            .iter()
            .find(|i| i.id == id)
            .ok_or_else(unavailable)
    }
    fn update(&mut self, mut items: Vec<Item>, focus: Option<(Box2, Action)>) -> bool {
        for (i, new) in items.iter_mut().enumerate() {
            new.id = if let Some(old) = self.items.get(i).filter(|old| {
                old.rect == new.rect && old.action == new.action && old.title == new.title
            }) {
                old.id
            } else {
                self.serial += 1;
                self.serial
            };
        }
        let previous = self.focus;
        self.focus = items
            .iter()
            .find(|i| i.action.is_some_and(|a| Some((i.rect, a)) == focus))
            .map(|i| i.id);
        self.items = items;
        self.focus.is_some() && self.focus != previous
    }
}

fn describe(
    a: &App,
    hit: (Box2, Action),
    commands: &mut std::iter::Peekable<std::slice::Iter<'_, (String, Action, bool)>>,
) -> Option<Item> {
    let (_, action) = hit;
    let (title, selected) = if a.search.active() {
        match action {
            Action::Search(_) => ("Close".into(), false),
            _ => return None,
        }
    } else if let Some((name, _, on)) = commands.next_if(|x| x.1 == action) {
        (name.clone(), *on)
    } else {
        match action {
            Action::Check(i) => {
                let slot = a.slots.get(i)?;
                (format!("Check {}", slot.name), a.batch.checked(slot))
            }
            Action::Side(i) => {
                let slot = a.slots.get(a.selected)?;
                (
                    format!("Your side, player {}, {}", i + 1, slot.chars.get(i)?),
                    slot.local_side() == Some(i),
                )
            }
            Action::Review(review::Change::Exchange(i)) | Action::LogJump(i) => {
                let sample = a.log.as_ref()?.samples.get(i as usize)?;
                (
                    format!("Round {}, frame {}", sample.round, sample.frame),
                    a.sample == i as usize,
                )
            }
            Action::Jump(f) => (format!("Replay frame {f}"), a.frame == f),
            Action::Note(i) => {
                let (f, text) = a.slots.get(a.selected)?.review.notes.get(i)?;
                (format!("Frame {f}, {text}"), false)
            }
            _ => return None,
        }
    };
    Some(Item {
        id: 0,
        rect: hit.0,
        action: Some(action),
        title,
        selected,
        enabled: a.scan.is_none() || action == Action::Stop,
    })
}

pub(super) fn begin(hwnd: HWND) {
    if tree().hwnd == hwnd as usize {
        labels::begin();
    }
}

pub(super) fn paint(hwnd: HWND, a: &App) {
    if tree().hwnd != hwnd as usize {
        return;
    }
    let items = labels::collect(a);
    let focus = if unsafe { GetFocus() } == hwnd {
        if a.search.active() {
            a.focus
                .filter(|hit| a.hits.contains(hit))
                .or_else(|| {
                    a.hits
                        .iter()
                        .find(|hit| hit.1 == Action::SearchItem(a.search.at))
                        .copied()
                })
                .or_else(|| a.hits.first().copied())
        } else {
            a.focus
        }
    } else {
        None
    };
    let mut t = tree();
    let changed = t.update(items, focus);
    let id = t.focus;
    drop(t);
    if changed
        && let Some(id) = id
        && unsafe { UiaClientsAreListening().as_bool() }
    {
        let child: IRawElementProviderSimple = Control { id }.into();
        unsafe {
            let _ = UiaRaiseAutomationEvent(&child, UIA_AutomationFocusChangedEventId);
        }
    }
}

pub(super) fn object(hwnd: HWND, wp: usize, lp: isize) -> Option<isize> {
    if lp as i32 != UiaRootObjectId {
        return None;
    }
    if tree().hwnd == 0 {
        tree().hwnd = hwnd as usize;
        unsafe {
            InvalidateRect(hwnd, std::ptr::null(), 0);
        }
        APP.with(|cell| {
            if let Ok(state) = cell.try_borrow()
                && let Some(a) = state.as_ref()
            {
                paint(hwnd, a)
            }
        });
    }
    let root: IRawElementProviderSimple = Root.into();
    Some(unsafe { UiaReturnRawElementProvider(Window(hwnd), W(wp), L(lp), &root).0 })
}

pub(super) fn shutdown(hwnd: HWND) {
    if tree().hwnd != hwnd as usize {
        return;
    }
    *tree() = Tree::default();
    unsafe {
        UiaReturnRawElementProvider(Window(hwnd), W(0), L(0), None);
    }
}

pub(super) fn target(a: &App, id: usize) -> Option<(Box2, Action)> {
    let it = tree().item(id).ok()?.clone();
    let hit = (it.rect, it.action?);
    (a.hits.contains(&hit) && it.enabled && (a.scan.is_none() || hit.1 == Action::Stop))
        .then_some(hit)
}

fn window() -> Result<HWND> {
    let hwnd = tree().hwnd as HWND;
    if hwnd.is_null() {
        Err(unavailable())
    } else {
        Ok(hwnd)
    }
}

fn post(id: usize, invoke: bool) -> Result<()> {
    let hwnd = window()?;
    if id != 0 && {
        let t = tree();
        let it = t.item(id)?;
        !it.enabled || it.action.is_none()
    } {
        return Err(Error::from_hresult(HRESULT(UIA_E_ELEMENTNOTENABLED as i32)));
    }
    if unsafe { PostMessageW(hwnd, REQUEST, id, invoke as isize) } == 0 {
        return Err(unavailable());
    }
    Ok(())
}

#[implement(
    IRawElementProviderSimple,
    IRawElementProviderFragment,
    IRawElementProviderFragmentRoot
)]
struct Root;
#[implement(
    IRawElementProviderSimple,
    IRawElementProviderFragment,
    IInvokeProvider
)]
struct Control {
    id: usize,
}

fn control(id: usize) -> IRawElementProviderFragment {
    Control { id }.into()
}

impl IRawElementProviderFragmentRoot_Impl for Root_Impl {
    fn ElementProviderFromPoint(&self, x: f64, y: f64) -> Result<IRawElementProviderFragment> {
        let hwnd = window()?;
        let mut p = POINT {
            x: x as i32,
            y: y as i32,
        };
        unsafe {
            ScreenToClient(hwnd, &mut p);
        }
        let d = dpi(hwnd);
        let point = (p.x.saturating_mul(96) / d, p.y.saturating_mul(96) / d);
        let t = tree();
        match t.items.iter().rev().find(|i| inside(i.rect, point)) {
            Some(i) => Ok(control(i.id)),
            None => Ok(self.to_interface()),
        }
    }
    fn GetFocus(&self) -> Result<IRawElementProviderFragment> {
        tree().focus.map(control).ok_or_else(Error::empty)
    }
}

impl IInvokeProvider_Impl for Control_Impl {
    fn Invoke(&self) -> Result<()> {
        post(self.id, true)
    }
}

impl Root_Impl {
    fn key(&self) -> usize {
        0
    }
}
impl Control_Impl {
    fn key(&self) -> usize {
        self.id
    }
}

fn property(id: usize, property: UIA_PROPERTY_ID) -> Result<VARIANT> {
    let t = tree();
    if id == 0 {
        return Ok(if property == UIA_NamePropertyId {
            "Roundcheck".into()
        } else {
            VARIANT::default()
        });
    }
    let it = t.item(id)?;
    Ok(if property == UIA_NamePropertyId {
        it.title.as_str().into()
    } else if property == UIA_HelpTextPropertyId {
        it.action
            .and_then(menu::help)
            .map(VARIANT::from)
            .unwrap_or_default()
    } else if property == UIA_ControlTypePropertyId {
        if it.action.is_some() {
            UIA_ButtonControlTypeId.0.into()
        } else {
            UIA_TextControlTypeId.0.into()
        }
    } else if property == UIA_IsEnabledPropertyId {
        it.enabled.into()
    } else if property == UIA_HasKeyboardFocusPropertyId {
        (t.focus == Some(id)).into()
    } else if property == UIA_ItemStatusPropertyId && it.selected {
        "Selected".into()
    } else if property == UIA_IsKeyboardFocusablePropertyId {
        it.action.is_some().into()
    } else if [
        UIA_IsControlElementPropertyId,
        UIA_IsContentElementPropertyId,
    ]
    .contains(&property)
    {
        true.into()
    } else {
        VARIANT::default()
    })
}

fn navigate(id: usize, dir: NavigateDirection) -> Result<IRawElementProviderFragment> {
    let t = tree();
    let item = if id == 0 {
        if dir == NavigateDirection_FirstChild {
            t.items.first()
        } else if dir == NavigateDirection_LastChild {
            t.items.last()
        } else {
            None
        }
    } else {
        let i = t
            .items
            .iter()
            .position(|v| v.id == id)
            .ok_or_else(unavailable)?;
        if dir == NavigateDirection_Parent {
            return Ok(Root.into());
        }
        if dir == NavigateDirection_NextSibling {
            t.items.get(i + 1)
        } else if dir == NavigateDirection_PreviousSibling && i > 0 {
            t.items.get(i - 1)
        } else {
            None
        }
    };
    item.map(|it| control(it.id)).ok_or_else(Error::empty)
}

fn bounds(id: usize) -> Result<UiaRect> {
    let hwnd = window()?;
    let mut p = POINT::default();
    let mut r = RECT::default();
    unsafe {
        ClientToScreen(hwnd, &mut p);
        GetClientRect(hwnd, &mut r);
    }
    let d = dpi(hwnd);
    let (x, y, w, h) = if id == 0 {
        (0, 0, r.right, r.bottom)
    } else {
        let [x, y, w, h] = tree().item(id)?.rect;
        (
            px(x, d),
            px(y, d),
            px(x + w, d) - px(x, d),
            px(y + h, d) - px(y, d),
        )
    };
    Ok(UiaRect {
        left: f64::from(p.x + x),
        top: f64::from(p.y + y),
        width: f64::from(w),
        height: f64::from(h),
    })
}

fn runtime_id(id: usize) -> Result<*mut SAFEARRAY> {
    if id == 0 {
        return Ok(null_mut());
    }
    unsafe {
        let array = SafeArrayCreateVector(VT_I4, 0, 2);
        if array.is_null() {
            return Err(Error::from_hresult(E_OUTOFMEMORY));
        }
        for (i, n) in [UiaAppendRuntimeId as i32, id as i32].iter().enumerate() {
            if let Err(e) = SafeArrayPutElement(array, &(i as i32), std::ptr::from_ref(n).cast()) {
                let _ = SafeArrayDestroy(array);
                return Err(e);
            }
        }
        Ok(array)
    }
}

macro_rules! provider {
    ($ty:ty) => {
        impl IRawElementProviderSimple_Impl for $ty {
            fn ProviderOptions(&self) -> Result<ProviderOptions> {
                Ok(ProviderOptions_ServerSideProvider)
            }
            fn GetPatternProvider(&self, pattern: UIA_PATTERN_ID) -> Result<IUnknown> {
                if self.key() != 0
                    && pattern == UIA_InvokePatternId
                    && tree().item(self.key())?.action.is_some()
                {
                    self.to_interface::<IRawElementProviderSimple>()
                        .cast::<IInvokeProvider>()?
                        .cast()
                } else {
                    Err(Error::empty())
                }
            }
            fn GetPropertyValue(&self, id: UIA_PROPERTY_ID) -> Result<VARIANT> {
                property(self.key(), id)
            }
            fn HostRawElementProvider(&self) -> Result<IRawElementProviderSimple> {
                if self.key() == 0 {
                    unsafe { UiaHostProviderFromHwnd(Window(window()?)) }
                } else {
                    Err(Error::empty())
                }
            }
        }
        impl IRawElementProviderFragment_Impl for $ty {
            fn Navigate(&self, dir: NavigateDirection) -> Result<IRawElementProviderFragment> {
                navigate(self.key(), dir)
            }
            fn GetRuntimeId(&self) -> Result<*mut SAFEARRAY> {
                runtime_id(self.key())
            }
            fn BoundingRectangle(&self) -> Result<UiaRect> {
                bounds(self.key())
            }
            fn GetEmbeddedFragmentRoots(&self) -> Result<*mut SAFEARRAY> {
                Ok(null_mut())
            }
            fn SetFocus(&self) -> Result<()> {
                post(self.key(), false)
            }
            fn FragmentRoot(&self) -> Result<IRawElementProviderFragmentRoot> {
                Ok(Root.into())
            }
        }
    };
}
provider!(Root_Impl);
provider!(Control_Impl);

#[test]
fn repaint_keeps_identity_but_reused_controls_reject_old_requests() {
    let mut tree = Tree::default();
    let rect = [0, 0, 120, 40];
    let row = |name: &str| Item {
        id: 0,
        rect,
        action: Some(Action::Select(2)),
        title: name.into(),
        selected: false,
        enabled: true,
    };
    let focus = Some((rect, Action::Select(2)));
    assert!(tree.update(vec![row("Ky vs Bridget")], focus));
    let first = tree.focus.unwrap();
    assert!(!tree.update(vec![row("Ky vs Bridget")], focus));
    assert!(tree.item(first).is_ok());
    assert!(tree.update(vec![row("Ky vs Sol")], focus));
    assert!(tree.item(first).is_err());
    let last = tree.focus.unwrap();
    let mut label = row("Status");
    label.action = None;
    assert!(!tree.update(vec![label], None));
    assert!(tree.focus.is_none());
    assert!(tree.item(last).is_err());
}

#[test]
fn provider_reports_help_and_focus_until_navigation_replaces_the_page() -> Result<()> {
    let button = |x, page, title: &str| Item {
        id: 0,
        rect: [x, 0, 120, 40],
        action: Some(Action::SettingsPage(page)),
        title: title.into(),
        selected: false,
        enabled: true,
    };
    let guide = button(120, 4, "Quick start");
    let focused = Some((guide.rect, guide.action.unwrap()));
    tree().update(vec![button(0, 3, "Updates"), guide], focused);
    let root: IRawElementProviderFragment = Root.into();
    unsafe {
        let updates = root.Navigate(NavigateDirection_FirstChild)?;
        let quick = updates.Navigate(NavigateDirection_NextSibling)?;
        let item: IRawElementProviderSimple = quick.cast()?;
        let name = item.GetPropertyValue(UIA_NamePropertyId)?;
        let help = item.GetPropertyValue(UIA_HelpTextPropertyId)?;
        let focus = item.GetPropertyValue(UIA_HasKeyboardFocusPropertyId)?;
        assert_eq!(
            windows::core::BSTR::try_from(&name)?.to_string(),
            "Quick start"
        );
        assert!(
            windows::core::BSTR::try_from(&help)?
                .to_string()
                .contains("replay folder")
        );
        assert!(bool::try_from(&focus)?);
        assert!(quick.Navigate(NavigateDirection_NextSibling).is_err());
        tree().update(Vec::new(), None);
        assert!(item.GetPropertyValue(UIA_HelpTextPropertyId).is_err());
    }
    Ok(())
}
