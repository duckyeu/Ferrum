//! Ferrum's only code in a renderer. It says which process shows a page, because CEF
//! does not tell. It neither touches a page nor accepts anything from it.
use crate::events::Notice;
use cef::*;

const NAME: &str = "process";

wrap_app! {
    pub struct Child;
    impl App {
        fn render_process_handler(&self) -> Option<RenderProcessHandler> {
            Some(Renderer::new())
        }
    }
}

wrap_render_process_handler! {
    struct Renderer;
    impl RenderProcessHandler {
        fn load_handler(&self) -> Option<LoadHandler> { Some(Loads::new()) }
    }
}

wrap_load_handler! {
    struct Loads;
    impl LoadHandler {
        fn on_load_start(&self, _browser: Option<&mut Browser>, frame: Option<&mut Frame>, _transition: TransitionType) {
            if let Some(frame) = frame
                && let Some(mut message) = process_message_create(Some(&CefString::from(NAME)))
                && let Some(list) = message.argument_list() {
                list.set_int(0, std::process::id() as i32);
                frame.send_process_message(ProcessId::BROWSER, Some(&mut message));
            }
        }
    }
}

/// A renderer can lie. The number is only ever compared with the browser's own children.
pub fn read(frame: Option<&mut Frame>, message: Option<&mut ProcessMessage>) -> Option<Notice> {
    let message = message.filter(|m| CefString::from(&m.name()).to_string() == NAME)?;
    let id = message.argument_list()?.int(0) as u32;
    let main = frame.is_some_and(|f| f.is_main() != 0);
    Some(Notice::Process { id, main })
}
