//! Local selection is authoritative. A lost HTTP reply is recovered by querying
//! the same change ID, never by re-running the local change or a queue operation.
use super::*;
use std::sync::atomic::Ordering;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Changed {
    committed: bool,
    previous_version: u64,
    target_version: u64,
    change_id: String,
}

impl Registration {
    pub(super) fn version(&self, area: Area) -> u64 {
        self.versions[usize::from(area == Area::Parallel)].load(Ordering::Acquire)
    }
    pub(super) fn route(&self, area: Area) -> ChatRoute {
        ChatRoute {
            target_version: self.version(area),
            ..self.pin.route(area)
        }
    }
    pub(super) fn frozen(&self, area: Area) -> bool {
        self.changing
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .contains_key(&area)
    }
    pub(in crate::remote) fn needs_status(&self, area: Area) -> bool {
        self.now().areas.get(&area).is_some_and(|r| r.republish) && !self.frozen(area)
    }
    pub(in crate::remote) fn begin_area_change(&self, target: QueueTarget, id: Uuid) -> bool {
        let mut now = self.now();
        let mut changing = self.changing.lock().unwrap_or_else(PoisonError::into_inner);
        if changing.contains_key(&target.chat_area) {
            return false;
        }
        changing.insert(target.chat_area, id);
        now.withdraw(target.chat_area);
        now.areas.entry(target.chat_area).or_default().republish = true;
        true
    }
    pub(in crate::remote) fn finish_area_change(&self, area: Area, id: Uuid) {
        let mut changing = self.changing.lock().unwrap_or_else(PoisonError::into_inner);
        if changing.get(&area) == Some(&id) {
            changing.remove(&area);
        }
    }
    /// Only the lane for this area may wait on HTTP. The account, opening and
    /// local selection are checked on both sides of the network boundary.
    pub(in crate::remote) async fn sync_area(
        &self,
        socket: Uuid,
        office: &Office,
        store: &Store,
        area: Area,
    ) -> Result<()> {
        if self.frozen(area) {
            return Err(Issue::Unconfirmed);
        }
        let slot = || {
            store
                .office_slot(self.pin.project, area)
                .map_err(|_| Issue::Stale)
        };
        let (version, change) = slot()?;
        let mut previous = self.version(area);
        if version == previous {
            return Ok(());
        }
        let proof = {
            let mut now = self.opened(socket)?;
            now.withdraw(area);
            let mount = now.mount.as_ref().ok_or(Issue::Stale)?;
            if !mount.link.greeting().area_change || previous > version {
                return Err(Issue::Conflict);
            }
            mount.proof.clone()
        };
        let route = self.route(area);
        let (user, machine) = {
            let state = office.session.read().await;
            self.original(store, &state)?;
            let (user, machine) = credentials(&state)?;
            (user.clone(), machine.clone())
        };
        for query in [true, false] {
            self.can_publish(socket)?;
            if self.frozen(area) || !self.is_open(socket) || slot()? != (version, change.clone()) {
                return Err(Issue::Stale);
            }
            let mut body = json!(proof);
            body["workspacePath"] = json!(route.workspace_path);
            body["chatArea"] = json!(area);
            body["conversationId"] = json!(route.conversation_id);
            body["target"] = json!(route.target);
            body["previousVersion"] = json!(previous);
            body["targetVersion"] = json!(version);
            body["changeId"] = json!(change);
            body["query"] = json!(query);
            let ack: Changed = office
                .service
                .manage(&user, &machine, "area", Some(body))
                .await?;
            if ack.change_id != change || ack.target_version != version {
                return Err(Issue::Invalid);
            }
            if !ack.committed {
                // A previous local change may have committed just before its
                // response was lost. Do not publish that intermediate slot.
                if !query || !(previous..version).contains(&ack.previous_version) {
                    return Err(Issue::Conflict);
                }
                previous = ack.previous_version;
                continue;
            }
            let mut state = office.session.write().await;
            self.original(store, &state)?;
            let mut now = self.opened(socket)?;
            now.mount
                .as_ref()
                .ok_or(Issue::Stale)?
                .proof
                .matches(&proof)?;
            now.withdraw(area);
            self.versions[usize::from(area == Area::Parallel)].store(version, Ordering::Release);
            state.slots.insert((self.pin.project, area), version);
            drop(now);
            drop(state);
            if slot()? != (version, change) || self.frozen(area) {
                return Err(Issue::Stale);
            }
            return Ok(());
        }
        Err(Issue::Unconfirmed)
    }
}
