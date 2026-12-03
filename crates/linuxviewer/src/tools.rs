//! Per-session tools: chat, opt-in clipboard sharing and file transfer.
//! Nothing is persisted. Existing clipboard contents are not sent when
//! sharing starts. Received files are saved only after the person accepts.

use std::cell::{Cell, RefCell};
use std::future::Future;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::rc::Rc;
use std::time::Duration;

use gtk::prelude::*;
use gtk::{gdk, glib};

use crate::i18n::{tr, trf};
use ultraviewer_protocol::file_transfer::{self, Engine, Event, Message};

pub type LocalFuture<T> = Pin<Box<dyn Future<Output = T>>>;
pub type TextSender = Rc<dyn Fn(String) -> LocalFuture<Result<(), String>>>;
pub type FlagSender = Rc<dyn Fn(bool) -> LocalFuture<Result<(), String>>>;
/// Queues file messages in order; false once the session is gone.
pub type FileSender = Rc<dyn Fn(Vec<Message>) -> bool>;

#[derive(Clone)]
pub struct ToolsBackend {
    pub send_chat: TextSender,
    pub send_clipboard: TextSender,
    pub set_sharing: FlagSender,
    pub send_typing: FlagSender,
    /// None where file transfer is not available (sharing this computer).
    pub send_files: Option<FileSender>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TransferState {
    /// Incoming, waiting for Save or Decline here.
    Offered,
    /// Outgoing, waiting for the other computer to accept.
    Waiting,
    Transferring,
    Completed,
    Canceled,
    Failed(String),
}

/// One file sent or received in this session.
#[derive(Debug, Clone)]
pub struct FileTransferItem {
    pub id: String,
    pub name: String,
    pub size: u64,
    pub outgoing: bool,
    pub bytes: u64,
    pub state: TransferState,
    /// Where an incoming file is written, once accepted.
    pub location: Option<PathBuf>,
}

impl FileTransferItem {
    pub fn is_finished(&self) -> bool {
        matches!(self.state, TransferState::Completed | TransferState::Canceled | TransferState::Failed(_))
    }

    pub fn fraction(&self) -> f64 {
        if self.size > 0 {
            (self.bytes as f64 / self.size as f64).min(1.0)
        } else if self.state == TransferState::Completed {
            1.0
        } else {
            0.0
        }
    }
}

#[derive(Debug, Clone)]
pub struct ChatMessage {
    pub text: String,
    pub outgoing: bool,
    pub time: glib::DateTime,
}

#[derive(Debug, Clone)]
pub struct ClipboardEntry {
    pub text: String,
    pub outgoing: bool,
}

#[derive(Default)]
struct State {
    active: bool,
    generation: u64,
    clipboard_generation: u64,
    backend: Option<ToolsBackend>,
    messages: Vec<ChatMessage>,
    sending: bool,
    peer_typing: bool,
    peer_typing_timer: Option<glib::SourceId>,
    typing_timer: Option<glib::SourceId>,
    /// Bumped on every draft change; a delayed "stopped typing" is sent only
    /// if no newer change happened, so the indicator does not flicker.
    typing_revision: u64,
    clipboard_enabled: bool,
    updating_clipboard: bool,
    clipboard_status: String,
    history: Vec<ClipboardEntry>,
    notice: Option<String>,
    notice_timer: Option<glib::SourceId>,
    error: Option<String>,
    latest_clipboard_text: Option<String>,
    clipboard_handler: Option<(gdk::Clipboard, glib::SignalHandlerId)>,
    unread: usize,
    transfers: Vec<FileTransferItem>,
}

/// Observable tools state; listeners refresh their widgets on change.
pub struct SessionTools {
    state: RefCell<State>,
    listeners: RefCell<Vec<Rc<dyn Fn()>>>,
    pub share_by_default: Rc<dyn Fn() -> bool>,
    /// Whether this session is the one on screen. Text copied on this
    /// computer goes only to that session, not to every open customer.
    foreground: Cell<bool>,
    /// Open files of this session's transfers; reset (partial downloads
    /// removed) when the session ends.
    files: RefCell<Engine>,
}

impl SessionTools {
    pub fn new(share_by_default: Rc<dyn Fn() -> bool>) -> Rc<Self> {
        let tools = Rc::new(Self { state: RefCell::default(), listeners: RefCell::default(), share_by_default, foreground: Cell::new(true), files: RefCell::new(Engine::default()) });
        tools.state.borrow_mut().clipboard_status = tr("Clipboard sharing is off.");
        tools
    }

    pub fn connect_changed(&self, listener: impl Fn() + 'static) {
        self.listeners.borrow_mut().push(Rc::new(listener));
    }

    fn changed(&self) {
        let listeners: Vec<Rc<dyn Fn()>> = self.listeners.borrow().clone();
        for listener in listeners {
            listener();
        }
    }

    pub fn set_foreground(&self, foreground: bool) {
        self.foreground.set(foreground);
    }

    pub fn is_foreground(&self) -> bool {
        self.foreground.get()
    }

    pub fn is_active(&self) -> bool {
        self.state.borrow().active
    }
    pub fn messages(&self) -> Vec<ChatMessage> {
        self.state.borrow().messages.clone()
    }
    pub fn is_sending(&self) -> bool {
        self.state.borrow().sending
    }
    pub fn peer_is_typing(&self) -> bool {
        self.state.borrow().peer_typing
    }
    pub fn clipboard_enabled(&self) -> bool {
        self.state.borrow().clipboard_enabled
    }
    pub fn updating_clipboard(&self) -> bool {
        self.state.borrow().updating_clipboard
    }
    pub fn clipboard_status(&self) -> String {
        self.state.borrow().clipboard_status.clone()
    }
    pub fn clipboard_history(&self) -> Vec<ClipboardEntry> {
        self.state.borrow().history.clone()
    }
    pub fn notice(&self) -> Option<String> {
        self.state.borrow().notice.clone()
    }
    pub fn error(&self) -> Option<String> {
        self.state.borrow().error.clone()
    }
    pub fn unread(&self) -> usize {
        self.state.borrow().unread
    }
    pub fn mark_read(&self) {
        if std::mem::take(&mut self.state.borrow_mut().unread) > 0 {
            self.changed();
        }
    }

    pub fn activate(self: &Rc<Self>, backend: ToolsBackend) {
        self.deactivate();
        {
            let mut state = self.state.borrow_mut();
            state.backend = Some(backend);
            state.messages.clear();
            state.error = None;
            state.unread = 0;
            state.active = true;
        }
        self.changed();
        if (self.share_by_default)() {
            self.set_clipboard_enabled(true);
        }
    }

    pub fn deactivate(&self) {
        {
            let mut state = self.state.borrow_mut();
            state.generation += 1;
            state.clipboard_generation += 1;
            for timer in [state.typing_timer.take(), state.peer_typing_timer.take(), state.notice_timer.take()].into_iter().flatten() {
                timer.remove();
            }
            if let Some((clipboard, handler)) = state.clipboard_handler.take() {
                clipboard.disconnect(handler);
            }
            state.backend = None;
            state.active = false;
            state.sending = false;
            state.peer_typing = false;
            state.clipboard_enabled = false;
            state.updating_clipboard = false;
            state.latest_clipboard_text = None;
            state.clipboard_status = tr("Clipboard sharing is off.");
            state.history.clear();
            state.notice = None;
            for item in state.transfers.iter_mut().filter(|t| !t.is_finished()) {
                item.state = TransferState::Canceled;
            }
        }
        self.files.borrow_mut().reset();
        self.changed();
    }

    pub fn send_chat(self: &Rc<Self>, text: String) {
        let (backend, generation) = {
            let state = self.state.borrow();
            match (&state.backend, state.active, state.sending) {
                (Some(backend), true, false) => (backend.clone(), state.generation),
                _ => return,
            }
        };
        if text.trim().is_empty() {
            return;
        }
        if text.encode_utf16().count() > 16_384 {
            self.state.borrow_mut().error = Some(tr("Keep chat messages under 16,384 characters."));
            self.changed();
            return;
        }
        {
            let mut state = self.state.borrow_mut();
            state.sending = true;
            state.error = None;
        }
        self.changed();
        let tools = self.clone();
        glib::spawn_future_local(async move {
            let result = (backend.send_chat)(text.clone()).await;
            let current = {
                let state = tools.state.borrow();
                state.generation == generation && state.active
            };
            if !current {
                return;
            }
            {
                let mut state = tools.state.borrow_mut();
                state.sending = false;
                match result {
                    Ok(()) => append(&mut state.messages, text, true),
                    Err(_) => state.error = Some(tr("The chat message could not be sent.")),
                }
            }
            tools.changed();
        });
    }

    // ---------------------------------------------------------- file transfer

    pub fn file_transfer_available(&self) -> bool {
        let state = self.state.borrow();
        state.active && state.backend.as_ref().is_some_and(|b| b.send_files.is_some())
    }

    pub fn transfers(&self) -> Vec<FileTransferItem> {
        self.state.borrow().transfers.clone()
    }

    /// Offers a file on this computer to the remote one.
    pub fn send_file(&self, path: &Path) {
        if !self.file_transfer_available() {
            return;
        }
        let result = self.files.borrow_mut().offer_file(path);
        match result {
            Ok((offer, update)) => {
                self.state.borrow_mut().transfers.push(FileTransferItem {
                    id: offer.transfer_id.clone(),
                    name: offer.file_name.clone(),
                    size: offer.size,
                    outgoing: true,
                    bytes: 0,
                    state: TransferState::Waiting,
                    location: None,
                });
                self.apply_file_update(update);
            }
            Err(error) => {
                self.state.borrow_mut().error = Some(trf("The file could not be sent: {}", &[&tr(&error.to_string())]));
                self.changed();
            }
        }
    }

    /// Saves an offered file into `folder` under a name that is not taken yet.
    pub fn accept_file(&self, id: &str, folder: &Path) {
        let name = self.state.borrow().transfers.iter()
            .find(|t| t.id == id && t.state == TransferState::Offered)
            .map(|t| t.name.clone());
        let Some(name) = name else { return };
        let destination = file_transfer::unique_destination(folder, &name);
        let result = self.files.borrow_mut().accept(id, &destination);
        match result {
            Ok(update) => {
                if let Some(item) = self.state.borrow_mut().transfers.iter_mut().find(|t| t.id == id) {
                    item.location = Some(destination);
                    item.state = TransferState::Transferring;
                }
                self.apply_file_update(update);
            }
            Err(error) => {
                let update = self.files.borrow_mut().fail(id, &error.to_string());
                self.apply_file_update(update);
            }
        }
    }

    /// Declines an offer or stops a transfer in either direction.
    pub fn cancel_file(&self, id: &str) {
        let update = self.files.borrow_mut().cancel(id);
        self.apply_file_update(update);
    }

    pub fn receive_file_message(&self, message: Message) {
        if !self.is_active() {
            return;
        }
        let update = self.files.borrow_mut().consume(message);
        self.apply_file_update(update);
    }

    /// Sends the update's replies (in order, before any later message) and
    /// records its events for the UI.
    fn apply_file_update(&self, update: file_transfer::Update) {
        if !update.messages.is_empty() {
            let sender = self.state.borrow().backend.as_ref().and_then(|b| b.send_files.clone());
            let sent = sender.is_some_and(|send| send(update.messages));
            if !sent {
                self.files.borrow_mut().reset();
            }
        }
        {
            let mut state = self.state.borrow_mut();
            for event in update.events {
                match event {
                    Event::Offer(offer) => {
                        state.unread += 1;
                        state.transfers.push(FileTransferItem {
                            id: offer.transfer_id,
                            name: offer.file_name,
                            size: offer.size,
                            outgoing: false,
                            bytes: 0,
                            state: TransferState::Offered,
                            location: None,
                        });
                    }
                    Event::Progress(id, bytes) => {
                        if let Some(item) = state.transfers.iter_mut().find(|t| t.id == id) {
                            item.bytes = bytes;
                            item.state = TransferState::Transferring;
                        }
                    }
                    Event::Completed(id) => {
                        if let Some(item) = state.transfers.iter_mut().find(|t| t.id == id) {
                            item.bytes = item.size;
                            item.state = TransferState::Completed;
                        }
                    }
                    Event::Canceled(id) => {
                        if let Some(item) = state.transfers.iter_mut().find(|t| t.id == id) {
                            item.state = TransferState::Canceled;
                        }
                    }
                    Event::Failed(id, reason) => {
                        if let Some(item) = state.transfers.iter_mut().find(|t| t.id == id) {
                            item.state = TransferState::Failed(tr(&reason));
                        }
                    }
                }
            }
            // Keep the list short: drop the oldest finished entries.
            while state.transfers.len() > 50 {
                match state.transfers.iter().position(FileTransferItem::is_finished) {
                    Some(index) => {
                        state.transfers.remove(index);
                    }
                    None => break,
                }
            }
        }
        self.changed();
    }

    pub fn receive_chat(self: &Rc<Self>, text: String) {
        if !self.is_active() || text.encode_utf16().count() > 16_384 {
            return;
        }
        self.receive_typing(false);
        {
            let mut state = self.state.borrow_mut();
            append(&mut state.messages, text, false);
            state.unread += 1;
        }
        self.changed();
    }

    pub fn receive_typing(self: &Rc<Self>, typing: bool) {
        let generation = {
            let mut state = self.state.borrow_mut();
            if !state.active {
                return;
            }
            if let Some(timer) = state.peer_typing_timer.take() {
                timer.remove();
            }
            state.peer_typing = typing;
            state.generation
        };
        if typing {
            let tools = Rc::downgrade(self);
            let timer = glib::timeout_add_local_once(Duration::from_secs(4), move || {
                if let Some(tools) = tools.upgrade() {
                    let mut state = tools.state.borrow_mut();
                    state.peer_typing_timer = None;
                    if state.generation == generation {
                        state.peer_typing = false;
                    }
                    drop(state);
                    tools.changed();
                }
            });
            self.state.borrow_mut().peer_typing_timer = Some(timer);
        }
        self.changed();
    }

    /// Debounced typing indicator for the local draft.
    pub fn draft_changed(self: &Rc<Self>, draft_empty: bool) {
        let (backend, generation, revision) = {
            let mut state = self.state.borrow_mut();
            if let Some(timer) = state.typing_timer.take() {
                timer.remove();
            }
            state.typing_revision += 1;
            match (&state.backend, state.active) {
                (Some(backend), true) => (backend.clone(), state.generation, state.typing_revision),
                _ => return,
            }
        };
        let typing = !draft_empty;
        let tools = Rc::downgrade(self);
        let timer = glib::timeout_add_local_once(Duration::from_millis(250), move || {
            let Some(tools) = tools.upgrade() else { return };
            tools.state.borrow_mut().typing_timer = None;
            if tools.state.borrow().generation != generation {
                return;
            }
            let send = backend.send_typing.clone();
            glib::spawn_future_local(async move {
                let _ = send(typing).await;
                if typing {
                    glib::timeout_future(Duration::from_secs(2)).await;
                    let current = {
                        let state = tools.state.borrow();
                        state.generation == generation && state.typing_revision == revision
                    };
                    if current {
                        let _ = send(false).await;
                    }
                }
            });
        });
        self.state.borrow_mut().typing_timer = Some(timer);
    }

    pub fn set_clipboard_enabled(self: &Rc<Self>, enabled: bool) {
        let (backend, generation, revision) = {
            let mut state = self.state.borrow_mut();
            let Some(backend) = state.backend.clone() else { return };
            if !state.active {
                return;
            }
            state.clipboard_generation += 1;
            if let Some((clipboard, handler)) = state.clipboard_handler.take() {
                clipboard.disconnect(handler);
            }
            state.clipboard_enabled = false;
            state.latest_clipboard_text = None;
            state.updating_clipboard = true;
            state.clipboard_status = if enabled { tr("Enabling clipboard sharing…") } else { tr("Clipboard sharing is off.") };
            (backend, state.generation, state.clipboard_generation)
        };
        self.changed();
        let tools = self.clone();
        glib::spawn_future_local(async move {
            let result = (backend.set_sharing)(enabled).await;
            let current = {
                let state = tools.state.borrow();
                state.generation == generation && state.clipboard_generation == revision && state.active
            };
            if !current {
                return;
            }
            match result {
                Ok(()) => {
                    {
                        let mut state = tools.state.borrow_mut();
                        state.clipboard_enabled = enabled;
                        state.updating_clipboard = false;
                        if enabled {
                            state.clipboard_status = tr("Newly copied text is shared in both directions.");
                        }
                    }
                    if enabled {
                        tools.watch_clipboard(generation, revision);
                    }
                }
                Err(_) => {
                    let mut state = tools.state.borrow_mut();
                    state.updating_clipboard = false;
                    state.clipboard_enabled = false;
                    state.clipboard_status = tr("Clipboard sharing is off.");
                    state.error = Some(tr("Clipboard sharing could not be enabled."));
                }
            }
            tools.changed();
        });
    }

    fn watch_clipboard(self: &Rc<Self>, generation: u64, revision: u64) {
        let Some(display) = gdk::Display::default() else { return };
        let clipboard = display.clipboard();
        let tools = Rc::downgrade(self);
        let handler = clipboard.connect_changed(move |clipboard| {
            let Some(tools) = tools.upgrade() else { return };
            // Our own writes are local; only newly copied text is shared.
            if clipboard.is_local() || !tools.is_foreground() {
                return;
            }
            let current = {
                let state = tools.state.borrow();
                state.generation == generation && state.clipboard_generation == revision && state.clipboard_enabled
            };
            if !current {
                return;
            }
            let tools = tools.clone();
            let clipboard = clipboard.clone();
            glib::spawn_future_local(async move {
                if let Ok(Some(text)) = clipboard.read_text_future().await {
                    tools.send_clipboard_text(text.to_string(), generation, revision).await;
                }
            });
        });
        self.state.borrow_mut().clipboard_handler = Some((clipboard, handler));
    }

    async fn send_clipboard_text(self: &Rc<Self>, text: String, generation: u64, revision: u64) {
        let backend = {
            let mut state = self.state.borrow_mut();
            if state.latest_clipboard_text.as_deref() == Some(text.as_str()) {
                return;
            }
            if text.encode_utf16().count() > 524_288 {
                state.error = Some(tr("Clipboard text exceeds the 1 MB sharing limit."));
                drop(state);
                self.changed();
                return;
            }
            state.latest_clipboard_text = Some(text.clone());
            match state.backend.clone() {
                Some(backend) => backend,
                None => return,
            }
        };
        // Windows apps (Notepad, cmd, many business apps) expect CRLF lines.
        let result = (backend.send_clipboard)(windows_line_endings(&text)).await;
        let current = {
            let state = self.state.borrow();
            state.generation == generation && state.clipboard_generation == revision
        };
        if !current {
            return;
        }
        match result {
            Ok(()) => self.record_clipboard(text, true),
            Err(_) => {
                self.state.borrow_mut().error = Some(tr("Clipboard text could not be sent."));
                self.changed();
            }
        }
    }

    pub fn receive_clipboard(self: &Rc<Self>, text: String) {
        // Text copied on Windows uses CRLF; a Linux terminal would show ^M.
        let text = unix_line_endings(&text);
        {
            let mut state = self.state.borrow_mut();
            if !state.active || !state.clipboard_enabled || text.encode_utf16().count() > 524_288 {
                return;
            }
            state.latest_clipboard_text = Some(text.clone());
        }
        if let Some(display) = gdk::Display::default() {
            display.clipboard().set_text(&text);
        }
        self.record_clipboard(text, false);
    }

    /// Puts an earlier shared item back on this computer's clipboard.
    pub fn copy_to_local(&self, entry: &ClipboardEntry) {
        self.state.borrow_mut().latest_clipboard_text = Some(entry.text.clone());
        if let Some(display) = gdk::Display::default() {
            display.clipboard().set_text(&entry.text);
        }
    }

    fn record_clipboard(self: &Rc<Self>, text: String, outgoing: bool) {
        {
            let mut state = self.state.borrow_mut();
            state.history.insert(0, ClipboardEntry { text, outgoing });
            state.history.truncate(20);
            state.notice = Some(if outgoing { tr("Sent to the other computer") } else { tr("Copied from the other computer") });
            if let Some(timer) = state.notice_timer.take() {
                timer.remove();
            }
        }
        let tools = Rc::downgrade(self);
        let timer = glib::timeout_add_local_once(Duration::from_secs(3), move || {
            if let Some(tools) = tools.upgrade() {
                {
                    let mut state = tools.state.borrow_mut();
                    state.notice_timer = None;
                    state.notice = None;
                }
                tools.changed();
            }
        });
        self.state.borrow_mut().notice_timer = Some(timer);
        self.changed();
    }
}

fn append(messages: &mut Vec<ChatMessage>, text: String, outgoing: bool) {
    let time = glib::DateTime::now_local().unwrap_or_else(|_| glib::DateTime::now_utc().expect("time"));
    messages.push(ChatMessage { text, outgoing, time });
    // Bound both transcript item count and text storage.
    while messages.len() > 200 || messages.iter().map(|m| m.text.len()).sum::<usize>() > 1_048_576 {
        messages.remove(0);
    }
}

/// LF and lone CR become CRLF; existing CRLF pairs stay as they are.
pub fn windows_line_endings(text: &str) -> String {
    unix_line_endings(text).replace('\n', "\r\n")
}

/// CRLF and lone CR become LF.
pub fn unix_line_endings(text: &str) -> String {
    text.replace("\r\n", "\n").replace('\r', "\n")
}

#[cfg(test)]
mod line_ending_tests {
    use super::*;

    #[test]
    fn line_endings_convert_both_ways() {
        assert_eq!(windows_line_endings("Xin chào\nthế giới"), "Xin chào\r\nthế giới");
        assert_eq!(windows_line_endings("a\r\nb\nc\rd"), "a\r\nb\r\nc\r\nd");
        assert_eq!(unix_line_endings("Xin chào\r\nthế giới\r\n"), "Xin chào\nthế giới\n");
        assert_eq!(unix_line_endings("no newline"), "no newline");
        let text = "dòng 1\ndòng 2";
        assert_eq!(unix_line_endings(&windows_line_endings(text)), text);
    }
}
