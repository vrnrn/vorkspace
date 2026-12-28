use crate::window::Watchers;
use crate::*;
use std::{
    hash::{Hash, Hasher},
    sync::atomic::{AtomicU64, Ordering},
};

#[derive(Debug, Clone)]
pub struct FocusHandle {
    pub(crate) id: u64,
    pub(crate) tab: bool,
}
impl PartialEq for FocusHandle {
    fn eq(&self, other: &Self) -> bool {
        self.id == other.id
    }
}
impl Eq for FocusHandle {}
impl Hash for FocusHandle {
    fn hash<H: Hasher>(&self, h: &mut H) {
        self.id.hash(h)
    }
}
pub trait Focusable {
    fn focus_handle(&self, cx: &App) -> FocusHandle;
}
impl<T: Focusable + 'static> Focusable for Entity<T> {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.read(cx).focus_handle(cx)
    }
}
impl App {
    pub fn focus_handle(&self) -> FocusHandle {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        FocusHandle {
            id: NEXT.fetch_add(1, Ordering::Relaxed),
            tab: false,
        }
    }
}
impl FocusHandle {
    pub(crate) fn auto(scope: u64) -> Self {
        Self {
            id: scope | (1 << 63),
            tab: false,
        }
    }
    pub fn tab_stop(mut self, value: bool) -> Self {
        self.tab = value;
        self
    }
    pub fn is_focused(&self, w: &Window) -> bool {
        w.input.focus.as_ref() == Some(self)
    }
    pub fn contains_focused(&self, w: &Window, _: &App) -> bool {
        self.is_focused(w)
            || w.focus_route()
                .iter()
                .any(|&i| w.frame.regions[i].rules.focus.as_ref() == Some(self))
    }
    pub fn dispatch_action(&self, a: &dyn Action, w: &mut Window, cx: &mut App) {
        w.action_in(a, Some(self), cx);
    }
}
impl Window {
    pub(crate) fn route_to(&self, focus: Option<&FocusHandle>) -> Vec<usize> {
        let mut route = vec![];
        let mut node = focus.and_then(|handle| {
            self.frame
                .regions
                .iter()
                .rposition(|r| r.rules.focus.as_ref() == Some(handle))
        });
        while let Some(i) = node {
            route.push(i);
            node = self.frame.regions[i].parent;
        }
        route
    }
    pub(crate) fn focus_route(&self) -> Vec<usize> {
        self.route_to(self.input.focus.as_ref())
    }
    pub fn focused(&self, _: &App) -> Option<FocusHandle> {
        self.input.focus.clone()
    }
    pub fn focus(&mut self, f: &FocusHandle, cx: &mut App) {
        self.change_focus(Some(f.clone()), cx);
    }
    pub fn blur(&mut self, cx: &mut App) {
        self.change_focus(None, cx);
    }
    pub fn focus_lost_restore_target(&self, _: &App) -> Option<FocusHandle> {
        self.input
            .ancestors
            .iter()
            .find(|h| {
                self.frame
                    .regions
                    .iter()
                    .any(|r| r.rules.focus.as_ref() == Some(h))
            })
            .cloned()
    }
    fn change_focus(&mut self, to: Option<FocusHandle>, cx: &mut App) {
        if to == self.input.focus {
            return;
        }
        let from = std::mem::replace(&mut self.input.focus, to.clone());
        for region in &self.frame.regions {
            if let Some(f) = &region.rules.focus
                && (Some(f) == from.as_ref() || Some(f) == to.as_ref())
            {
                self.invalid.insert(region.owner);
            }
        }
        self.needs_paint = true;
        // A focus transfer often happens inside an edit of the field's owner.
        // Notify after returning the field, and the window, to their stores.
        let window = self.window_handle();
        cx.defer(move |app| {
            let _ = window.update(app, |_, w, cx| {
                if let Some(f) = from
                    && let Some(callbacks) = w.signals.blur.get(&f).map(Watchers::snapshot)
                {
                    callbacks.for_each(|cb| cb(w, cx));
                }
                if let Some(f) = to
                    && let Some(callbacks) = w.signals.focus.get(&f).map(Watchers::snapshot)
                {
                    callbacks.for_each(|cb| cb(w, cx));
                }
            });
        });
    }
    pub(crate) fn validate_focus(&mut self, cx: &mut App) {
        let Some(focus) = self.input.focus.clone() else {
            return;
        };
        let route = self.focus_route();
        if !route.is_empty() {
            if self.input.tracked.as_ref() != Some(&focus) {
                let target = self.frame.regions[route[0]].bounds;
                for &index in &route[1..] {
                    let region = &self.frame.regions[index];
                    if region.rules.reveal_focus
                        && let Some(scroll) = &region.rules.scroll
                    {
                        if scroll.reveal_bounds(target) {
                            self.invalidate(region.owner);
                        }
                        break;
                    }
                }
            }
            self.input.ancestors = route[1..]
                .iter()
                .filter_map(|&i| self.frame.regions[i].rules.focus.clone())
                .collect();
            self.input.tracked = Some(focus);
        } else if self.input.tracked.as_ref() == Some(&focus) {
            self.input.tracked = None;
            self.blur(cx);
            self.signals.lost.snapshot().for_each(|f| f(self, cx));
        }
    }
    pub fn focus_next(&mut self, cx: &mut App) {
        self.navigate(None, false, cx)
    }
    pub fn focus_prev(&mut self, cx: &mut App) {
        self.navigate(None, true, cx)
    }
    pub fn focus_tab_within(&mut self, root: &FocusHandle, rev: bool, cx: &mut App) {
        self.navigate(Some(root), rev, cx)
    }
    fn navigate(&mut self, root: Option<&FocusHandle>, rev: bool, cx: &mut App) {
        let mut targets = vec![];
        for (i, r) in self.frame.regions.iter().enumerate() {
            let Some(h) = r.rules.focus.as_ref() else {
                continue;
            };
            if let Some(scope) = root {
                let mut cursor = Some(i);
                while let Some(j) = cursor {
                    let parent = &self.frame.regions[j];
                    if parent.rules.focus.as_ref() == Some(scope) {
                        break;
                    }
                    cursor = parent.parent;
                }
                if cursor.is_none() {
                    continue;
                }
            }
            if r.rules.tab.unwrap_or(h.tab) || h.is_focused(self) {
                targets.push((r.rules.order, h.clone(), r.rules.tab.unwrap_or(h.tab)));
            }
        }
        targets.sort_by_key(|t| t.0);
        if rev {
            targets.reverse();
        }
        let start = targets
            .iter()
            .position(|t| t.1.is_focused(self))
            .map_or(0, |i| i + 1);
        if let Some((_, h, _)) = targets
            .iter()
            .cycle()
            .skip(start)
            .take(targets.len())
            .find(|(_, _, stop)| *stop)
        {
            self.input.keyboard = true;
            self.focus(h, cx);
        }
    }
}

impl<T: 'static> Context<'_, T> {
    fn watch_window(
        &self,
        set: &Watchers,
        mut f: impl FnMut(&mut T, &mut Window, &mut Context<T>) + 'static,
    ) -> Subscription {
        let owner = self.weak_entity();
        set.add(Box::new(move |window, app| {
            let _ = owner.update(app, |this, cx| f(this, window, cx));
        }))
    }
    pub fn on_focus(
        &self,
        handle: &FocusHandle,
        w: &mut Window,
        f: impl FnMut(&mut T, &mut Window, &mut Context<T>) + 'static,
    ) -> Subscription {
        self.watch_window(w.signals.focus.entry(handle.clone()).or_default(), f)
    }
    pub fn on_blur(
        &self,
        handle: &FocusHandle,
        w: &mut Window,
        f: impl FnMut(&mut T, &mut Window, &mut Context<T>) + 'static,
    ) -> Subscription {
        self.watch_window(w.signals.blur.entry(handle.clone()).or_default(), f)
    }
    pub fn on_focus_lost(
        &self,
        w: &Window,
        f: impl FnMut(&mut T, &mut Window, &mut Context<T>) + 'static,
    ) -> Subscription {
        self.watch_window(&w.signals.lost, f)
    }
    pub fn observe_window_activation(
        &self,
        w: &Window,
        f: impl FnMut(&mut T, &mut Window, &mut Context<T>) + 'static,
    ) -> Subscription {
        self.watch_window(&w.signals.active, f)
    }
    pub fn observe_window_visibility(
        &self,
        w: &Window,
        f: impl FnMut(&mut T, &mut Window, &mut Context<T>) + 'static,
    ) -> Subscription {
        self.watch_window(&w.signals.visible, f)
    }
    pub fn observe_window_bounds(
        &self,
        w: &Window,
        f: impl FnMut(&mut T, &mut Window, &mut Context<T>) + 'static,
    ) -> Subscription {
        self.watch_window(&w.signals.bounds, f)
    }
    pub fn processor<E, R, F>(
        &self,
        f: F,
    ) -> impl Fn(E, &mut Window, &mut App) -> R + 'static + use<E, R, T, F>
    where
        E: 'static,
        R: 'static,
        F: Fn(&mut T, E, &mut Window, &mut Context<T>) -> R + 'static,
    {
        let owner = self.weak_entity();
        move |arg, w, cx| {
            owner
                .update(cx, |this, cx| f(this, arg, w, cx))
                .expect("live processor owner")
        }
    }
}
