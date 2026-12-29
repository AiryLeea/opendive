//! One parked transport per portable MCP connection. The display, input worker,
//! recorder, policy and capture thread are always torn down between tasks.
use super::{Credentials, ResolvedTarget, SkydiveSession};
use crate::preferences::Preferences;
use opendyv_protocol::{ClientEvent, ServerEvent};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::sync::{
    Arc, Mutex, OnceLock,
    atomic::{AtomicBool, Ordering},
};
use std::time::Duration;
use tokio::sync::oneshot;

const TTL: Duration = Duration::from_secs(15);

#[derive(Clone, PartialEq)]
struct Scope {
    key: String,
    restrictions: Value,
    preferences: Option<Preferences>,
    identity: [u8; 32],
    target: Option<ResolvedTarget>,
    display: Option<(u32, i32, i32, u32, u32, u32)>,
}

struct Parked {
    scope: Scope,
    claim: oneshot::Sender<bool>,
    task: tokio::task::JoinHandle<Option<(SkydiveSession, Option<u64>)>>,
}

#[derive(Clone, Default)]
pub(crate) struct Pool(Arc<Mutex<Option<Parked>>>);

impl Pool {
    pub(crate) async fn clear(&self) {
        let slot = self.0.lock().unwrap().take();
        if let Some(slot) = slot {
            let _ = slot.claim.send(false);
            if let Ok(Some((session, _))) = slot.task.await {
                let _ = session.close().await;
            }
        }
    }

    pub(crate) fn lease(&self, key: String, restrictions: Value) -> Lease {
        Lease {
            pool: self.clone(),
            scope: Scope { key, restrictions, preferences: None, identity: [0; 32], target: None, display: None },
            clean: Default::default(),
            permit: Default::default(),
            resumed: Default::default(),
            last_seq: Default::default(),
        }
    }
}

#[derive(Clone)]
pub(crate) struct Lease {
    pool: Pool,
    scope: Scope,
    pub(crate) permit: Arc<AtomicBool>,
    pub(crate) resumed: Arc<AtomicBool>,
    pub(super) clean: Arc<AtomicBool>,
    pub(super) last_seq: Arc<OnceLock<Option<u64>>>,
}

impl Lease {
    pub(super) fn bind(
        &mut self,
        creds: &Credentials,
        target: &ResolvedTarget,
        prefs: Option<Preferences>,
        display: &opendyv_platform::DisplayInfo,
    ) {
        let mut hash = Sha256::new();
        hash.update(creds.access_token.as_bytes());
        hash.update([0]);
        hash.update(creds.account_id.as_deref().unwrap_or_default().as_bytes());
        self.scope.identity = hash.finalize().into();
        self.scope.target = Some(target.clone());
        self.scope.preferences = prefs;
        self.scope.display =
            Some((display.id, display.x, display.y, display.width, display.height, display.scale_factor.to_bits()));
    }

    pub(super) async fn take(&self) -> Option<(SkydiveSession, Option<u64>)> {
        let slot = self.pool.0.lock().unwrap().take()?;
        let same = slot.scope == self.scope;
        let _ = slot.claim.send(same);
        let (session, last) = slot.task.await.ok()??;
        if same && !*session.closed_watcher().borrow() {
            self.resumed.store(true, Ordering::Release);
            return Some((session, last));
        }
        let _ = session.close().await;
        None
    }

    pub(super) async fn finish(self, mut session: SkydiveSession, ok: bool) {
        if !ok
            || !self.clean.load(Ordering::Acquire)
            || !self.permit.load(Ordering::Acquire)
            || *session.closed_watcher().borrow()
        {
            if session.close().await.is_err() {
                tracing::warn!("Could not close leased transport");
            }
            return;
        }
        let last = self.last_seq.get().copied().flatten();
        let (claim, mut request) = oneshot::channel();
        let deadline = tokio::time::Instant::now() + TTL;
        let task = tokio::spawn(async move {
            loop {
                tokio::select! {
                    biased;
                    _ = tokio::time::sleep_until(deadline) => break,
                    event=session.next_event()=>match event {
                        Some(ServerEvent::TelemetryFrame(_) | ServerEvent::MemoryUpdate{..}
                            |ServerEvent::MemoryUpdateChunk{..}|ServerEvent::ComputerLabelUpdated{..}
                            |ServerEvent::AudioClear{})=>continue,
                        // Late input, safety changes and disconnects invalidate the parked session.
                        _=>break,
                    },
                    reuse=&mut request=>{
                        if reuse==Ok(true){return Some((session,last));}
                        break;
                    }
                }
            }
            let _ = session.close().await;
            None
        });
        *self.pool.0.lock().unwrap() = Some(Parked { scope: self.scope, claim, task });
    }
}

/// A resumed task must receive its own input.accepted before any command.
/// An ordered DataChannel places this boundary after all earlier messages.
#[derive(Default)]
pub(super) struct Boundary {
    expected: OnceLock<(String, String)>,
    accepted: AtomicBool,
}

impl Boundary {
    pub(super) fn submit(&self, event: &ClientEvent) {
        if let ClientEvent::InputTextAppend { event_id, submission_id: Some(id), .. } = event {
            let _ = self.expected.set((event_id.clone(), id.clone()));
        }
    }
    pub(super) fn check(&self, event: &ServerEvent) -> bool {
        if self.accepted.load(Ordering::Acquire) {
            return true;
        }
        if let ServerEvent::InputAccepted { client_event_id, submission_id } = event
            && let Some((e, s)) = self.expected.get()
            && (client_event_id.is_some() || submission_id.is_some())
            && client_event_id.as_ref().is_none_or(|id| id == e)
            && submission_id.as_ref().is_none_or(|id| id == s)
        {
            self.accepted.store(true, Ordering::Release);
        }
        !matches!(event, ServerEvent::ComputerCommands { .. } | ServerEvent::ToolCall { .. })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn changing_scope_invalidates_the_lease() {
        let pool = Pool::default();
        let mut a = pool.lease("one".into(), serde_json::json!({"curtain":true}));
        let mut b = a.clone();
        let mut creds = Credentials {
            access_token: "test".into(),
            account_id: Some("a".into()),
            source: opendyv_auth::AuthSource::EnvVar,
        };
        let target = ResolvedTarget { signaling_url: None, model: None, discovered: false };
        let display = opendyv_platform::DisplayInfo {
            id: 1,
            name: "test".into(),
            x: 0,
            y: 0,
            width: 1920,
            height: 1200,
            scale_factor: 1.0,
            is_primary: true,
        };
        a.bind(&creds, &target, None, &display);
        b.bind(&creds, &target, None, &display);
        assert!(a.scope == b.scope);
        creds.account_id = Some("b".into());
        b.bind(&creds, &target, None, &display);
        assert!(a.scope != b.scope);
        b = a.clone();
        b.scope.restrictions = serde_json::Value::Null;
        assert!(a.scope != b.scope);
        b = a.clone();
        b.scope.key = "two".into();
        assert!(a.scope != b.scope);
    }
    #[test]
    fn unrelated_receipts_cannot_enable_input() {
        let gate = Boundary::default();
        let commands = ServerEvent::ComputerCommands { batch_seq: Some(7), updates: vec![] };
        assert!(!gate.check(&commands));
        let event = ClientEvent::text_prompt("next");
        gate.submit(&event);
        let ClientEvent::InputTextAppend { event_id, submission_id, .. } = event else { panic!() };
        for id in [None, Some("old".into())] {
            gate.check(&ServerEvent::InputAccepted { client_event_id: id, submission_id: None });
            assert!(!gate.check(&commands));
        }
        gate.check(&ServerEvent::InputAccepted { client_event_id: Some(event_id), submission_id });
        assert!(gate.check(&commands));
    }
}
