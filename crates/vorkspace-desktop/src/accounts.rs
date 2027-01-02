//! One provider-owned sign-in per CLI. No credential writes or copies here.
mod ui;
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};
use vorkspace_core::{accounts, provider::Kind};
use vorkui::{App, Context, Entity, Global, Window, prelude::*};

struct Shared(Entity<Accounts>);
impl Global for Shared {}

pub(crate) fn get(cx: &App) -> Option<Entity<Accounts>> {
    cx.try_global::<Shared>().map(|s| s.0.clone())
}

pub(crate) fn install(cx: &mut App) {
    if get(cx).is_none() {
        let center = cx.new_entity(|cx| Accounts {
            signin: None,
            dialog_focus: cx.focus_handle(),
            previous_focus: None,
            dialog_presented: false,
        });
        cx.set_global(Shared(center));
    }
}

struct SignIn {
    kind: Kind,
    cancel: Arc<AtomicBool>,
    succeeded: Option<bool>,
}

pub(crate) struct SignedIn(pub(crate) Kind);
impl vorkui::EventEmitter<SignedIn> for Accounts {}

pub(crate) struct Accounts {
    signin: Option<SignIn>,
    dialog_focus: vorkui::FocusHandle,
    previous_focus: Option<vorkui::FocusHandle>,
    dialog_presented: bool,
}

impl Accounts {
    pub(crate) fn begin_auth(&mut self, kind: Kind, cx: &mut Context<Self>) {
        if self
            .signin
            .as_ref()
            .is_some_and(|signin| signin.succeeded != Some(false))
        {
            return;
        }
        let cancel = Arc::new(AtomicBool::new(false));
        self.signin = Some(SignIn {
            kind,
            cancel: cancel.clone(),
            succeeded: None,
        });
        let request = cancel.clone();
        let work = cx.background_executor().spawn(async move {
            let result = accounts::authenticate(kind, cancel);
            vorkspace_core::catalog::invalidate(kind);
            result
        });
        cx.spawn(async move |this, cx| {
            let result = work.await;
            let _ = this.update(cx, |this, cx| {
                if let Some(signin) = &mut this.signin
                    && Arc::ptr_eq(&signin.cancel, &request)
                {
                    signin.succeeded = Some(result.is_ok());
                    if result.is_ok() {
                        cx.emit(SignedIn(kind));
                    }
                    cx.notify();
                }
            });
        })
        .detach();
        cx.notify();
    }
}

impl Drop for Accounts {
    fn drop(&mut self) {
        if let Some(signin) = &self.signin {
            signin.cancel.store(true, Ordering::Relaxed);
        }
    }
}
