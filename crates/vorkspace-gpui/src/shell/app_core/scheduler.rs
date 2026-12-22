//! Scheduler ownership across window handoffs.
use super::super::automation_runs::ServiceHandle;
use super::*;

pub(super) struct AutomationServiceReady(pub Result<ServiceHandle, String>);
impl EventEmitter<AutomationServiceReady> for AppCore {}

impl AppCore {
    pub(super) fn start_scheduler_clock(&mut self, cx: &mut Context<Self>) {
        if self.scheduler_clock.is_some() {
            return;
        }
        self.scheduler_clock = Some(cx.spawn(async move |core, cx| {
            loop {
                cx.background_executor()
                    .timer(std::time::Duration::from_secs(30))
                    .await;
                if !cx.update(|cx| {
                    let Some(core) = core.upgrade() else {
                        return false;
                    };
                    let (scheduler, sidebars) = {
                        let core = core.read(cx);
                        let windows: Vec<_> = core
                            .windows
                            .iter()
                            .filter_map(WeakEntity::upgrade)
                            .filter(|window| !window.read(cx).window.closing)
                            .collect();
                        let scheduler = core
                            .scheduler
                            .as_ref()
                            .and_then(WeakEntity::upgrade)
                            .filter(|window| !window.read(cx).window.closing)
                            .or_else(|| windows.first().cloned());
                        let sidebars = windows
                            .into_iter()
                            .filter(|window| window.read(cx).workspace.sidebar_visible)
                            .collect::<Vec<_>>();
                        (scheduler, sidebars)
                    };
                    if let Some(scheduler) = scheduler {
                        scheduler.update(cx, Shell::poll_automations);
                    }
                    for window in sidebars {
                        window.update(cx, |shell, cx| shell.redraw_sidebar(cx));
                    }
                    true
                }) {
                    break;
                }
            }
        }));
    }

    pub(in crate::shell) fn request_automation_service(
        &mut self,
        cx: &mut Context<Self>,
    ) -> Option<ServiceHandle> {
        if let Some(service) = &self.automation_service {
            return Some(service.clone());
        }
        if self.automation_opening.is_none() {
            let store = self.store.clone();
            let work = cx.background_executor().spawn(async move {
                let path = locked(&store)?.database_path().to_path_buf();
                let service = vorkspace_core::automations::Service::open(&path)?;
                Ok::<_, String>(Arc::new(Mutex::new(service)))
            });
            self.automation_opening = Some(cx.spawn(async move |core, cx| {
                let result = work.await;
                let _ = core.update(cx, |core, cx| {
                    core.automation_opening = None;
                    core.automation_service = result.as_ref().ok().cloned();
                    cx.emit(AutomationServiceReady(result));
                });
            }));
        }
        None
    }

    /// The requesting window takes a vacant or stale scheduler lease.
    fn claim_scheduler(&mut self, shell: &WeakEntity<Shell>) -> bool {
        match &self.scheduler {
            Some(holder) if holder.upgrade().is_some() => holder == shell,
            _ => {
                self.scheduler = Some(shell.clone());
                true
            }
        }
    }

    pub(super) fn release_scheduler(&mut self, shell: &WeakEntity<Shell>) {
        if self.scheduler.as_ref() == Some(shell) {
            self.scheduler = None;
        }
    }
}

impl Shell {
    pub(in crate::shell) fn holds_scheduler(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(core) = self.app_core.clone() else {
            return true;
        };
        let me = cx.weak_entity();
        core.update(cx, |core, _| core.claim_scheduler(&me))
    }
}
