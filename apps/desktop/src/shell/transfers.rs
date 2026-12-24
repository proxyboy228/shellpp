//! Hand off live session entities only once the destination is available.
use super::*;
impl Shell {
    pub(super) fn transferable(&self, id: SessionId, cx: &App) -> Option<Entity<PaneGroup>> {
        let group = self.group(id)?;
        let model = group.read(cx);
        (!self.sleeping.contains(&id)
            && !model.broadcasting()
            && !self.broadcast_tabs.contains(&id)
            && model.sessions().len() == model.pane_count()
            && model
                .sessions()
                .iter()
                .all(|session| session.read(cx).movable()))
        .then(|| group.clone())
    }
    fn unlink(&mut self, id: SessionId, cx: &mut Context<Self>) {
        // Drop the subscriptions first. close_session will not release the transferred group
        // or place the running terminal in the history of closed tabs.
        self.contents.retain(|(key, _)| *key != id);
        self.close_session(id, cx);
    }
    pub(super) fn accept_tab(
        &mut self,
        source: Entity<Shell>,
        id: SessionId,
        anchor: Option<SessionId>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if source.entity_id() == cx.entity_id()
            || source.read(cx).state != self.state
            || !self.state.read(cx).is_unlocked()
            || window.has_active_dialog(cx)
        {
            return false;
        }
        let Some(group) = source.read(cx).transferable(id, cx) else {
            return false;
        };
        let style = source.read(cx).tab_style(id);
        let title = source
            .read(cx)
            .sessions
            .get(id)
            .and_then(|t| t.custom_title())
            .map(ToString::to_string);
        let panes = group
            .read(cx)
            .sessions()
            .into_iter()
            .cloned()
            .collect::<Vec<_>>();
        source.update(cx, |source, cx| source.unlink(id, cx));
        for pane in panes {
            pane.update(cx, |v, cx| v.move_to_window(window, cx));
        }
        let new_id = self.open_tab(TabSeed::Live(group), anchor, title, cx);
        if style.pinned {
            self.pinned.insert(new_id);
            self.sessions.group_pinned(&self.pinned);
        }
        if let Some(color) = style.color {
            self.marked.insert(new_id, color);
        }
        self.reveal_active_tab();
        true
    }
    pub(super) fn move_to_window(
        &mut self,
        id: SessionId,
        handle: AnyWindowHandle,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        if handle.window_id() == window.window_handle().window_id() {
            return;
        }
        let source = cx.weak_entity();
        window.defer(cx, move |_, cx| {
            let Some(source) = source.upgrade() else {
                return;
            };
            let _ = handle.update(cx, |_, window, cx| {
                if let Some(dest) = shell_for(window, cx)
                    && dest != source
                    && dest.update(cx, |v, cx| v.accept_tab(source, id, None, window, cx))
                {
                    window.activate_window();
                }
            });
        });
    }
    pub(super) fn detach_tab(&mut self, id: SessionId, window: &Window, cx: &mut Context<Self>) {
        if self.transferable(id, cx).is_none() {
            return;
        }
        let source = cx.weak_entity();
        windows::open_in_new_window(self.state.clone(), window, cx, move |dest, window, cx| {
            if let Some(source) = source.upgrade() {
                dest.accept_tab(source, id, None, window, cx);
            }
        });
    }
    pub(super) fn extract_pane(&mut self, id: SessionId, cx: &mut Context<Self>) {
        let Some(group) = self.transferable(id, cx) else {
            return;
        };
        if let Some(session) = group.update(cx, |g, cx| g.extract_active(cx)) {
            let state = self.state.clone();
            let new_group = cx.new(|cx| PaneGroup::new(state, session, cx));
            self.open_tab(TabSeed::Live(new_group), Some(id), None, cx);
        }
    }
    pub(super) fn join_next(&mut self, id: SessionId, cx: &mut Context<Self>) {
        let Some(index) = self.sessions.position(id) else {
            return;
        };
        let Some(next) = self.sessions.at(index + 1).map(SessionTab::id) else {
            return;
        };
        if self.pinned.contains(&next) {
            return;
        }
        let (Some(dest), Some(src)) = (self.transferable(id, cx), self.transferable(next, cx))
        else {
            return;
        };
        if src.read(cx).has_splits() {
            return;
        }
        let Some(session) = src.read(cx).active_session().cloned() else {
            return;
        };
        if dest.update(cx, |g, cx| g.accept_session(session, cx)) {
            self.unlink(next, cx);
            self.set_top_tab(TopTab::Session(id), cx);
        }
    }
}
