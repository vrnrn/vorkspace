//! Send to the active provider through its turn's single stdin owner.
use super::*;
use crate::agent::LiveInput;

pub(super) struct PendingInput {
    wire: String,
    message: LiveInput,
    sent: Instant,
}

impl Kind {
    pub fn supports_live_input(self) -> bool {
        matches!(self, Self::Codex | Self::Claude | Self::Omp)
    }
}

impl Protocol {
    pub(super) fn ready(&self) -> bool {
        match self.request.kind {
            Kind::Codex => self.active_turn.is_some(),
            Kind::Claude => self.claude_prompt_sent && self.input_ready,
            Kind::Omp => self.input_ready && !self.omp.finishing,
            Kind::Unsupported => false,
        }
    }

    pub(super) fn live_input_ready(&self) -> bool {
        // A review has a turn ID and can be stopped, but Codex rejects turn/steer.
        self.ready() && !self.request.settings.codex_review
    }

    pub(super) fn send_input(
        &mut self,
        message: LiveInput,
        stdin: &mut impl Write,
        cancel: &AtomicBool,
        admit: impl FnOnce(&LiveInput) -> Result<(), String>,
    ) -> Result<(), String> {
        let kind = self.request.kind;
        if !kind.supports_live_input()
            || !self.live_input_ready()
            || self.done
            || self.pending_input.is_some()
            || self.interrupt_id.is_some()
            || cancel.load(Ordering::Acquire)
        {
            return Err("This turn is no longer accepting messages.".into());
        }
        let prompt = super::commands::prepare_prompt(
            kind,
            &message.text,
            &self.request.cwd.to_string_lossy(),
            &message.attachments,
        )?;
        let content = attachments::Content {
            prompt: &prompt,
            files: &message.attachments,
            effort: self.request.settings.effort.as_deref(),
        };
        let wire = if kind == Kind::Claude {
            super::input_uuid(&message.id)
        } else {
            format!("live-input-{}", crate::session::new_id())
        };
        let mut frame = match kind {
            Kind::Codex => json!({"id": wire,"method":"turn/steer","params":{
                "threadId":self.request.provider_id,"expectedTurnId":self.active_turn,
                "clientUserMessageId":message.id,"input":content.codex_input()
            }}),
            Kind::Claude => content.claude_input(&wire)?,
            Kind::Omp => {
                // omp correlates both admission and eventual completion for
                // prompt, while a standalone steer has only an acknowledgement.
                let mut frame = json!({"id":wire,"type":"prompt","message":prompt.trim(),"streamingBehavior":"steer"});
                let images = content.omp_images()?;
                if images.as_array().is_some_and(|images| !images.is_empty()) {
                    frame["images"] = images;
                }
                frame
            }
            _ => unreachable!(),
        };
        if kind == Kind::Codex && self.codex_context {
            let prefix = prompt.strip_suffix(&message.text).map_or(0, str::len);
            super::codex::context::route(
                &mut frame["params"],
                &self.request.settings,
                message.internal,
                prefix,
            );
        }
        // Preparation and the local commit can both outlive a Stop.
        if cancel.load(Ordering::Acquire) {
            return Err("Stopped before sending.".into());
        }
        admit(&message)?;
        if cancel.load(Ordering::Acquire) {
            return Err("Stopped before sending.".into());
        }
        write_json(stdin, frame)?;
        if kind == Kind::Claude {
            self.claude_inputs.sent(wire.clone(), message.internal);
            self.claude_result_seen = false;
            self.claude_suggestion = None;
        } else if kind == Kind::Omp {
            self.omp_live_sent(&wire);
        }
        self.pending_input = Some(PendingInput {
            wire,
            message,
            sent: Instant::now(),
        });
        Ok(())
    }

    pub(super) fn input_response(&mut self, value: &Value) -> Option<Vec<Event>> {
        if self.request.kind == Kind::Claude {
            let id = match value["type"].as_str()? {
                "command_lifecycle"
                    if matches!(value["state"].as_str(), Some("queued" | "started")) =>
                {
                    value["command_uuid"].as_str()?
                }
                "user" if value["isReplay"] == true && value["parent_tool_use_id"].is_null() => {
                    value["uuid"].as_str()?
                }
                _ => return None,
            };
            if self.prompted && self.request.settings.native_prompt_id.as_deref() == Some(id) {
                self.input_ready = true;
            }
            if value["state"] == "queued" {
                let input = self.pending_input.take_if(|input| input.wire == id)?;
                self.claude_inputs.awaiting_start.insert(input.wire);
                return Some(vec![Event::InputDuringReply(input.message)]);
            }
            return self.confirm_claude_input(id).map(|e| vec![e]);
        }
        let wire = value["id"].as_str()?;
        if !wire.starts_with("live-input-") {
            return None;
        }
        let omp = self.request.kind == Kind::Omp;
        if omp && (value["type"] != "response" || value["command"] != "prompt") {
            return None;
        }
        if omp {
            self.omp_live_response(wire, value);
        }
        let error = value.get("error").filter(|e| !e.is_null());
        if !omp && value.get("result").is_none() && error.is_none() {
            return None;
        }
        let Some(input) = self.pending_input.take_if(|i| i.wire == wire) else {
            // A late RPC reply can never claim the next input.
            return Some(vec![]);
        };
        let rejected =
            error.is_some() || (omp && value["success"] != true) || value["isError"] == true;
        let failure = if rejected {
            Some(
                value["error"]["message"]
                    .as_str()
                    .or_else(|| value["error"].as_str())
                    .unwrap_or("The provider rejected this message."),
            )
        } else if !omp && value["result"]["turnId"].as_str() != self.active_turn.as_deref() {
            Some("Codex did not confirm this message for the active turn.")
        } else {
            None
        };
        Some(vec![if let Some(error) = failure {
            Event::InputFailed {
                uncertain: !rejected,
                id: input.message.id,
                error: error.into(),
            }
        } else if omp && value["data"]["agentInvoked"] != false {
            Event::InputDuringReply(input.message)
        } else {
            self.text_key = None;
            Event::InputAccepted(input.message)
        }])
    }

    pub(super) fn confirm_claude_input(&mut self, id: &str) -> Option<Event> {
        if self.claude_inputs.awaiting_start.remove(id) {
            self.text_key = None;
            return Some(Event::InputStarted);
        }
        let input = self.pending_input.take_if(|i| i.wire == id)?;
        self.text_key = None;
        Some(Event::InputAccepted(input.message))
    }

    pub(super) fn expire_input(&mut self) -> Option<Event> {
        let input = self
            .pending_input
            .take_if(|i| i.sent.elapsed() >= Duration::from_secs(30))?;
        if self.request.kind == Kind::Claude {
            // The follow-up lacks an acknowledgement. It cannot end another
            // message's work, nor keep a completed turn open indefinitely.
            self.claude_inputs.forget(input.wire);
        }
        Some(Event::InputFailed {
            uncertain: true,
            id: input.message.id,
            error: "The provider did not confirm delivery within 30 seconds.".into(),
        })
    }
}

#[cfg(test)]
#[path = "send_tests.rs"]
mod tests;
