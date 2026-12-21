//! A complete iced 0.15 application rendered by Bitras.
//!
//! The widget tree is plain iced (text, buttons, a progress bar and a text
//! input). The only Bitras-specific piece is the renderer parameter:
//! `BitrasRenderer` instead of iced's built-in renderer. `BitrasRenderer`
//! implements `compositor::Default`, so `iced::application(...).run()` picks
//! `BitrasCompositor` automatically and the usual backend selection applies.
//!
//! ```sh
//! cargo run -p bitras-iced --example iced_app
//! ```
//!
//! GPU backends are opt-in at build and run time:
//!
//! ```sh
//! cargo run -p bitras-iced --example iced_app --features opengl
//! BITRAS_BACKEND=opengl cargo run -p bitras-iced --example iced_app --features opengl
//! ```
//!
//! `-- --smoke` exits after ~1.5 s; CI uses it under xvfb to prove the
//! application boots and presents at least one frame.

use std::time::Duration;

use iced::widget::{button, column, container, progress_bar, row, text, text_input, Widget};
use iced::{Alignment, Length, Task, Theme};

use bitras_iced::BitrasRenderer;

fn main() -> iced::Result {
    let smoke = std::env::args().any(|arg| arg == "--smoke");
    if smoke {
        eprintln!("[bitras] iced_app: smoke mode, exiting after ~1.5 s");
    }

    iced::application(move || App::boot(smoke), App::update, App::view)
        .title("Bitras × iced 0.15")
        .theme(App::theme)
        .run()
}

#[derive(Debug, Clone)]
enum Message {
    Increment,
    Decrement,
    NameChanged(String),
    ToggleTheme,
    Quit,
}

struct App {
    count: u64,
    name: String,
    dark: bool,
}

impl App {
    fn boot(smoke: bool) -> (Self, Task<Message>) {
        let app = Self {
            count: 3,
            name: String::new(),
            dark: true,
        };

        if smoke {
            let quit = Task::perform(
                async {
                    std::thread::sleep(Duration::from_millis(1500));
                },
                |()| Message::Quit,
            );
            (app, quit)
        } else {
            (app, Task::none())
        }
    }

    fn update(&mut self, message: Message) -> Task<Message> {
        match message {
            Message::Increment => self.count += 1,
            Message::Decrement => self.count = self.count.saturating_sub(1),
            Message::NameChanged(name) => self.name = name,
            Message::ToggleTheme => self.dark = !self.dark,
            Message::Quit => {
                eprintln!("[bitras] iced_app: smoke exit");
                return iced::exit();
            }
        }

        Task::none()
    }

    fn theme(&self) -> Theme {
        if self.dark {
            Theme::Dark
        } else {
            Theme::Light
        }
    }

    fn view(&self) -> impl Widget<Message, Theme, BitrasRenderer> + '_ {
        let header = column![
            text("Bitras × iced 0.15").size(28),
            text("A standard iced widget tree, composited by the Bitras renderer.").size(14),
        ]
        .spacing(6);

        let counter = row![
            button("−").on_press(Message::Decrement),
            container(text(self.count.to_string()).size(24))
                .width(Length::Fill)
                .center_x(Length::Fill),
            button("+").on_press(Message::Increment),
        ]
        .spacing(12)
        .align_y(Alignment::Center);

        let progress = progress_bar(0.0..=10.0, self.count.min(10) as f32).length(Length::Fill);

        let name = text_input("Type a name…", &self.name)
            .on_input(Message::NameChanged)
            .padding(10);

        let greeting = if self.name.is_empty() {
            "Type above to exercise text shaping.".to_string()
        } else {
            format!("Hello, {}!", self.name)
        };

        let theme = button(if self.dark {
            "Use light theme"
        } else {
            "Use dark theme"
        })
        .on_press(Message::ToggleTheme);

        container(
            column![
                header,
                counter,
                progress,
                name,
                text(greeting).size(16),
                theme
            ]
            .spacing(18),
        )
        .width(Length::Fill)
        .height(Length::Fill)
        .center_x(Length::Fill)
        .center_y(Length::Fill)
        .padding(24)
    }
}
