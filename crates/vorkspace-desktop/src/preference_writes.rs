//! Pickers can run inside a Shell update. Publish their choices to other
//! pickers now, then merge just the edited fields into the workspace once.
use std::rc::Rc;
use vorkspace_ui::preferences::Preferences;
use vorkui::{App, EntityId, Global};

struct Writer {
    owner: EntityId,
    flush: Rc<dyn Fn(&mut App)>,
    pending: Option<(Preferences, Preferences)>,
}
impl Global for Writer {}

pub(crate) fn install(owner: EntityId, flush: impl Fn(&mut App) + 'static, cx: &mut App) -> bool {
    if cx
        .try_global::<Writer>()
        .is_some_and(|old| old.owner == owner)
    {
        return false;
    }
    cx.set_global(Writer {
        owner,
        flush: Rc::new(flush),
        pending: None,
    });
    true
}

pub(crate) fn remember(cx: &mut App, edit: impl FnOnce(&mut Preferences)) {
    let Some(current) = cx.try_global::<Preferences>() else {
        return;
    };
    let mut after = current.clone();
    edit(&mut after);
    if current == &after {
        return;
    }
    if cx.has_global::<Writer>() {
        let before = cx.remove_global::<Preferences>();
        let writer = cx.global_mut::<Writer>();
        if let Some((_, staged)) = &mut writer.pending {
            staged.apply_edits(&before, &after);
        } else {
            writer.pending = Some((before, after.clone()));
            let flush = writer.flush.clone();
            cx.defer(move |cx| flush(cx));
        }
    }
    cx.set_global(after);
}

pub(crate) fn merge_pending(cx: &App, owner: EntityId, prefs: &Preferences) -> Option<Preferences> {
    let writer = cx.try_global::<Writer>().filter(|w| w.owner == owner)?;
    let (before, after) = writer.pending.as_ref()?;
    if prefs == after || before == after {
        return None;
    }
    let mut merged = prefs.clone();
    merged.apply_edits(before, after);
    Some(merged)
}

pub(crate) fn apply_pending(cx: &mut App, owner: EntityId, prefs: &mut Preferences) {
    if cx
        .try_global::<Writer>()
        .is_some_and(|w| w.owner == owner && w.pending.is_some())
        && let Some((before, after)) = cx.global_mut::<Writer>().pending.take()
    {
        prefs.apply_edits(&before, &after);
    }
}
