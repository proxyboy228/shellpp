//! GPUI initializes DirectX before the launch callback. Its platform
//! constructor and graphics startup can panic instead of returning an error.
//! Keep their diagnostics out of stderr, the log and the native error dialog.
#![cfg_attr(windows, allow(unsafe_code))]

use std::cell::Cell;
use std::panic::{self, AssertUnwindSafe};
use std::process::ExitCode;
use std::rc::Rc;
use std::sync::Arc;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Failure {
    Platform,
    DirectX,
    Window,
}

impl Failure {
    fn classify(self, context: &str) -> Self {
        if context.starts_with("failed to initialize DirectX:")
            || context.starts_with("Creating DirectX ")
        {
            Self::DirectX
        } else {
            self
        }
    }

    fn code(self) -> &'static str {
        match self {
            Self::Platform => "startup.platform",
            Self::DirectX => "startup.directx",
            Self::Window => "startup.window",
        }
    }

    fn message(self, russian: bool) -> String {
        let text = match (self, russian) {
            (Self::DirectX, true) => {
                "Не удалось запустить DirectX. Обновите драйвер видеокарты и перезапустите Shell++."
            }
            (Self::DirectX, false) => {
                "Shell++ could not start DirectX. Update your graphics driver and restart the app."
            }
            (Self::Platform, true) => {
                "Не удалось запустить графический интерфейс Shell++. Повторите запуск в сеансе с рабочим столом."
            }
            (Self::Platform, false) => {
                "Shell++ could not start the graphical interface. Try again in a desktop session."
            }
            (Self::Window, true) => {
                "Не удалось открыть главное окно Shell++. Проверьте доступность рабочего стола и повторите запуск."
            }
            (Self::Window, false) => {
                "Shell++ could not open the main window. Check that the desktop is available and try again."
            }
        };
        format!("{text}\n\n{}", self.code())
    }

    fn report(self) {
        tracing::error!(code = self.code(), "desktop startup failed");
        if cfg!(feature = "dev-tools") || crate::dirs::is_test_run() {
            return;
        }
        let russian = sys_locale::get_locale()
            .is_some_and(|locale| locale.split(['-', '_']).next() == Some("ru"));
        let message = self.message(russian);
        #[cfg(windows)]
        show_message(&message);
        #[cfg(not(windows))]
        {
            use std::io::Write as _;
            let _ = writeln!(std::io::stderr(), "{message}");
        }
    }
}

#[cfg(windows)]
fn show_message(message: &str) {
    use windows_sys::Win32::UI::WindowsAndMessaging::{MB_ICONERROR, MB_OK, MessageBoxW};
    let text: Vec<_> = message.encode_utf16().chain([0]).collect();
    // SAFETY: Both strings are NUL-terminated UTF-16 and remain valid until
    // the synchronous call returns. No owner window or ownership transfer.
    unsafe {
        MessageBoxW(
            std::ptr::null_mut(),
            text.as_ptr(),
            windows_sys::w!("Shell++"),
            MB_OK | MB_ICONERROR,
        );
    }
}

type Hook = Arc<dyn Fn(&panic::PanicHookInfo<'_>) + Send + Sync>;

#[derive(Clone)]
pub(crate) struct Startup {
    phase: Rc<Cell<Option<Failure>>>,
    previous: Option<Hook>,
}

impl Startup {
    pub(crate) fn opening_window(&self) {
        self.phase.set(Some(Failure::Window));
    }

    pub(crate) fn ready(&self) {
        self.phase.set(None);
        self.restore_hook();
    }

    pub(crate) fn window_failed(&self, error: &dyn std::error::Error) {
        let mut cause = Some(error);
        let mut failure = Failure::Window;
        while let Some(error) = cause {
            failure = failure.classify(&error.to_string());
            cause = error.source();
        }
        failure.report();
    }

    fn restore_hook(&self) {
        if let Some(previous) = self.previous.clone() {
            panic::set_hook(Box::new(move |info| previous(info)));
        }
    }
}

pub(crate) fn run(launch: impl FnOnce(Startup)) -> ExitCode {
    // catch_unwind alone would still print GPUI's raw panic payload. Keep
    // normal panic handling on worker threads and after the first window.
    let previous = (!cfg!(feature = "dev-tools") && !crate::dirs::is_test_run()).then(|| {
        let previous: Hook = panic::take_hook().into();
        let other = previous.clone();
        let owner = std::thread::current().id();
        panic::set_hook(Box::new(move |info| {
            if std::thread::current().id() != owner {
                other(info);
            }
        }));
        previous
    });
    let startup = Startup {
        phase: Rc::new(Cell::new(Some(Failure::Platform))),
        previous,
    };
    let result = panic::catch_unwind(AssertUnwindSafe(|| launch(startup.clone())));
    if let Some(phase) = startup.phase.get() {
        startup.restore_hook();
        if let Err(payload) = result {
            let text = payload
                .downcast_ref::<String>()
                .map(String::as_str)
                .or_else(|| payload.downcast_ref::<&str>().copied())
                .unwrap_or_default();
            phase.classify(text).report();
        } else if phase == Failure::Platform {
            // A platform may return without invoking the launch callback.
            phase.report();
        }
        return ExitCode::FAILURE;
    }
    if let Err(payload) = result {
        panic::resume_unwind(payload);
    }
    ExitCode::SUCCESS
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn diagnostics_only_use_fixed_messages_and_codes() {
        for (phase, raw, expected) in [
            (
                Failure::Platform,
                "failed to initialize DirectX: private",
                Failure::DirectX,
            ),
            (
                Failure::Window,
                "Creating DirectX renderer private",
                Failure::DirectX,
            ),
            (
                Failure::Platform,
                "failed to initialize Windows platform: private",
                Failure::Platform,
            ),
            (Failure::Window, "private", Failure::Window),
        ] {
            let failure = phase.classify(raw);
            assert_eq!(failure, expected);
            for russian in [true, false] {
                let message = failure.message(russian);
                assert!(message.contains(expected.code()));
                assert!(!message.contains("private"));
            }
        }
    }

    #[test]
    fn startup_failure_is_fatal_but_later_panics_propagate() {
        assert_eq!(
            run(|_| panic!("failed to initialize DirectX: test")),
            ExitCode::FAILURE
        );
        assert_eq!(
            run(|startup| {
                startup.opening_window();
                startup.window_failed(&std::io::Error::other("window failure"));
            }),
            ExitCode::FAILURE
        );
        assert_eq!(run(|startup| startup.ready()), ExitCode::SUCCESS);
        assert!(
            panic::catch_unwind(|| run(|startup| {
                startup.ready();
                panic!("after launch");
            }))
            .is_err()
        );
    }

    #[cfg(windows)]
    #[test]
    fn native_message_box_with_an_operator() {
        if std::env::var_os("SHELLPP_TEST_MESSAGEBOX").is_some_and(|v| v == "1") {
            show_message(&Failure::DirectX.message(false));
        }
    }
}
