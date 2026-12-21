//! Brain adapters and capability-driven routing: LiveBrain hears and speaks through Gemini Live; TextBrain answers from cloud, local or CLI text with local TTS.

use super::{BrainKind, BrainSettings, Provider};

/// What a brain adapter can do at the conversation boundary.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Capabilities {
    pub hears_audio: bool,
    pub speaks: bool,
    pub streams: bool,
}

pub trait Brain {
    fn capabilities(&self) -> Capabilities;
}

/// Gemini Live hears raw audio, streams both ways and answers in Gemini's own voice.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LiveBrain;

impl Brain for LiveBrain {
    fn capabilities(&self) -> Capabilities {
        Capabilities { hears_audio: true, speaks: true, streams: true }
    }
}

/// Cloud, local and CLI brains answer with text; voice is transcribed locally and spoken by local TTS.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TextBrain {
    kind: BrainKind,
}

impl TextBrain {
    pub fn kind(self) -> BrainKind {
        self.kind
    }
}

impl Brain for TextBrain {
    fn capabilities(&self) -> Capabilities {
        Capabilities { hears_audio: false, speaks: false, streams: false }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Adapter {
    Live(LiveBrain),
    Text(TextBrain),
}

/// Pure: the streaming live path is chosen only when a brain both hears audio and streams.
pub fn uses_live_path(capabilities: Capabilities) -> bool {
    capabilities.streams && capabilities.hears_audio
}

impl Adapter {
    pub fn capabilities(self) -> Capabilities {
        match self {
            Adapter::Live(brain) => brain.capabilities(),
            Adapter::Text(brain) => brain.capabilities(),
        }
    }

    pub fn live_path(self) -> bool {
        uses_live_path(self.capabilities())
    }

    /// A brain without its own voice is spoken by companion_ask's local TTS.
    pub fn uses_local_tts(self) -> bool {
        !self.capabilities().speaks
    }
}

pub fn for_kind(kind: BrainKind) -> Adapter {
    match kind {
        BrainKind::GeminiLive => Adapter::Live(LiveBrain),
        kind => Adapter::Text(TextBrain { kind }),
    }
}

pub fn select(settings: &BrainSettings) -> Adapter {
    for_kind(settings.brain_kind)
}

/// The transcript companion_ask may hand to the local fast lane before the model; Live voice turns were already streamed and handled by its early lane.
pub fn local_fast_lane_transcript<'a>(adapter: Adapter, source: &str, streamed: bool, text: Option<&'a str>) -> Option<&'a str> {
    if !matches!(source, "text" | "voice") || (adapter.live_path() && streamed) {
        return None;
    }
    text
}

/// A configured text brain that can answer when Gemini Live cannot.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BackupChoice {
    pub kind: BrainKind,
    pub name: String,
    pub notice: String,
}

/// Pure: whether Gemini Live has both a key and a model to connect with.
pub fn live_ready(settings: &BrainSettings, has_key: bool) -> bool {
    settings.brain_kind == BrainKind::GeminiLive && has_key && !settings.live_model.trim().is_empty()
}

fn text_configured(settings: &BrainSettings, kind: BrainKind) -> bool {
    match kind {
        BrainKind::Local | BrainKind::Cloud => {
            settings.provider == Provider::Compatible && !settings.base_url.trim().is_empty() && !settings.model.trim().is_empty()
        }
        BrainKind::Cli => settings.provider != Provider::Compatible && settings.connected.contains(&settings.provider),
        BrainKind::GeminiLive => false,
    }
}

fn backup_name(settings: &BrainSettings, kind: BrainKind) -> Option<&'static str> {
    match kind {
        BrainKind::Local => Some("On this PC"),
        BrainKind::Cloud => Some("Online"),
        BrainKind::Cli => match settings.provider {
            Provider::Codex => Some("Codex"),
            Provider::Claude => Some("Claude"),
            Provider::Antigravity => Some("Antigravity"),
            Provider::GeminiCli => Some("Gemini CLI"),
            Provider::Grok => Some("Grok"),
            Provider::Compatible => None,
        },
        BrainKind::GeminiLive => None,
    }
}

/// Pure: while Gemini Live is down, the backup brain answers only explicit requests
/// (push-to-talk, typed chat, or the local wake word), never free always-listening audio.
pub fn backup_request_allowed(style: crate::listen::ListenStyle, source: &str, hands_free: bool) -> bool {
    if source != "voice" || !hands_free {
        return true;
    }
    !matches!(style, crate::listen::ListenStyle::Always)
}

/// The configured text brain that takes over when Gemini Live is selected, whether or not Live is currently connected.
pub fn configured_backup(settings: &BrainSettings) -> Option<BackupChoice> {
    if settings.brain_kind != BrainKind::GeminiLive {
        return None;
    }
    let kind = match settings.backup_brain.as_deref().map(str::trim) {
        Some("local") => BrainKind::Local,
        Some("cloud") => BrainKind::Cloud,
        Some("cli") => BrainKind::Cli,
        _ => return None,
    };
    if !text_configured(settings, kind) {
        return None;
    }
    let name = backup_name(settings, kind)?;
    Some(BackupChoice { kind, name: name.to_string(), notice: format!("Gemini Live isn't connected; answering with {name}.") })
}

/// When Gemini Live is not usable or connected, the configured text brain that answers instead.
pub fn backup_on_live_down(settings: &BrainSettings, ready: bool) -> Option<BackupChoice> {
    if ready {
        return None;
    }
    configured_backup(settings)
}

/// Remembers whether the backup notice was already spoken in the current disconnect period.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct DisconnectNotice {
    announced: bool,
}

impl DisconnectNotice {
    pub const fn new() -> Self {
        Self { announced: false }
    }

    /// Returns the notice once per disconnect period.
    pub fn take<'a>(&mut self, choice: &'a BackupChoice) -> Option<&'a str> {
        if self.announced {
            return None;
        }
        self.announced = true;
        Some(choice.notice.as_str())
    }

    /// A successful Live reply starts a new period, so the next outage announces once again.
    pub fn live_worked(&mut self) {
        self.announced = false;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn settings(kind: BrainKind) -> BrainSettings {
        BrainSettings { brain_kind: kind, ..Default::default() }
    }

    #[test]
    fn companion_routes_by_capability() {
        assert!(uses_live_path(Capabilities { hears_audio: true, speaks: true, streams: true }));
        assert!(!uses_live_path(Capabilities { hears_audio: true, speaks: true, streams: false }));
        assert!(!uses_live_path(Capabilities { hears_audio: false, speaks: true, streams: true }));
        let live = select(&settings(BrainKind::GeminiLive));
        assert_eq!(live, Adapter::Live(LiveBrain));
        assert!(live.live_path());
        assert_eq!(live.capabilities(), Capabilities { hears_audio: true, speaks: true, streams: true });
        for kind in [BrainKind::Cloud, BrainKind::Local, BrainKind::Cli] {
            let adapter = select(&settings(kind));
            assert_eq!(adapter.capabilities(), Capabilities { hears_audio: false, speaks: false, streams: false });
            assert!(!adapter.live_path());
            assert_eq!(adapter, Adapter::Text(TextBrain { kind }));
        }
        assert_eq!(TextBrain { kind: BrainKind::Local }.kind(), BrainKind::Local);
    }

    #[test]
    fn fast_lane_runs_on_local_transcript() {
        for kind in [BrainKind::Cloud, BrainKind::Local, BrainKind::Cli] {
            let adapter = select(&settings(kind));
            assert_eq!(local_fast_lane_transcript(adapter, "voice", false, Some("click Save")), Some("click Save"));
            assert_eq!(local_fast_lane_transcript(adapter, "text", false, Some("click Save")), Some("click Save"));
            assert_eq!(local_fast_lane_transcript(adapter, "voice", false, None), None);
        }
        assert_eq!(local_fast_lane_transcript(select(&settings(BrainKind::Cloud)), "other", false, Some("x")), None);
    }

    #[test]
    fn fast_lane_runs_on_live_transcript() {
        let live = select(&settings(BrainKind::GeminiLive));
        assert_eq!(local_fast_lane_transcript(live, "voice", true, None), None, "streamed Live voice stays with the early lane");
        assert_eq!(local_fast_lane_transcript(live, "text", false, Some("click Save")), Some("click Save"));
    }

    #[test]
    fn text_brain_speaks_with_local_tts() {
        for kind in [BrainKind::Cloud, BrainKind::Local, BrainKind::Cli] {
            let adapter = select(&settings(kind));
            assert!(adapter.uses_local_tts());
            assert!(!adapter.capabilities().speaks);
        }
        let live = select(&settings(BrainKind::GeminiLive));
        assert!(!live.uses_local_tts());
        assert!(live.capabilities().speaks, "Live speaks with Gemini's own voice");
    }

    #[test]
    fn live_down_uses_backup_brain() {
        let local = BrainSettings {
            brain_kind: BrainKind::GeminiLive,
            provider: Provider::Compatible,
            base_url: "http://127.0.0.1:1234/v1".into(),
            model: "qwen".into(),
            backup_brain: Some("local".into()),
            live_model: "gemini-4-live".into(),
            ..Default::default()
        };
        assert!(live_ready(&local, true));
        assert!(backup_on_live_down(&local, true).is_none());
        let choice = backup_on_live_down(&local, false).expect("configured local backup");
        assert_eq!((choice.kind, choice.name.as_str()), (BrainKind::Local, "On this PC"));
        assert_eq!(choice.notice, "Gemini Live isn't connected; answering with On this PC.");
        assert!(!live_ready(&local, false));
        assert!(!live_ready(&BrainSettings { live_model: String::new(), ..local.clone() }, true));

        let mut notice = DisconnectNotice::new();
        assert_eq!(notice.take(&choice), Some("Gemini Live isn't connected; answering with On this PC."));
        assert_eq!(notice.take(&choice), None);
        notice.live_worked();
        assert_eq!(notice.take(&choice), Some("Gemini Live isn't connected; answering with On this PC."));

        let cloud = BrainSettings {
            brain_kind: BrainKind::GeminiLive,
            provider: Provider::Compatible,
            base_url: "https://api.openai.com/v1".into(),
            model: "gpt-4o".into(),
            backup_brain: Some("cloud".into()),
            ..Default::default()
        };
        assert_eq!(configured_backup(&cloud).unwrap().name, "Online");
        let missing = BrainSettings { base_url: String::new(), model: String::new(), ..cloud.clone() };
        assert!(configured_backup(&missing).is_none(), "an unconfigured text brain cannot back up Live");

        let cli = BrainSettings {
            brain_kind: BrainKind::GeminiLive,
            provider: Provider::Codex,
            connected: vec![Provider::Codex],
            backup_brain: Some("cli".into()),
            ..Default::default()
        };
        assert_eq!(configured_backup(&cli).unwrap().name, "Codex");
        assert_eq!(configured_backup(&BrainSettings { provider: Provider::Claude, connected: vec![Provider::Claude], ..cli.clone() }).unwrap().name, "Claude");
        assert_eq!(configured_backup(&BrainSettings { provider: Provider::Antigravity, connected: vec![Provider::Antigravity], ..cli.clone() }).unwrap().name, "Antigravity");
        assert_eq!(configured_backup(&BrainSettings { provider: Provider::GeminiCli, connected: vec![Provider::GeminiCli], ..cli.clone() }).unwrap().name, "Gemini CLI");
        assert_eq!(configured_backup(&BrainSettings { provider: Provider::Grok, connected: vec![Provider::Grok], ..cli.clone() }).unwrap().name, "Grok");
        assert!(configured_backup(&BrainSettings { connected: Vec::new(), ..cli }).is_none());
        assert!(configured_backup(&settings(BrainKind::Cloud)).is_none());
        assert!(configured_backup(&BrainSettings { backup_brain: Some("none".into()), ..cloud }).is_none());
    }

    #[test]
    fn backup_rejects_free_always_listening_audio_when_live_is_down() {
        use crate::listen::ListenStyle;
        assert!(!backup_request_allowed(ListenStyle::Always, "voice", true));
        assert!(backup_request_allowed(ListenStyle::Wake, "voice", true));
        assert!(backup_request_allowed(ListenStyle::Always, "voice", false));
        assert!(backup_request_allowed(ListenStyle::Always, "text", false));
        assert!(backup_request_allowed(ListenStyle::Hold, "voice", false));
    }
}
