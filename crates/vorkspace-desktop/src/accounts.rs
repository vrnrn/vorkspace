//! One provider-owned sign-in per CLI. No credential writes or copies here.
mod ui;
use std::{
    collections::{HashMap, HashSet},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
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
            identities: HashMap::new(),
            reads: HashMap::new(),
            revealed: HashSet::new(),
            mask_emails: true,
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
    complete: bool,
    error: Option<String>,
}

pub(crate) struct Accounts {
    identities: HashMap<Kind, Option<accounts::Identity>>,
    reads: HashMap<Kind, vorkui::Task<()>>,
    revealed: HashSet<Kind>,
    pub mask_emails: bool,
    signin: Option<SignIn>,
    dialog_focus: vorkui::FocusHandle,
    previous_focus: Option<vorkui::FocusHandle>,
    dialog_presented: bool,
}

impl Accounts {
    pub(crate) fn hide_emails(&mut self) {
        self.revealed.clear();
    }

    pub(crate) fn load_provider(&mut self, kind: Kind, force: bool, cx: &mut Context<Self>) {
        if cfg!(test)
            || (!force && (self.reads.contains_key(&kind) || self.identities.contains_key(&kind)))
        {
            return;
        }
        let read = cx
            .background_executor()
            .spawn(async move { accounts::read(kind) });
        self.reads.insert(
            kind,
            cx.spawn(async move |this, cx| {
                let identity = read.await;
                let _ = this.update(cx, |this, cx| {
                    this.revealed.remove(&kind);
                    this.identities.insert(kind, identity);
                    this.reads.remove(&kind);
                    cx.notify();
                });
            }),
        );
    }

    pub(crate) fn begin_auth(&mut self, kind: Kind, cx: &mut Context<Self>) {
        if self
            .signin
            .as_ref()
            .is_some_and(|signin| signin.error.is_none())
        {
            return;
        }
        let cancel = Arc::new(AtomicBool::new(false));
        self.signin = Some(SignIn {
            kind,
            cancel: cancel.clone(),
            complete: false,
            error: None,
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
                    signin.complete = result.is_ok();
                    signin.error = result.err();
                    this.load_provider(kind, true, cx);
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
