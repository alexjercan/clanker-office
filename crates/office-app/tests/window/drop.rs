//! A file manager that drops files on the window, with the protocol XDND 5.

use std::path::Path;
use std::thread::sleep;
use std::time::Duration;

use x11rb::COPY_DEPTH_FROM_PARENT;
use x11rb::connection::Connection;
use x11rb::protocol::Event;
use x11rb::protocol::xproto::{
    Atom, AtomEnum, ClientMessageEvent, ConnectionExt, CreateWindowAux, EventMask, PropMode,
    SELECTION_NOTIFY_EVENT, SelectionNotifyEvent, WindowClass,
};
use x11rb::rust_connection::RustConnection;
use x11rb::wrapper::ConnectionExt as _;

use crate::screen::Screen;
use crate::world::until;

const VERSION: u32 = 5;
const STEP: Duration = Duration::from_millis(5);
const LONG: u8 = 32;
const BYTES: u8 = 8;

struct Source {
    connection: RustConnection,
    window: u32,
    target: u32,
}

impl Source {
    fn atom(&self, name: &str) -> Atom {
        let cookie = self.connection.intern_atom(false, name.as_bytes()).unwrap();
        cookie.reply().unwrap().atom
    }

    fn send(&self, name: &str, data: [u32; 4]) {
        let [first, second, third, fourth] = data;
        let data = [self.window, first, second, third, fourth];
        let event = ClientMessageEvent::new(LONG, self.target, self.atom(name), data);
        self.connection
            .send_event(false, self.target, EventMask::NO_EVENT, event)
            .unwrap();
        self.connection.flush().unwrap();
    }

    /// Give the list to the window while the test waits for a message.
    fn wait(&self, name: &str, list: &str) -> [u32; 5] {
        let wanted = self.atom(name);
        until(name, || {
            let Some(event) = self.connection.poll_for_event().unwrap() else {
                sleep(STEP);
                return None;
            };
            match event {
                Event::ClientMessage(event) if event.type_ == wanted => {
                    Some(event.data.as_data32())
                }
                Event::SelectionRequest(event) => {
                    self.connection
                        .change_property8(
                            PropMode::REPLACE,
                            event.requestor,
                            event.property,
                            event.target,
                            list.as_bytes(),
                        )
                        .unwrap();
                    let answer = SelectionNotifyEvent {
                        response_type: SELECTION_NOTIFY_EVENT,
                        sequence: 0,
                        time: event.time,
                        requestor: event.requestor,
                        selection: event.selection,
                        target: event.target,
                        property: event.property,
                    };
                    self.connection
                        .send_event(false, event.requestor, EventMask::NO_EVENT, answer)
                        .unwrap();
                    self.connection.flush().unwrap();
                    None
                }
                _ => None,
            }
        })
    }
}

/// Drop files at a place of the window.
pub fn drop_files(screen: &Screen, (x, y): (u32, u32), files: &[&Path]) {
    let (connection, index) = x11rb::connect(Some(&screen.display)).unwrap();
    let root = connection.setup().roots[index].root;
    let window = connection.generate_id().unwrap();
    connection
        .create_window(
            COPY_DEPTH_FROM_PARENT,
            window,
            root,
            0,
            0,
            1,
            1,
            0,
            WindowClass::INPUT_OUTPUT,
            0,
            &CreateWindowAux::new(),
        )
        .unwrap();
    let source = Source {
        connection,
        window,
        target: screen.window.parse().unwrap(),
    };
    let aware = source.atom("XdndAware");
    let found = source
        .connection
        .get_property(false, source.target, aware, AtomEnum::ANY, 0, 1)
        .unwrap();
    let found = found.reply().unwrap();
    assert_eq!(found.value32().unwrap().next(), Some(VERSION));
    assert_ne!(found.format, BYTES);

    let selection = source.atom("XdndSelection");
    let time = x11rb::CURRENT_TIME;
    source
        .connection
        .set_selection_owner(window, selection, time)
        .unwrap();
    let uris: Vec<String> = files
        .iter()
        .map(|file| format!("file://{}\r\n", file.display()))
        .collect();
    let list = uris.concat();
    source.send(
        "XdndEnter",
        [VERSION << 24, source.atom("text/uri-list"), 0, 0],
    );
    let place = source
        .connection
        .translate_coordinates(source.target, root, x as i16, y as i16)
        .unwrap()
        .reply()
        .unwrap();
    let place = (place.dst_x as u32) << 16 | place.dst_y as u32;
    source.send(
        "XdndPosition",
        [0, place, time, source.atom("XdndActionCopy")],
    );
    let status = source.wait("XdndStatus", &list);
    assert_eq!(status[1] & 1, 1, "the window takes files");
    source.send("XdndDrop", [0, time, 0, 0]);
    let end = source.wait("XdndFinished", &list);
    // GLFW gives the length of the list here, not only the first bit.
    assert_ne!(end[1], 0, "the window has the files");
}
