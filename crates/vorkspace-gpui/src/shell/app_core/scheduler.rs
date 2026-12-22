//! Schedule work while the app is open, including when its window is hidden.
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
                let active = cx.update(|cx| {
                    let shell = core.upgrade()?.read(cx).shell()?;
                    shell.update(cx, |shell, cx| {
                        shell.poll_automations(cx);
                        if shell.workspace.sidebar_visible {
                            shell.redraw_sidebar(cx);
                        }
                    });
                    Some(())
                });
                if active.is_none() {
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
}
