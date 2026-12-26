/// A structured event emitted by hypha library functions.
///
/// Callers decide how to handle these — print them (CLI), forward to a channel
/// (GUI/agent), or ignore them entirely (NoopSink).
#[derive(Debug, Clone)]
pub enum HyphaEvent {
    /// A multi-step operation made progress.
    Progress {
        current: u32,
        total: u32,
        message: String,
    },
    /// Byte-level download progress for speed/ETA display.
    DownloadProgress {
        downloaded_bytes: u64,
        total_bytes: Option<u64>,
    },
    /// A non-fatal informational message.
    Log { message: String },
    /// A non-fatal warning.
    Warn { message: String },
}

/// Receiver of events emitted during a hypha operation.
pub trait EventSink: Send + Sync {
    fn emit(&self, event: HyphaEvent);
}

/// Discards all events — use when the caller only cares about the return value.
pub struct NoopSink;

impl EventSink for NoopSink {
    fn emit(&self, _: HyphaEvent) {}
}

/// Emits events as afdata JSON to the process streams — used by library callers.
/// Progress and log events go to stderr.
pub struct AfDataSink;

struct AfDataSinkMessage {
    event: agent_first_data::Event,
    reply: std::sync::mpsc::SyncSender<()>,
}

fn afdata_sink_sender() -> &'static std::sync::mpsc::Sender<AfDataSinkMessage> {
    static SENDER: std::sync::OnceLock<std::sync::mpsc::Sender<AfDataSinkMessage>> =
        std::sync::OnceLock::new();
    SENDER.get_or_init(|| {
        let (sender, receiver) = std::sync::mpsc::channel::<AfDataSinkMessage>();
        std::thread::spawn(move || {
            let mut emitter = agent_first_data::cli::CliEmitter::from_output_to(
                agent_first_data::cli::OutputTo::Split,
                agent_first_data::OutputFormat::Json,
            )
            .with_redactor(crate::api::redactor());
            while let Ok(message) = receiver.recv() {
                let _ = emitter.emit(message.event);
                let _ = message.reply.send(());
            }
        });
        sender
    })
}

fn emit(event: agent_first_data::Event) {
    let (reply, result) = std::sync::mpsc::sync_channel(1);
    if afdata_sink_sender()
        .send(AfDataSinkMessage { event, reply })
        .is_ok()
    {
        let _ = result.recv();
    }
}

impl EventSink for AfDataSink {
    fn emit(&self, event: HyphaEvent) {
        match event {
            HyphaEvent::Progress {
                current,
                total,
                message,
            } => {
                emit(
                    agent_first_data::json_progress(serde_json::json!({
                        "current": current,
                        "total": total,
                        "message": agent_first_data::redact_urls_in_text(&message),
                    }))
                    .build(),
                );
            }
            HyphaEvent::DownloadProgress {
                downloaded_bytes,
                total_bytes,
            } => {
                emit(
                    agent_first_data::json_progress(serde_json::json!({
                        "event": "download_progress",
                        "downloaded_bytes": downloaded_bytes,
                        "total_bytes": total_bytes,
                    }))
                    .build(),
                );
            }
            HyphaEvent::Log { message } => {
                emit(
                    agent_first_data::json_log(serde_json::json!({
                        "level": "info",
                        "message": agent_first_data::redact_urls_in_text(&message),
                    }))
                    .build(),
                );
            }
            HyphaEvent::Warn { message } => {
                emit(
                    agent_first_data::json_log(serde_json::json!({
                        "level": "warn",
                        "event": "warn",
                        "message": agent_first_data::redact_urls_in_text(&message),
                    }))
                    .build(),
                );
            }
        }
    }
}
