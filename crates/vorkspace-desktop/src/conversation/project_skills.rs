//! Project skill files update existing composer catalogs without a provider turn.
use super::*;
use vorkspace_core::provider::NativeCommand;

impl Conversation {
    fn matches_skill_project(&self, project: &str, provider: Kind) -> bool {
        Kind::from_id(&self.summary.provider) == provider
            && vorkspace_core::files::path_key(&self.summary.cwd)
                == vorkspace_core::files::path_key(project)
    }

    pub(crate) fn project_skill_names(
        &self,
        project: &str,
        provider: Kind,
        cx: &App,
    ) -> Vec<String> {
        if self.matches_skill_project(project, provider) {
            self.completion.read(cx).project_skill_names()
        } else {
            Vec::new()
        }
    }

    pub(crate) fn update_project_skill(
        &mut self,
        project: &str,
        provider: Kind,
        name: &str,
        command: Option<NativeCommand>,
        cx: &mut Context<Self>,
    ) {
        if self.matches_skill_project(project, provider) {
            self.completion.update(cx, |completion, cx| {
                completion.set_project_skill(name, command, cx)
            });
        }
    }
}
