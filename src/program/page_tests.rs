//! The page (src/view/) and the program's own handlers in one process, as a terminal runs them: the
//! kit's interpreter under pencere's host with no screen (`pencere-drive`), a clock the test moves, the
//! calls of `api/` served by `pencere::Conversation` as `serve` serves them over a stand-in machine
//! (its ports and what answers on them are the test's), and the host's browsers told what the test says
//! they are (`browser_state`): the room of each is a placeholder, and what the page asks of it is read
//! back (`browser_asks`). What the page shows is read as words; what the person does is done to it as a
//! terminal does it. A call of the page is held to the kit's 64 MiB, and to its 250 ms a call when asked
//! (`make check-timing`; `limits`).
//!
//! Each opens the interpreter (compiled once a run): `make test-page` runs them, in `make check`.

use std::collections::BTreeSet;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use pencere::{Take, ViewControl};
use pencere_drive::headless::{Calls, Error, Focus, Headless, InProcess, Peer};
use pencere_view::{
    Accessible, BrowserAsk, BrowserError, BrowserFound, BrowserState, Carry, Id, Key,
    KeyConvention, MenuEntry, Mods, OpenTarget, Point,
};
use serde_json::json;

use crate::machine::{Listener, Machine};
use crate::session::Session;
use crate::state::history::History;

/// A page as wide as the docs' pictures, and one as narrow as a pane of 80 columns.
pub(crate) const WIDE: (f32, f32) = (1100.0, 720.0);
pub(crate) const NARROW: (f32, f32) = (480.0, 640.0);

/// How long a test waits for what the program says on its own (a call).
const WITHIN: Duration = Duration::from_secs(20);

pub(crate) type Page = Headless<InProcess>;

/// What the page's module is held to. The tests say what the page shows and does, not how fast a
/// machine is: a runner under load takes ten times as long as one at rest, so the kit's 250 ms a call
/// and 2 s to start, which are the wall clock's, are far wider here by default (`GENEROUS_CALL`). With
/// `BROWSERPEN_CALL_MS` set (`make check-timing`) a call is held to that many milliseconds, the rest to
/// the kit's own. Meant for a machine at rest.
pub(crate) fn limits(call_ms: Option<u64>) -> pencere_sandbox::ModuleLimits {
    let kit = pencere_sandbox::ModuleLimits::default();
    match call_ms {
        Some(ms) => pencere_sandbox::ModuleLimits {
            call: Duration::from_millis(ms),
            ..kit
        },
        None => pencere_sandbox::ModuleLimits {
            call: GENEROUS_CALL,
            start: GENEROUS_CALL * 6,
            ..kit
        },
    }
}

/// A call of the page, in a test that is not about time: forty times the kit's.
const GENEROUS_CALL: Duration = Duration::from_secs(10);

/// A machine of the test's making: the ports it lists and the ports that answer.
#[derive(Default)]
pub(crate) struct Stand {
    ports: Mutex<Vec<Listener>>,
    answering: Mutex<BTreeSet<u16>>,
    probes: Mutex<Vec<u16>>,
}

impl Stand {
    /// The stand-in with these ports listed (and answering).
    pub(crate) fn with(ports: &[(u16, &str)]) -> Arc<Self> {
        let stand = Arc::new(Self::default());
        for (port, name) in ports {
            stand.listen(*port, name);
        }
        stand
    }

    /// Something starts listening on `port`.
    pub(crate) fn listen(&self, port: u16, name: &str) {
        self.ports
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(Listener {
                port,
                name: name.to_owned(),
            });
        self.answer(port);
    }

    /// `port` answers, though no process of the person's lists it (root's, a container's).
    pub(crate) fn answer(&self, port: u16) {
        self.answering
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(port);
    }

    /// The ports the page asked about, in order.
    pub(crate) fn probed(&self) -> Vec<u16> {
        self.probes
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }
}

impl Machine for Stand {
    fn listeners(&self) -> Vec<Listener> {
        let mut ports = self
            .ports
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        ports.sort_by_key(|listener| listener.port);
        ports
    }

    fn listening(&self, port: u16) -> bool {
        self.probes
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(port);
        self.answering
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .contains(&port)
    }
}

/// A session over `machine`, with the profile `profile`, asked to open `start`.
pub(crate) fn session_over(
    machine: Arc<Stand>,
    history: History,
    start: Option<&str>,
) -> Arc<Session> {
    Arc::new(Session::new(
        "test",
        start.map(str::to_owned),
        machine,
        history,
        ViewControl::new(),
    ))
}

/// The page of this checkout's src/view/ (and its pictures, src/assets/), on the handlers of
/// `session`, at `size`, with its first tab drawn. Where `browsers` is false the host shows none.
pub(crate) fn open_with(
    session: &Arc<Session>,
    size: (f32, f32),
    fonts: Option<&pencere_drive::shot::Fonts>,
    browsers: bool,
) -> Result<Page, Error> {
    open_keyed(session, size, fonts, browsers, None)
}

/// As [`open_with`], on the keyboard of `keyboard` (a Mac's where none is said).
pub(crate) fn open_keyed(
    session: &Arc<Session>,
    size: (f32, f32),
    fonts: Option<&pencere_drive::shot::Fonts>,
    browsers: bool,
    keyboard: Option<KeyConvention>,
) -> Result<Page, Error> {
    let program = InProcess::new(crate::options(session, &Arc::new(Mutex::new(None))));
    open_on(program, size, fonts, browsers, keyboard)
}

/// The page on `program`, as [`open_keyed`]. A program the page ran on before gives it what that one
/// left (`start_anew`).
pub(crate) fn open_on(
    program: InProcess,
    size: (f32, f32),
    fonts: Option<&pencere_drive::shot::Fonts>,
    browsers: bool,
    keyboard: Option<KeyConvention>,
) -> Result<Page, Error> {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0.0, |since| since.as_secs_f64());
    let mut opening = Headless::app(env!("CARGO_MANIFEST_DIR"))
        .size(size.0, size.1)
        .browsers(browsers)
        .wall_clock(now, 0)
        .limits(limits(
            std::env::var("BROWSERPEN_CALL_MS")
                .ok()
                .and_then(|ms| ms.parse().ok()),
        ));
    if let Some(keyboard) = keyboard {
        opening = opening.keyboard(keyboard);
    }
    if let Some(fonts) = fonts {
        opening = opening.measure(fonts.clone()).scale(2.0);
    }
    let mut page = opening.peer(program).open()?;
    // What the page shows first comes from the program on its own threads: a blank tab, or the tab
    // (and its browser) of the address the command line gave.
    page.wait_for(WITHIN, |page| {
        !page.browsers().is_empty() || page.says("New Tab")
    })?;
    page.advance(0.3)?;
    Ok(page)
}

/// The page over a machine with a few ports, and nothing asked for.
pub(crate) fn open(size: (f32, f32)) -> (Arc<Stand>, Arc<Session>, Page) {
    let stand = Stand::with(&[(3000, "next-server"), (5173, "vite")]);
    let session = session_over(Arc::clone(&stand), History::memory(), None);
    let page = open_with(&session, size, None, true).expect("the page opens");
    (stand, session, page)
}

/// The words of the page, one string.
pub(crate) fn said<P: Peer>(page: &Headless<P>) -> String {
    page.words().join("|")
}

/// The words of the page as one text, a line of a sentence that wraps after the one before it.
fn spoken(page: &Page) -> String {
    page.words().join(" ")
}

/// The words of the page run together: what a row of the list says, though the letters a search found in
/// it are drawn in a word of their own.
fn shown(page: &Page) -> String {
    page.words().concat()
}

/// What the page has asked of its browsers, as `(tab, ask)`.
pub(crate) fn asks<P: Peer>(page: &Headless<P>) -> Vec<(String, BrowserAsk)> {
    page.browser_asks()
        .iter()
        .map(|(id, ask)| (format!("{id:?}"), ask.clone()))
        .collect()
}

/// The asks of one tab's browser, in order.
pub(crate) fn asked_of<P: Peer>(page: &Headless<P>, tab: &str) -> Vec<BrowserAsk> {
    let id = Id::named(tab);
    page.browser_asks()
        .iter()
        .filter(|(browser, _)| *browser == id)
        .map(|(_, ask)| ask.clone())
        .collect()
}

/// The browser `tab` says it is ready, at `url`, with `title`.
pub(crate) fn ready<P: Peer>(page: &mut Headless<P>, tab: &str, url: &str, title: &str) {
    page.browser_state(
        tab,
        BrowserState {
            url: url.to_owned(),
            title: title.to_owned(),
            ..BrowserState::default()
        },
    )
    .expect("the browser is told");
}

/// The browser `tab` says what it is.
pub(crate) fn tell<P: Peer>(
    page: &mut Headless<P>,
    tab: &str,
    change: impl FnOnce(&mut BrowserState),
) {
    let mut state = BrowserState::default();
    change(&mut state);
    page.browser_state(tab, state).expect("the browser is told");
}

/// Where the keyboard is, by the name of the thing that has it (the field's name, or the tab's).
pub(crate) fn keyboard<P: Peer>(page: &Headless<P>) -> String {
    match page.focus() {
        Focus::Page => "page".to_owned(),
        Focus::Field(id) | Focus::Browser(id) | Focus::Editor(id) => format!("{id:?}"),
    }
}

/// The page asked its browser `tab` to go to `url`.
fn went_to<P: Peer>(page: &Headless<P>, tab: &str, url: &str) -> bool {
    asked_of(page, tab)
        .iter()
        .any(|ask| matches!(ask, BrowserAsk::Go(got) if got.trim_end_matches('/') == url.trim_end_matches('/')))
}

/// The person writes `words` in the address field and sends it.
pub(crate) fn write_address(page: &mut Page, words: &str) {
    page.press("cmd+l").expect("the address");
    // What the page put in the field (the address, selected) reaches it on the next frame, before a
    // person's first key.
    page.advance(0.05).expect("the field is filled");
    page.type_text(words).expect("typed");
    page.press("enter").expect("sent");
    // The keys went at one instant of the test clock, which a person's do not: the timer of the words
    // written (`parts/memory.lua`) is not placed yet where the library's `focus` sets its own, for the
    // browser that this reply makes, and both run at the wake after the next. The keyboard is in the
    // browser a moment later.
    page.advance(0.05).expect("the keyboard is in the browser");
}

#[test]
#[ignore = "opens the kit's interpreter: make test-page"]
fn a_new_run_opens_a_blank_tab_with_the_address_field_ready_and_the_ports_listed() {
    let (_stand, _session, page) = open(WIDE);
    assert!(page.says("New Tab"), "{}", said(&page));
    assert!(page.says("Ports"), "{}", said(&page));
    assert!(page.says(":5173"), "{}", said(&page));
    assert!(page.says("vite"), "{}", said(&page));
    assert!(
        matches!(page.focus(), Focus::Field(_)),
        "{:?}",
        page.focus()
    );
}

#[test]
#[ignore = "opens the kit's interpreter: make test-page"]
fn a_blank_tab_has_no_browser_and_gets_one_with_its_address_that_is_not_called_about_blank() {
    let (_stand, _session, mut page) = open(WIDE);
    // A browser made for nothing would show "about:blank" for its title and have it behind it.
    assert!(page.browsers().is_empty(), "{:?}", page.browsers().len());
    assert!(page.says("New Tab"), "{}", said(&page));
    page.press("ctrl+t").expect("a new tab");
    assert!(page.browsers().is_empty(), "{:?}", page.browsers().len());
    write_address(&mut page, "3000");
    let made: Vec<_> = page.browsers().iter().map(|browser| browser.id).collect();
    assert_eq!(made, [Id::named("tab-2")]);
    // What a browser says of itself before it has been anywhere is neither the tab's title nor its
    // address.
    ready(&mut page, "tab-2", "about:blank", "about:blank");
    page.advance(0.1).expect("settled");
    assert!(!page.says("about:blank"), "{}", said(&page));
    assert!(page.says("localhost:3000"), "{}", said(&page));
    assert_eq!(page.field("address/field"), Some("localhost:3000"));
    assert!(
        went_to(&page, "tab-2", "http://localhost:3000"),
        "{:?}",
        asks(&page)
    );
    // Once the browser has been to an address, its about:blank is where the page itself went: the old
    // address does not stay in the tab.
    tell(&mut page, "tab-2", |state| {
        state.url = "http://localhost:3000/".to_owned();
        state.title = "App".to_owned();
    });
    page.advance(0.1).expect("settled");
    assert!(page.says("App"), "{}", said(&page));
    tell(&mut page, "tab-2", |state| {
        state.url = "about:blank".to_owned();
        state.title = "about:blank".to_owned();
    });
    page.advance(0.1).expect("settled");
    assert!(
        !page.says("App") && !page.says("localhost:3000"),
        "{}",
        said(&page)
    );
    assert_eq!(page.field("address/field").unwrap_or(""), "");
}

#[test]
#[ignore = "opens the kit's interpreter: make test-page"]
fn an_address_is_asked_of_the_browser_only_once_it_says_it_is_ready() {
    let (_stand, _session, mut page) = open(WIDE);
    write_address(&mut page, "localhost:3000");
    assert!(asked_of(&page, "tab-1").is_empty(), "{:?}", asks(&page));
    ready(&mut page, "tab-1", "", "");
    assert!(
        went_to(&page, "tab-1", "http://localhost:3000"),
        "{:?}",
        asks(&page)
    );
}

#[test]
#[ignore = "opens the kit's interpreter: make test-page"]
fn what_is_typed_is_an_address_a_port_or_a_search() {
    let table = [
        ("3000", "http://localhost:3000"),
        (":5173/docs", "http://localhost:5173/docs"),
        ("localhost", "http://localhost"),
        ("example.com/docs?x=1", "https://example.com/docs?x=1"),
        (
            "example.com/a b",
            "https://www.google.com/search?q=example.com%2Fa+b",
        ),
        (
            "rust lifetimes",
            "https://www.google.com/search?q=rust+lifetimes",
        ),
        (
            "çay demlemek",
            "https://www.google.com/search?q=%C3%A7ay+demlemek",
        ),
        ("3000abc", "https://www.google.com/search?q=3000abc"),
        ("https://a.test/ü", "https://a.test/%C3%BC"),
    ];
    for (typed, expected) in table {
        let (_stand, _session, mut page) = open(WIDE);
        write_address(&mut page, typed);
        ready(&mut page, "tab-1", "", "");
        assert!(
            went_to(&page, "tab-1", expected),
            "{typed}: {:?}",
            asked_of(&page, "tab-1")
        );
    }
}

#[test]
#[ignore = "opens the kit's interpreter: make test-page"]
fn the_address_on_the_command_line_opens_in_the_first_tab() {
    let stand = Stand::with(&[]);
    let session = session_over(stand, History::memory(), Some("3000"));
    let mut page = open_with(&session, WIDE, None, true).expect("opens");
    ready(&mut page, "tab-1", "", "");
    assert!(
        went_to(&page, "tab-1", "http://localhost:3000"),
        "{:?}",
        asks(&page)
    );
}

// --- The view starts again ---------------------------------------------------------------------
//
// What the page leaves with its program (`pencere.keep`) is held by the program's library, and the view
// that starts again asks for it (`pencere.kept`). These tests end the view as a terminal does and open the
// page again on the same program (`start_anew`), which is not a new program: a new `InProcess` holds nothing.

/// The view is over, and says why.
fn over(result: Result<(), Error>, why: &str) {
    assert!(
        matches!(&result, Err(Error::Closed(said)) if said.contains(why)),
        "{result:?}"
    );
}

/// The terminal starts the view again while the program runs on, and the page is made anew on that
/// program. What is written in the address field is left when it has stood still: the page's clock runs
/// past that first.
fn start_anew(mut page: Page) -> Page {
    page.advance(0.6).expect("what was written stood still");
    assert!(page.peer_mut().restart(), "the view was shown");
    over(
        page.wait_for(WITHIN, |_| false),
        "the terminal started the view again",
    );
    open_on(page.into_peer(), WIDE, None, true, None).expect("the page again")
}

/// The same where the page failed and the program shows it again: the page is told so.
fn start_anew_after_failure(mut page: Page) -> Page {
    page.advance(0.6).expect("what was written stood still");
    assert!(
        page.peer_mut().restart_after_failure(),
        "the view was shown"
    );
    over(page.wait_for(WITHIN, |_| false), "the page failed");
    open_on(page.into_peer(), WIDE, None, true, None).expect("the page again")
}

/// A page with the tabs of `the_tabs_are_the_same_when_the_view_starts_again_over_the_same_program`: the
/// first at the address of the command line and shown at 150%, the second at another, and a blank one put
/// between them, the second in front.
fn three_tabs() -> Page {
    let stand = Stand::with(&[(3000, "next-server"), (5173, "vite")]);
    let session = session_over(stand, History::memory(), Some("3000"));
    let mut page = open_with(&session, WIDE, None, true).expect("opens");
    ready(&mut page, "tab-1", "", "");
    tell(&mut page, "tab-1", |state| {
        state.url = "http://localhost:3000/".to_owned();
        state.title = "App".to_owned();
        state.zoom = 1.5;
    });
    page.press("ctrl+t").expect("a new tab");
    write_address(&mut page, "5173");
    ready(&mut page, "tab-2", "", "");
    tell(&mut page, "tab-2", |state| {
        state.url = "http://localhost:5173/".to_owned();
        state.title = "Vite".to_owned();
    });
    page.press("ctrl+t").expect("a new tab");
    page.press("ctrl+shift+page_up").expect("left");
    page.press("ctrl+page_down").expect("next");
    page
}

/// The three tabs as the page shows them again, and what it asks of their browsers.
fn the_three_tabs_again(page: &mut Page) {
    let strip = ["tab-1", "tab-3", "tab-2"].map(|key| x_of(page, key));
    assert!(strip[0] < strip[1] && strip[1] < strip[2], "{strip:?}");
    assert!(
        page.says("App") && page.says("Vite") && page.says("New Tab"),
        "{}",
        said(page)
    );
    assert_eq!(keyboard(page), format!("{:?}", Id::named("tab-2")));
    let made: BTreeSet<_> = page
        .browsers()
        .iter()
        .map(|browser| format!("{:?}", browser.id))
        .collect();
    let wanted: BTreeSet<_> = ["tab-1", "tab-2"]
        .map(|key| format!("{:?}", Id::named(key)))
        .into();
    assert_eq!(made, wanted, "a blank tab has no browser");
    // Each goes to its address when its browser is ready, the first at the size it had; the command
    // line's address is not sent again.
    ready(page, "tab-1", "", "");
    ready(page, "tab-2", "", "");
    assert_eq!(
        asked_of(page, "tab-1")
            .into_iter()
            .filter(|ask| matches!(ask, BrowserAsk::Go(_) | BrowserAsk::Zoom(_)))
            .collect::<Vec<_>>(),
        [
            BrowserAsk::Go("http://localhost:3000/".to_owned()),
            BrowserAsk::Zoom(1.5)
        ]
    );
    assert!(
        went_to(page, "tab-2", "http://localhost:5173/"),
        "{:?}",
        asks(page)
    );
    assert!(
        !asks(page).iter().any(|(tab, _)| tab.contains("tab-4")),
        "{:?}",
        asks(page)
    );
}

#[test]
#[ignore = "opens the kit's interpreter: make test-page"]
fn the_tabs_are_the_same_when_the_view_starts_again_over_the_same_program() {
    // The view starts again from nothing, over the program that goes on.
    let mut page = start_anew(three_tabs());
    the_three_tabs_again(&mut page);
    // The browsers are ready and have not said where they are: what the page left is what it has, the
    // titles and the size of the first among them included.
    let mut page = start_anew(page);
    the_three_tabs_again(&mut page);
    // Where a load fails they stay as they were.
    tell(&mut page, "tab-1", |state| {
        state.url = "http://localhost:3000/".to_owned();
        state.error = Some(BrowserError {
            url: "http://localhost:3000/".to_owned(),
            code: -102,
            message: "Connection refused".to_owned(),
            certificate: None,
        });
    });
    let mut page = start_anew(page);
    the_three_tabs_again(&mut page);
    // The browsers load them and say where they are, at what size: the tabs are as they were.
    tell(&mut page, "tab-1", |state| {
        state.url = "http://localhost:3000/".to_owned();
        state.title = "App".to_owned();
        state.zoom = 1.5;
    });
    tell(&mut page, "tab-2", |state| {
        state.url = "http://localhost:5173/".to_owned();
        state.title = "Vite".to_owned();
    });
    let mut page = start_anew(page);
    the_three_tabs_again(&mut page);
}

#[test]
#[ignore = "opens the kit's interpreter: make test-page"]
fn the_address_of_the_command_line_is_opened_by_the_first_view_and_not_by_one_that_starts_again() {
    let stand = Stand::with(&[(3000, "next-server")]);
    let session = session_over(stand, History::memory(), Some("3000"));
    let mut page = open_with(&session, WIDE, None, true).expect("opens");
    ready(&mut page, "tab-1", "", "");
    assert!(
        went_to(&page, "tab-1", "http://localhost:3000"),
        "{:?}",
        asks(&page)
    );
    // The person closes it: a blank tab is left, which is what the program has no address for.
    page.press("ctrl+w").expect("close");
    assert!(page.says("New Tab"), "{}", said(&page));
    let page = start_anew(page);
    assert!(page.says("New Tab"), "{}", said(&page));
    assert!(
        page.browsers().is_empty() && asks(&page).is_empty(),
        "the address of the command line was opened again: {:?}",
        asks(&page)
    );
    // The tab is the blank one the first view left, not a first tab of a page that began again.
    assert!(page.bounds("tabs/tab/tab-2").is_some());
    assert!(page.bounds("tabs/tab/tab-1").is_none());
}

#[test]
#[ignore = "opens the kit's interpreter: make test-page"]
fn the_tabs_closed_lately_can_be_opened_again_after_the_view_starts_again() {
    let (_stand, _session, mut page) = at_a_page();
    for (tab, port) in [("tab-2", "5173"), ("tab-3", "3001")] {
        page.press("ctrl+t").expect("a new tab");
        write_address(&mut page, port);
        ready(&mut page, tab, "", "");
        tell(&mut page, tab, |state| {
            state.url = format!("http://localhost:{port}/");
            state.title = port.to_owned();
        });
    }
    // The third is closed, then the second.
    page.press("ctrl+w").expect("close");
    page.press("ctrl+w").expect("close");
    assert!(!page.says("5173") && !page.says("3001"), "{}", said(&page));
    let mut page = start_anew(page);
    assert!(page.says("App"), "{}", said(&page));
    // The latest closed comes back first, as a tab of its own that goes to the address it had.
    page.press("cmd+shift+t").expect("reopen");
    ready(&mut page, "tab-4", "", "");
    assert!(
        went_to(&page, "tab-4", "http://localhost:5173/"),
        "{:?}",
        asks(&page)
    );
    page.press("cmd+shift+t").expect("reopen");
    ready(&mut page, "tab-5", "", "");
    assert!(
        went_to(&page, "tab-5", "http://localhost:3001/"),
        "{:?}",
        asks(&page)
    );
}

#[test]
#[ignore = "opens the kit's interpreter: make test-page"]
fn the_words_written_in_the_address_field_are_where_they_were_when_the_view_starts_again() {
    let (_stand, _session, mut page) = at_a_page();
    page.press("cmd+l").expect("the address");
    page.advance(0.05).expect("the field is filled");
    page.fill("address/field", "exam").expect("typed");
    page.advance(0.2).expect("settled");
    let mut page = start_anew(page);
    assert_eq!(page.field("address/field"), Some("exam"));
    assert!(
        matches!(page.focus(), Focus::Field(_)),
        "{}",
        keyboard(&page)
    );
    // The next key goes after them, not over them.
    page.type_text("ple.org").expect("typed");
    assert_eq!(page.field("address/field"), Some("example.org"));
    // Words that were gone to are not there again: the keyboard is in the tab, and the field has its address.
    page.press("enter").expect("sent");
    let page = start_anew(page);
    assert_eq!(keyboard(&page), format!("{:?}", Id::named("tab-1")));
    assert_ne!(page.field("address/field"), Some("exam"));
}

#[test]
#[ignore = "opens the kit's interpreter: make test-page"]
fn after_the_page_failed_the_tabs_the_tab_in_front_the_closed_ones_and_the_words_are_put_back() {
    let (_stand, _session, mut page) = at_a_page();
    for (tab, port) in [("tab-2", "5173"), ("tab-3", "3001")] {
        page.press("ctrl+t").expect("a new tab");
        write_address(&mut page, port);
        ready(&mut page, tab, "", "");
        tell(&mut page, tab, |state| {
            state.url = format!("http://localhost:{port}/");
            state.title = port.to_owned();
        });
    }
    // The second is closed, the third is in front, and an address is being written.
    page.press("ctrl+1").expect("tab one");
    page.press("ctrl+page_down").expect("next");
    page.press("ctrl+w").expect("close");
    page.press("cmd+l").expect("the address");
    page.advance(0.05).expect("the field is filled");
    page.fill("address/field", "exam").expect("typed");
    page.advance(0.2).expect("settled");
    let mut page = start_anew_after_failure(page);
    let strip = ["tab-1", "tab-3"].map(|key| x_of(&page, key));
    assert!(strip[0] < strip[1], "{strip:?}");
    assert!(
        page.says("App") && page.says("3001") && !page.says("5173"),
        "{}",
        said(&page)
    );
    assert_eq!(page.field("address/field"), Some("exam"));
    assert!(
        matches!(page.focus(), Focus::Field(_)),
        "{}",
        keyboard(&page)
    );
    // The one in front is the third, and the closed one comes back.
    page.press("escape").expect("leave the address");
    assert_eq!(keyboard(&page), format!("{:?}", Id::named("tab-3")));
    page.press("cmd+shift+t").expect("reopen");
    ready(&mut page, "tab-4", "", "");
    assert!(
        went_to(&page, "tab-4", "http://localhost:5173/"),
        "{:?}",
        asks(&page)
    );
}

// --- What the page puts back is checked, and what it leaves is bound ---------------------------------

/// A program that answers what the page asks at its start, and holds what the page leaves (`Calls`: the
/// library's pair is its own). With `left`, a page before this one left that, and the terminal started
/// its view again.
fn program_over(left: Option<serde_json::Value>) -> Calls {
    let mut calls = Calls::new()
        .on("boot", |_| {
            Ok(json!({ "version": "0.1.0", "profile": "test", "ports": [], "recent": [] }))
        })
        .on("ports", |_| Ok(json!({ "ports": [] })))
        .on("probe", |_| Ok(json!({ "listening": false })))
        .on("visit", |_| Ok(json!({})));
    if let Some(value) = left {
        calls.opened();
        calls.heard(r#"{"call":{"id":1,"method":"pencere.kept"}}"#);
        calls.heard(
            &json!({ "call": { "id": 2, "method": "pencere.keep", "params": { "value": value } } })
                .to_string(),
        );
        calls.said();
        calls.restart();
    }
    calls
}

/// The page on `program`, until it shows a tab.
fn open_over<P: Peer>(program: P) -> Headless<P> {
    let mut page = Headless::app(env!("CARGO_MANIFEST_DIR"))
        .size(WIDE.0, WIDE.1)
        .browsers(true)
        .limits(limits(None))
        .peer(program)
        .open()
        .expect("the page opens");
    page.wait_for(WITHIN, |page| {
        !page.browsers().is_empty() || page.says("New Tab")
    })
    .unwrap_or_else(|why| panic!("a tab: {why:?}: {}", said(&page)));
    page.advance(0.3).expect("settled");
    page
}

/// What a page left that is none of what the page leaves: too many tabs and too much in each, names that
/// are not a tab's or are one twice, entries that are no tab, an address too long to be one, a size the page
/// cannot ask for and what is not text.
fn too_much_left() -> serde_json::Value {
    let mut tabs = vec![
        json!({ "key": "tab-1", "url": "http://a.test/", "title": "é".repeat(500), "zoom": 9 }),
        json!({ "key": "tab-2", "url": format!("http://a.test/?q={}", "a".repeat(3000)), "title": "Long" }),
        json!({ "key": "tab-1", "url": "http://twice.test/" }),
        json!({ "key": "evil", "url": "http://evil.test/" }),
        json!({ "key": "tab-0000000000000000", "url": "http://long.test/" }),
        json!({ "key": 7, "url": "http://number.test/" }),
        json!("tab-9"),
    ];
    tabs.extend((3..=300).map(|number| {
        json!({ "key": format!("tab-{number}"), "url": format!("http://h.test/{number}") })
    }));
    let mut closed = vec![json!("ftp://not.a.page/"), json!(5)];
    closed.extend((1..=25).map(|number| json!(format!("https://c.test/{number}"))));
    json!({
        "tabs": tabs,
        "active": "tab-300",
        "serial": 300,
        "closed": closed,
        "address": "x".repeat(3000),
    })
}

#[test]
#[ignore = "opens the kit's interpreter: make test-page"]
fn what_the_page_is_given_back_is_checked_and_what_it_leaves_again_is_bound() {
    let mut page = open_over(program_over(Some(too_much_left())));
    // The first two hundred tabs are there, the second of them blank for its address is too long, and
    // the one in front is the first, for the one named is not there.
    assert_eq!(page.browsers().len(), 199);
    assert!(page.bounds("tabs/tab/tab-200").is_some());
    assert!(page.bounds("tabs/tab/tab-201").is_none());
    assert!(page.bounds("tabs/tab/evil").is_none());
    assert_eq!(keyboard(&page), format!("{:?}", Id::named("tab-1")));
    // The size that cannot be asked for is not asked for; the address that is too long is no address.
    ready(&mut page, "tab-1", "", "");
    assert_eq!(
        asked_of(&page, "tab-1")
            .into_iter()
            .filter(|ask| matches!(ask, BrowserAsk::Go(_) | BrowserAsk::Zoom(_)))
            .collect::<Vec<_>>(),
        [BrowserAsk::Go("http://a.test/".to_owned())]
    );
    assert_eq!(page.field("address/field"), Some("http://a.test/"));
    // What the page leaves from here is what it was given, bound: the page leaves it again as soon as it
    // differs from what it was left.
    let left = page.peer().kept().clone();
    let tabs = left["tabs"].as_array().expect("tabs");
    assert_eq!(tabs.len(), 200, "{left}");
    assert_eq!(
        tabs[0]["title"].as_str().map(|title| title.chars().count()),
        Some(200)
    );
    assert!(
        tabs[0].get("zoom").is_none() && tabs[1].get("url").is_none(),
        "{left}"
    );
    assert_eq!(tabs[199]["key"], "tab-200");
    assert_eq!(left["active"], "tab-1");
    assert_eq!(left["serial"], 300);
    assert!(left.get("address").is_none(), "{left}");
    let closed = left["closed"].as_array().expect("closed");
    assert_eq!(closed.len(), 20, "{left}");
    assert_eq!(closed[0], "https://c.test/6");
    assert_eq!(closed[19], "https://c.test/25");
}

#[test]
#[ignore = "opens the kit's interpreter: make test-page"]
fn a_tab_past_the_most_a_long_title_and_an_address_too_long_are_bound_before_the_program_is_told() {
    let seen = json!({ "tabs": [{ "key": "tab-1", "url": "http://a.test/" }], "active": "tab-1", "serial": 1 });
    let mut page = open_over(program_over(Some(seen)));
    ready(&mut page, "tab-1", "", "");
    // A title is cut to two hundred characters.
    tell(&mut page, "tab-1", |state| {
        state.url = "http://a.test/".to_owned();
        state.title = "é".repeat(500);
    });
    page.advance(0.1).expect("settled");
    let title = page.peer().kept()["tabs"][0]["title"]
        .as_str()
        .map(|title| title.chars().count());
    assert_eq!(title, Some(200), "{}", page.peer().kept());
    // An address too long to be kept is none: the tab comes back blank.
    tell(&mut page, "tab-1", |state| {
        state.url = format!("http://a.test/?q={}", "a".repeat(3000));
        state.title = "App".to_owned();
    });
    page.advance(0.1).expect("settled");
    assert!(
        page.peer().kept()["tabs"][0].get("url").is_none(),
        "{}",
        page.peer().kept()
    );
    // More tabs than are left are not left, the last ones first.
    for _ in 0..205 {
        page.press("ctrl+t").expect("a new tab");
    }
    let left = page.peer().kept().clone();
    assert_eq!(left["tabs"].as_array().map(Vec::len), Some(200));
    assert_eq!(left["tabs"][0]["key"], "tab-1");
    assert_eq!(left["serial"], 206);
    // Words written that are too long to be left are not left; those that are not are, once they stand still.
    page.press("cmd+l").expect("the address");
    page.advance(0.05).expect("the field is filled");
    page.fill("address/field", &"a".repeat(3000))
        .expect("typed");
    page.advance(0.7).expect("settled");
    assert!(
        page.peer().kept().get("address").is_none(),
        "{}",
        page.peer().kept()
    );
    page.fill("address/field", "exam").expect("typed");
    page.advance(0.7).expect("settled");
    assert_eq!(
        page.peer().kept()["address"],
        "exam",
        "{}",
        page.peer().kept()
    );
}

/// A stand-in program that holds the page's `pencere.kept` until the test lets it go, and is a `Calls` in
/// all else.
struct Holding {
    calls: Calls,
    held: Vec<String>,
    holding: bool,
}

impl Peer for Holding {
    fn opened(&mut self) {
        self.calls.opened();
    }
    fn heard(&mut self, message: &str) {
        if self.holding && message.contains("\"pencere.kept\"") {
            self.held.push(message.to_owned());
        } else {
            self.calls.heard(message);
        }
    }
    fn said(&mut self) -> Vec<String> {
        self.calls.said()
    }
}

impl Holding {
    /// The program answers what it held.
    fn let_go(&mut self) {
        self.holding = false;
        for message in std::mem::take(&mut self.held) {
            self.calls.heard(&message);
        }
    }
}

#[test]
#[ignore = "opens the kit's interpreter: make test-page"]
fn the_page_is_no_screen_until_boot_and_what_it_left_have_both_answered() {
    let seen = json!({
        "tabs": [
            { "key": "tab-1", "url": "http://localhost:3000/", "title": "App" },
            { "key": "tab-2" },
        ],
        "active": "tab-2",
        "serial": 2,
        "address": "exam",
    });
    let mut page = Headless::app(env!("CARGO_MANIFEST_DIR"))
        .size(WIDE.0, WIDE.1)
        .browsers(true)
        .limits(limits(None))
        .peer(Holding {
            calls: program_over(Some(seen)),
            held: Vec::new(),
            holding: true,
        })
        .open()
        .expect("the page opens");
    // `boot` is answered, and what the page left is not: no tab is shown, and the person has nothing to
    // change that the answer would then take back.
    page.advance(0.5).expect("a moment");
    assert_eq!(page.peer_mut().held.len(), 1, "it asked for what it left");
    assert!(
        !page.says("New Tab") && page.browsers().is_empty(),
        "{}",
        said(&page)
    );
    page.peer_mut().let_go();
    page.wait_for(WITHIN, |page| page.says("App"))
        .unwrap_or_else(|why| panic!("the tabs: {why:?}: {}", said(&page)));
    assert_eq!(page.field("address/field"), Some("exam"));
    assert!(
        matches!(page.focus(), Focus::Field(_)),
        "{}",
        keyboard(&page)
    );
    // An address the terminal hands the program goes behind the tab in which an address is being written.
    assert_eq!(
        page.peer_mut().calls.push(
            "pencere.take",
            &json!({ "url": "https://example.org/early" })
        ),
        1
    );
    page.wait_for(WITHIN, |page| page.says("Opened behind this tab"))
        .unwrap_or_else(|why| panic!("the tab: {why:?}: {}", said(&page)));
    let strip = ["tab-1", "tab-2", "tab-3"].map(|key| x_of(&page, key));
    assert!(strip[0] < strip[1] && strip[1] < strip[2], "{strip:?}");
    assert_eq!(page.field("address/field"), Some("exam"));
    ready(&mut page, "tab-3", "", "");
    assert!(
        went_to(&page, "tab-3", "https://example.org/early"),
        "{:?}",
        asks(&page)
    );
}

#[test]
#[ignore = "opens the kit's interpreter: make test-page"]
fn the_keys_the_page_keeps_for_itself_are_told_to_the_browser_and_are_at_most_thirty_two() {
    let (_stand, _session, page) = at_a_page();
    let mut kept = 0;
    for browser in page.browsers() {
        assert!(
            browser.options.keys.len() <= 32,
            "{}",
            browser.options.keys.len()
        );
        kept += browser.options.keys.len();
    }
    assert!(kept > 0);
}

/// A page with tab 1 at `http://localhost:3000/` (titled "App"), its browser ready and the keyboard in it.
fn at_a_page() -> (Arc<Stand>, Arc<Session>, Page) {
    let (stand, session, mut page) = open(WIDE);
    write_address(&mut page, "3000");
    ready(&mut page, "tab-1", "", "");
    tell(&mut page, "tab-1", |state| {
        state.url = "http://localhost:3000/".to_owned();
        state.title = "App".to_owned();
    });
    page.advance(0.3).expect("settled");
    (stand, session, page)
}

#[test]
#[ignore = "opens the kit's interpreter: make test-page"]
fn a_page_is_shown_with_its_title_in_the_tab_and_its_address_without_the_scheme() {
    let (_stand, _session, page) = at_a_page();
    assert!(page.says("App"), "{}", said(&page));
    assert_eq!(page.field("address/field"), Some("localhost:3000"));
    assert!(!page.says("http://"), "{}", said(&page));
    assert_eq!(
        keyboard(&page),
        format!("{:?}", Id::named("tab-1")),
        "the keyboard is in the page"
    );
}

#[test]
#[ignore = "opens the kit's interpreter: make test-page"]
fn the_page_keeps_its_own_keys_while_the_browser_has_the_keyboard() {
    let (_stand, _session, mut page) = at_a_page();
    // ⌘L is always the page's: the web page never sees it.
    page.press("cmd+l").expect("key");
    assert!(
        matches!(page.focus(), Focus::Field(_)),
        "{:?}",
        page.focus()
    );
    assert!(page.browser_keys().is_empty(), "{:?}", page.browser_keys());
    // ⌃T opens a blank tab whose address field has the keyboard.
    page.press("ctrl+t").expect("key");
    assert!(page.says("Ports"), "{}", said(&page));
    assert!(matches!(page.focus(), Focus::Field(_)));
}

#[test]
#[ignore = "opens the kit's interpreter: make test-page"]
fn a_key_the_browser_has_no_use_for_comes_back_as_the_pages_own() {
    let (_stand, _session, mut page) = at_a_page();
    // Back is not possible yet: the key goes to the browser and, unused, to the page, which asks nothing.
    page.press("cmd+left").expect("key");
    page.browser_unused("tab-1", "cmd+left").expect("unused");
    assert!(
        !asked_of(&page, "tab-1").contains(&BrowserAsk::Back),
        "{:?}",
        asked_of(&page, "tab-1")
    );
    // There is a page to go back to now.
    tell(&mut page, "tab-1", |state| {
        state.url = "http://localhost:3000/two".to_owned();
        state.back = true;
    });
    page.press("cmd+left").expect("key");
    page.browser_unused("tab-1", "cmd+left").expect("unused");
    assert!(
        asked_of(&page, "tab-1").contains(&BrowserAsk::Back),
        "{:?}",
        asked_of(&page, "tab-1")
    );
}

#[test]
#[ignore = "opens the kit's interpreter: make test-page"]
fn tabs_open_close_move_and_come_back() {
    let (_stand, _session, mut page) = at_a_page();
    page.press("ctrl+t").expect("a new tab");
    write_address(&mut page, "5173");
    ready(&mut page, "tab-2", "", "");
    assert!(
        went_to(&page, "tab-2", "http://localhost:5173"),
        "{:?}",
        asks(&page)
    );
    tell(&mut page, "tab-2", |state| {
        state.url = "http://localhost:5173/".to_owned();
        state.title = "Vite".to_owned();
    });
    assert!(page.says("Vite") && page.says("App"), "{}", said(&page));
    page.press("ctrl+1").expect("tab one");
    assert_eq!(keyboard(&page), format!("{:?}", Id::named("tab-1")));
    page.press("ctrl+page_down").expect("next");
    assert_eq!(keyboard(&page), format!("{:?}", Id::named("tab-2")));
    page.press("ctrl+w").expect("close");
    assert!(!page.says("Vite"), "{}", said(&page));
    assert_eq!(keyboard(&page), format!("{:?}", Id::named("tab-1")));
    // The closed tab comes back, as a tab of its own that goes to the address it had.
    page.press("cmd+shift+t").expect("reopen");
    ready(&mut page, "tab-3", "", "");
    assert!(
        went_to(&page, "tab-3", "http://localhost:5173/"),
        "{:?}",
        asks(&page)
    );
}

#[test]
#[ignore = "opens the kit's interpreter: make test-page"]
fn the_last_tab_closed_leaves_a_blank_one() {
    let (_stand, _session, mut page) = at_a_page();
    page.press("ctrl+w").expect("close");
    assert!(
        page.says("New Tab") && page.says("Ports"),
        "{}",
        said(&page)
    );
    assert!(matches!(page.focus(), Focus::Field(_)));
}

#[test]
#[ignore = "opens the kit's interpreter: make test-page"]
fn a_link_that_opens_a_window_is_a_tab_and_behind_this_one_where_that_was_asked() {
    let (_stand, _session, mut page) = at_a_page();
    page.browser_window("tab-1", "https://example.org/a", true)
        .expect("window");
    page.advance(0.1).expect("settled");
    assert!(page.says("Opened behind this tab"), "{}", said(&page));
    assert_eq!(keyboard(&page), format!("{:?}", Id::named("tab-1")));
    ready(&mut page, "tab-2", "", "");
    assert!(
        went_to(&page, "tab-2", "https://example.org/a"),
        "{:?}",
        asks(&page)
    );
    page.browser_window("tab-1", "https://example.org/b", false)
        .expect("window");
    ready(&mut page, "tab-3", "", "");
    assert!(went_to(&page, "tab-3", "https://example.org/b"));
    assert_eq!(keyboard(&page), format!("{:?}", Id::named("tab-3")));
}

#[test]
#[ignore = "opens the kit's interpreter: make test-page"]
fn an_address_the_terminal_hands_the_program_is_a_tab_in_front_at_once() {
    let (_stand, _session, mut page) = at_a_page();
    // No wait for the page's ports poll: the tab is there as the address is handed over.
    assert!(
        page.hand_over(&Take::Url("https://example.org/a".into()))
            .expect("handed")
    );
    ready(&mut page, "tab-2", "", "");
    assert!(
        went_to(&page, "tab-2", "https://example.org/a"),
        "{:?}",
        asks(&page)
    );
    assert_eq!(keyboard(&page), format!("{:?}", Id::named("tab-2")));
    // Another comes after it, and the first tab is still where it was.
    assert!(
        page.hand_over(&Take::Url("http://localhost:5173/".into()))
            .expect("handed")
    );
    ready(&mut page, "tab-3", "", "");
    assert!(went_to(&page, "tab-3", "http://localhost:5173"));
    page.advance(0.3).expect("settled");
    assert_eq!(keyboard(&page), format!("{:?}", Id::named("tab-3")));
    assert!(page.says("App"), "{}", said(&page));
    // A file or a folder is not what the program said it takes: the library does not hand it to the page.
    assert!(
        !page
            .hand_over(&Take::Folder("/srv".into()))
            .expect("handed")
    );
}

#[test]
#[ignore = "opens the kit's interpreter: make test-page"]
fn an_address_dropped_on_the_page_is_a_tab_in_front() {
    let (_stand, _session, mut page) = at_a_page();
    page.drop_link("address/field", "https://example.org/dropped")
        .expect("dropped");
    ready(&mut page, "tab-2", "", "");
    assert!(
        went_to(&page, "tab-2", "https://example.org/dropped"),
        "{:?}",
        asks(&page)
    );
    assert_eq!(keyboard(&page), format!("{:?}", Id::named("tab-2")));
}

#[test]
#[ignore = "opens the kit's interpreter: make test-page"]
fn a_tab_dragged_out_of_the_view_carries_its_address() {
    let (_stand, _session, mut page) = at_a_page();
    // A tab with no address yet has nothing to hand to the system.
    page.press("ctrl+t").expect("a new tab");
    page.drag_out("tabs/tab/tab-2", Point::new(1500.0, 400.0))
        .expect("dragged");
    assert!(page.carries().is_empty(), "{:?}", page.carries());
    page.drag_out("tabs/tab/tab-1", Point::new(1500.0, 400.0))
        .expect("dragged");
    let [carry] = page.carries() else {
        panic!("one drag out of the view: {:?}", page.carries());
    };
    assert_eq!(
        carry.carry,
        Carry::text("http://localhost:3000/").url("http://localhost:3000/")
    );
}

/// A key that is not one the page keeps for itself (`always`): where the browser has the keyboard it is
/// the browser's first, and is the page's only as the host gives it back when the browser, and the web
/// page in it, had no use for it.
fn key(page: &mut Page, keys: &str) {
    let in_browser = matches!(page.focus(), Focus::Browser(_));
    page.press(keys).expect("key");
    if in_browser {
        page.browser_unused("tab-1", keys).expect("unused");
    }
}

fn escape(page: &mut Page) {
    key(page, "escape");
}

/// A palette or a dialog that was answered goes out before it is gone (0.24 s of the kit's).
fn gone(page: &mut Page) {
    page.advance(0.3).expect("the card has gone");
}

/// A dialog takes no key in its first moments (0.4 s of the kit's), so that a key meant for what was there
/// before does not answer it.
fn answerable(page: &mut Page) {
    page.advance(0.4).expect("the dialog takes keys");
}

#[test]
#[ignore = "opens the kit's interpreter: make test-page"]
fn escape_stops_a_load_and_takes_the_find_bar_and_the_lists_away_and_leaves_the_address() {
    let (_stand, _session, mut page) = at_a_page();
    // 1. A load stops.
    tell(&mut page, "tab-1", |state| {
        state.url = "http://localhost:3000/".to_owned();
        state.loading = true;
    });
    escape(&mut page);
    assert!(
        asked_of(&page, "tab-1").contains(&BrowserAsk::Stop),
        "{:?}",
        asked_of(&page, "tab-1")
    );
    tell(&mut page, "tab-1", |state| {
        state.url = "http://localhost:3000/".to_owned()
    });
    // 2. The find bar closes, the search ends and the keyboard is the browser's.
    key(&mut page, "cmd+f");
    assert!(
        matches!(page.focus(), Focus::Field(_)),
        "{:?}",
        page.focus()
    );
    page.type_text("abc").expect("typed");
    page.press("escape").expect("escape");
    assert!(
        asked_of(&page, "tab-1").contains(&BrowserAsk::StopFinding),
        "{:?}",
        asked_of(&page, "tab-1")
    );
    assert_eq!(keyboard(&page), format!("{:?}", Id::named("tab-1")));
    // 3. The list of commands closes.
    key(&mut page, "f1");
    page.advance(0.3).expect("drawn");
    assert!(page.says("Reload"), "{}", said(&page));
    page.press("escape").expect("escape");
    gone(&mut page);
    assert!(
        !page.says("Show All Commands") && !page.says("Reload Without Cache"),
        "{}",
        said(&page)
    );
    // 4. The address field gives the address back, with the keyboard in the page.
    page.press("cmd+l").expect("address");
    page.advance(0.1).expect("filled");
    assert_eq!(page.field("address/field"), Some("http://localhost:3000/"));
    assert_eq!(page.field_selection("address/field"), Some(0..22));
    page.fill("address/field", "zzz").expect("typed");
    page.press("escape").expect("escape");
    page.advance(0.1).expect("settled");
    assert_eq!(page.field("address/field"), Some("localhost:3000"));
    assert_eq!(keyboard(&page), format!("{:?}", Id::named("tab-1")));
}

#[test]
#[ignore = "opens the kit's interpreter: make test-page"]
fn a_search_the_host_refuses_is_said_in_the_find_bar_and_not_as_an_address() {
    let (_stand, _session, mut page) = at_a_page();
    key(&mut page, "cmd+f");
    page.fill("find/field", "needle").expect("typed");
    page.advance(0.2).expect("settled");
    tell(&mut page, "tab-1", |state| {
        state.url = "http://localhost:3000/".to_owned();
        state.found = Some(BrowserFound {
            count: 12,
            current: Some(3),
        });
    });
    assert!(page.says("3 of 12"), "{}", said(&page));
    // Longer than a browser is asked to find (1024 bytes): the host refuses it.
    page.fill("find/field", &"a".repeat(1100)).expect("pasted");
    page.advance(0.2).expect("settled");
    assert!(page.says("Not valid"), "{}", said(&page));
    assert!(
        !page.says("3 of 12") && !page.says("not an address"),
        "{}",
        said(&page)
    );
    // With a control character in it, the same.
    page.fill("find/field", "a\u{7}b").expect("typed");
    page.advance(0.2).expect("settled");
    assert!(page.says("Not valid"), "{}", said(&page));
    // What the browser can find is found again, and the bar says what it found.
    page.fill("find/field", "needle").expect("typed");
    page.advance(0.2).expect("settled");
    assert!(!page.says("Not valid"), "{}", said(&page));
    tell(&mut page, "tab-1", |state| {
        state.url = "http://localhost:3000/".to_owned();
        state.found = Some(BrowserFound {
            count: 2,
            current: Some(1),
        });
    });
    assert!(page.says("1 of 2"), "{}", said(&page));
}

#[test]
#[ignore = "opens the kit's interpreter: make test-page"]
fn the_find_bar_asks_the_browser_and_says_what_it_found() {
    let (_stand, _session, mut page) = at_a_page();
    key(&mut page, "cmd+f");
    assert!(matches!(page.focus(), Focus::Field(_)));
    page.type_text("needle").expect("typed");
    let asked = asked_of(&page, "tab-1");
    assert!(
        asked.iter().any(
            |ask| matches!(ask, BrowserAsk::Find { pattern, case: false } if pattern == "needle")
        ),
        "{asked:?}"
    );
    tell(&mut page, "tab-1", |state| {
        state.url = "http://localhost:3000/".to_owned();
        state.title = "App".to_owned();
        state.found = Some(BrowserFound {
            count: 12,
            current: Some(3),
        });
    });
    assert!(page.says("3 of 12"), "{}", said(&page));
    page.press("shift+enter").expect("previous");
    assert!(
        asked_of(&page, "tab-1").contains(&BrowserAsk::FindPrevious),
        "{:?}",
        asked_of(&page, "tab-1")
    );
    page.press("enter").expect("next");
    assert!(
        asked_of(&page, "tab-1").contains(&BrowserAsk::FindNext),
        "{:?}",
        asked_of(&page, "tab-1")
    );
    key(&mut page, "cmd+shift+g");
    assert!(
        asked_of(&page, "tab-1").contains(&BrowserAsk::FindPrevious),
        "{:?}",
        asked_of(&page, "tab-1")
    );
    page.click("find-case").expect("match case");
    assert!(
        asked_of(&page, "tab-1")
            .iter()
            .any(|ask| matches!(ask, BrowserAsk::Find { case: true, .. })),
        "{:?}",
        asked_of(&page, "tab-1")
    );
    tell(&mut page, "tab-1", |state| {
        state.url = "http://localhost:3000/".to_owned();
        state.found = Some(BrowserFound {
            count: 0,
            current: None,
        });
    });
    assert!(page.says("No matches"), "{}", said(&page));
}

#[test]
#[ignore = "opens the kit's interpreter: make test-page"]
fn zoom_steps_from_the_size_the_browser_says_and_a_size_not_its_own_is_a_chip() {
    let (_stand, _session, mut page) = at_a_page();
    assert!(!page.says("100%"));
    key(&mut page, "cmd+=");
    assert!(
        asked_of(&page, "tab-1").contains(&BrowserAsk::Zoom(1.1)),
        "{:?}",
        asked_of(&page, "tab-1")
    );
    tell(&mut page, "tab-1", |state| {
        state.url = "http://localhost:3000/".to_owned();
        state.zoom = 1.25;
    });
    assert!(page.says("125%"), "{}", said(&page));
    key(&mut page, "cmd+-");
    assert!(asked_of(&page, "tab-1").contains(&BrowserAsk::Zoom(1.1)));
    page.click("zoom-reset").expect("the chip");
    assert!(
        asked_of(&page, "tab-1").contains(&BrowserAsk::Zoom(1.0)),
        "{:?}",
        asked_of(&page, "tab-1")
    );
}

/// Zoom In is every key that types + or = with ⌘, so that a keyboard where neither is a key of its own
/// (Turkish Q: ⌘⇧4 for +, ⌘⇧0 for =) has it as a US one does.
#[test]
#[ignore = "opens the kit's interpreter: make test-page"]
fn zoom_in_is_command_with_plus_or_equals_whatever_the_keyboard_types_them_with() {
    for keys in ["cmd++", "cmd+=", "cmd+shift+="] {
        let (_stand, _session, mut page) = at_a_page();
        key(&mut page, keys);
        assert!(
            asked_of(&page, "tab-1").contains(&BrowserAsk::Zoom(1.1)),
            "{keys}: {:?}",
            asked_of(&page, "tab-1")
        );
    }
}

/// The keys the page binds are keys a person presses as they are written on every keyboard the kit holds a
/// page to (US and Turkish QWERTY PC; `pencere test` holds a Lua pen's page to the same): not a sign that one
/// of them types with ⌥ only, not a sign ⌥ changes, not a key bateri keeps, not two keys one press makes.
#[test]
#[ignore = "opens the kit's interpreter: make test-page"]
fn the_keys_the_page_binds_are_keys_on_every_keyboard() {
    let (_stand, _session, page) = at_a_page();
    let found: Vec<String> = page
        .check_keys()
        .into_iter()
        .map(|(problem, source)| format!("  {problem} (bound by {source})"))
        .collect();
    assert!(
        found.is_empty(),
        "the page binds keys that are not keys on every keyboard:\n{}",
        found.join("\n")
    );
}

#[test]
#[ignore = "opens the kit's interpreter: make test-page"]
fn a_page_that_did_not_load_says_why_once_and_reload_asks_again() {
    let (_stand, _session, mut page) = at_a_page();
    tell(&mut page, "tab-1", |state| {
        state.url = "https://nope.test/".to_owned();
        state.error = Some(BrowserError {
            url: "https://nope.test/".to_owned(),
            code: -105,
            message: "The server's name could not be found".to_owned(),
            certificate: None,
        });
    });
    assert!(page.says("Couldn't load nope.test"), "{}", said(&page));
    assert!(
        page.says("The server's name could not be found"),
        "{}",
        said(&page)
    );
    page.click("card-reload").expect("reload");
    assert!(
        asked_of(&page, "tab-1").contains(&BrowserAsk::Reload { cache: true }),
        "{:?}",
        asked_of(&page, "tab-1")
    );
}

/// A page whose tab 1 did not load `url` because the browser did not trust its certificate, `why`, as a
/// development server's own is not trusted; the browser is left at `about:blank`, as a failed load leaves it.
fn at_a_certificate_error(url: &str, why: &str) -> (Arc<Stand>, Arc<Session>, Page) {
    let (stand, session, mut page) = at_a_page();
    tell(&mut page, "tab-1", |state| {
        state.url = "about:blank".to_owned();
        state.error = Some(BrowserError {
            url: url.to_owned(),
            code: -202,
            message: "The certificate is not valid".to_owned(),
            certificate: Some(why.to_owned()),
        });
    });
    page.advance(0.3).expect("settled");
    (stand, session, page)
}

#[test]
#[ignore = "opens the kit's interpreter: make test-page"]
fn a_certificate_the_browser_does_not_trust_is_a_card_that_goes_on_only_when_the_person_presses_it()
{
    let (stand, _session, mut page) =
        at_a_certificate_error("https://localhost:8443/", "self-signed");
    assert!(
        page.says("Couldn't load https://localhost:8443"),
        "{}",
        said(&page)
    );
    assert!(
        page.says("localhost's certificate is not trusted (self-signed)"),
        "{}",
        said(&page)
    );
    assert!(
        page.says("Continue Anyway") && page.says("Reload"),
        "{}",
        said(&page)
    );
    // Nothing is asked of the browser until the person presses it, and then once, with no address:
    // the host knows which site it did not load.
    assert!(
        !asked_of(&page, "tab-1").contains(&BrowserAsk::Proceed),
        "{:?}",
        asked_of(&page, "tab-1")
    );
    page.click("card-proceed").expect("continue");
    assert_eq!(
        asked_of(&page, "tab-1")
            .iter()
            .filter(|ask| **ask == BrowserAsk::Proceed)
            .count(),
        1,
        "{:?}",
        asked_of(&page, "tab-1")
    );
    // Something answered on that port, so the page does not wait for it: no looking at the port, and
    // not a word of "nothing is listening".
    page.advance(4.0).expect("time passes");
    assert!(!stand.probed().contains(&8443), "{:?}", stand.probed());
    assert!(
        !page.says("Nothing is listening") && !page.says("Something is listening"),
        "{}",
        said(&page)
    );
    // A load that failed for another reason has no way to go on.
    tell(&mut page, "tab-1", |state| {
        state.url = "about:blank".to_owned();
        state.error = Some(BrowserError {
            url: "https://nope.test/".to_owned(),
            code: -105,
            message: "The server's name could not be found".to_owned(),
            certificate: None,
        });
    });
    page.advance(0.3).expect("settled");
    assert!(
        page.says("Couldn't load nope.test") && !page.says("Continue Anyway"),
        "{}",
        said(&page)
    );
}

#[test]
#[ignore = "opens the kit's interpreter: make test-page"]
fn a_port_that_was_waited_for_and_then_answers_with_a_certificate_stops_being_looked_at() {
    // A port nothing listens on is looked at; when something answers, the page goes there again and the
    // browser does not trust it: from then on there is nothing to wait for.
    let (stand, _session, mut page) = at_a_page();
    tell(&mut page, "tab-1", |state| {
        state.url = "https://localhost:8443/".to_owned();
        state.error = Some(BrowserError {
            url: "https://localhost:8443/".to_owned(),
            code: -102,
            message: "Connection refused".to_owned(),
            certificate: None,
        });
    });
    page.wait_for(WITHIN, |page| page.says("Nothing is listening"))
        .expect("the port is looked at");
    stand.listen(8443, "server");
    tell(&mut page, "tab-1", |state| {
        state.url = "about:blank".to_owned();
        state.error = Some(BrowserError {
            url: "https://localhost:8443/".to_owned(),
            code: -202,
            message: "The certificate is not valid".to_owned(),
            certificate: Some("self-signed".to_owned()),
        });
    });
    page.advance(0.3).expect("settled");
    assert!(
        page.says("certificate is not trusted") && !page.says("Nothing is listening"),
        "{}",
        said(&page)
    );
    let probed = stand.probed().len();
    page.advance(4.0).expect("time passes");
    assert!(
        stand.probed().len() <= probed + 1,
        "{probed} then {:?}",
        stand.probed()
    );
}

#[test]
#[ignore = "opens the kit's interpreter: make test-page"]
fn the_cache_is_cleared_at_once_and_a_sites_data_only_after_the_person_confirms_it_by_the_sites_name()
 {
    let (_stand, _session, mut page) = at_a_page();
    tell(&mut page, "tab-1", |state| {
        state.url = "https://Shop.Test:8443/cart?x=1".to_owned();
        state.title = "Cart".to_owned();
    });
    page.advance(0.3).expect("settled");
    // Both are in the list of commands, and keys are beside neither.
    key(&mut page, "f1");
    page.advance(0.3).expect("drawn");
    page.type_text("Clear").expect("typed");
    page.advance(0.2).expect("settled");
    assert!(
        shown(&page).contains("Clear Cache") && shown(&page).contains("Clear Site Data"),
        "{}",
        said(&page)
    );
    page.press("escape").expect("escape");
    gone(&mut page);
    assert!(!shown(&page).contains("Clear Cache"), "{}", said(&page));
    // The cache is asked of the browser at once; nothing of a site's data yet.
    from_the_palette(&mut page, "Clear Cache");
    let asked = asked_of(&page, "tab-1");
    assert!(!asked.contains(&BrowserAsk::ClearSiteData), "{asked:?}");
    // ... and the page is loaded again without what was kept, after it: the host loads nothing of itself.
    let at = |ask: &BrowserAsk| asked.iter().position(|one| one == ask);
    assert!(
        at(&BrowserAsk::ClearCache).is_some()
            && at(&BrowserAsk::ClearCache) < at(&BrowserAsk::Reload { cache: false }),
        "{asked:?}"
    );
    // A site's data: the question names the site, lower case, and says that the port is not what is
    // cleared where the address names one.
    from_the_palette(&mut page, "Clear Site Data");
    assert!(
        page.says("Clear shop.test's data?")
            && spoken(&page).contains(
                "Every port of shop.test shares its cookies, so this clears them all. \
                 This signs you out of shop.test."
            ),
        "{}",
        said(&page)
    );
    assert!(!asked_of(&page, "tab-1").contains(&BrowserAsk::ClearSiteData));
    // Enter is "Cancel": a key held down is never what signs a person out. Escape gives it up too.
    answerable(&mut page);
    page.press("enter").expect("enter");
    gone(&mut page);
    assert!(!page.says("Clear shop.test's data?"), "{}", said(&page));
    from_the_palette(&mut page, "Clear Site Data");
    answerable(&mut page);
    page.press("escape").expect("escape");
    gone(&mut page);
    assert!(!page.says("Clear shop.test's data?"), "{}", said(&page));
    assert!(
        !asked_of(&page, "tab-1").contains(&BrowserAsk::ClearSiteData),
        "{:?}",
        asked_of(&page, "tab-1")
    );
    // The question is about the site it names: a page that goes on to another site of itself ends it, and
    // nothing of the other site is cleared.
    from_the_palette(&mut page, "Clear Site Data");
    tell(&mut page, "tab-1", |state| {
        state.url = "https://other.test/".to_owned();
    });
    page.advance(0.3).expect("settled");
    assert!(!page.says("Clear shop.test's data?"), "{}", said(&page));
    assert!(
        !asked_of(&page, "tab-1").contains(&BrowserAsk::ClearSiteData),
        "{:?}",
        asked_of(&page, "tab-1")
    );
    tell(&mut page, "tab-1", |state| {
        state.url = "https://Shop.Test:8443/cart?x=1".to_owned();
        state.title = "Cart".to_owned();
    });
    page.advance(0.3).expect("settled");
    // Only its own button asks.
    from_the_palette(&mut page, "Clear Site Data");
    page.click("clear_site/action/clear").expect("clear");
    gone(&mut page);
    assert!(
        asked_of(&page, "tab-1").contains(&BrowserAsk::ClearSiteData),
        "{:?}",
        asked_of(&page, "tab-1")
    );
    assert!(!page.says("Clear shop.test's data?"), "{}", said(&page));
}

#[test]
#[ignore = "opens the kit's interpreter: make test-page"]
fn a_sites_data_is_offered_where_the_browser_is_at_a_site_or_the_address_that_failed_is_one() {
    let (_stand, _session, mut page) = at_a_page();
    // A blank page is at no site: the cache can be cleared (it is the engine's, of every site), a site's
    // data cannot.
    tell(&mut page, "tab-1", |state| {
        state.url = "about:blank".to_owned();
    });
    page.advance(0.3).expect("settled");
    key(&mut page, "f1");
    page.advance(0.3).expect("drawn");
    page.type_text("Clear").expect("typed");
    page.advance(0.2).expect("settled");
    assert!(
        shown(&page).contains("Clear Cache") && !shown(&page).contains("Clear Site Data"),
        "{}",
        said(&page)
    );
    page.press("escape").expect("escape");
    // Neither is offered where the browser is not there to be asked.
    page.browser_state(
        "tab-1",
        BrowserState::with_status(BrowserState::CRASHED, Some("The browser stopped.")),
    )
    .expect("told");
    page.advance(0.3).expect("settled");
    key(&mut page, "f1");
    page.advance(0.3).expect("drawn");
    page.type_text("Clear").expect("typed");
    page.advance(0.2).expect("settled");
    assert!(
        !shown(&page).contains("Clear Cache") && !shown(&page).contains("Clear Site Data"),
        "{}",
        said(&page)
    );
    page.press("escape").expect("escape");
    // A load that failed leaves the browser at `about:blank`: the site is the address that failed, the
    // same site the host clears.
    tell(&mut page, "tab-1", |state| {
        state.url = "about:blank".to_owned();
        state.error = Some(BrowserError {
            url: "https://Nope.Test:9000/x".to_owned(),
            code: -202,
            message: "The certificate is not valid".to_owned(),
            certificate: Some("expired".to_owned()),
        });
    });
    page.advance(0.3).expect("settled");
    from_the_palette(&mut page, "Clear Site Data");
    assert!(
        page.says("Clear nope.test's data?")
            && spoken(&page).contains("Every port of nope.test shares its cookies"),
        "{}",
        said(&page)
    );
    page.press("escape").expect("escape");
    // An address with no port has nothing to say of ports.
    tell(&mut page, "tab-1", |state| {
        state.url = "https://github.com/bateri".to_owned();
    });
    page.advance(0.3).expect("settled");
    from_the_palette(&mut page, "Clear Site Data");
    assert!(
        page.says("Clear github.com's data?")
            && spoken(&page).contains(
                "Cookies, storage and service workers. This signs you out of github.com."
            ),
        "{}",
        said(&page)
    );
    assert!(!spoken(&page).contains("Every port"), "{}", said(&page));
}

#[test]
#[ignore = "opens the kit's interpreter: make test-page"]
fn a_browser_that_stopped_or_has_no_way_is_a_card_with_the_hosts_sentence() {
    let (_stand, _session, mut page) = at_a_page();
    page.browser_state(
        "tab-1",
        BrowserState::with_status(BrowserState::CRASHED, Some("The browser stopped.")),
    )
    .expect("told");
    assert!(page.says("The browser stopped."), "{}", said(&page));
    page.click("card-reload").expect("reload");
    assert!(asked_of(&page, "tab-1").contains(&BrowserAsk::Reload { cache: true }));
    page.browser_state(
        "tab-1",
        BrowserState::with_status(
            BrowserState::NO_ROUTE,
            Some("No way to this machine from here."),
        ),
    )
    .expect("told");
    assert!(
        page.says("No way to this machine from here."),
        "{}",
        said(&page)
    );
}

#[test]
#[ignore = "opens the kit's interpreter: make test-page"]
fn a_port_nothing_listens_on_is_said_so_and_the_page_goes_there_by_itself_once_something_does() {
    let (stand, _session, mut page) = at_a_page();
    let failed = || BrowserError {
        url: "http://localhost:4000/".to_owned(),
        code: -102,
        message: "Connection refused".to_owned(),
        certificate: None,
    };
    let goes = |page: &Page| {
        asked_of(page, "tab-1")
            .iter()
            .filter(|ask| **ask == BrowserAsk::Go("http://localhost:4000/".to_owned()))
            .count()
    };
    tell(&mut page, "tab-1", |state| {
        state.url = "http://localhost:4000/".to_owned();
        state.error = Some(failed());
    });
    page.wait_for(WITHIN, |page| {
        page.says("Nothing is listening on :4000 yet")
    })
    .expect("said");
    assert!(!page.says("Connection refused"), "{}", said(&page));
    assert!(stand.probed().contains(&4000));
    assert_eq!(goes(&page), 0);
    // A server starts: the page asks the browser to go there again, as a person would with Reload,
    // and says that something is listening while it does.
    stand.listen(4000, "dev-server");
    page.advance(1.6).expect("time passes");
    page.wait_for(WITHIN, |page| goes(page) == 1)
        .expect("it goes");
    assert!(
        page.says("Something is listening on :4000 now"),
        "{}",
        said(&page)
    );
    // The browser loads it: no error, no card.
    tell(&mut page, "tab-1", |state| {
        state.url = "http://localhost:4000/".to_owned();
        state.loading = true;
    });
    page.advance(0.2).expect("settled");
    assert!(
        !page.says("Something is listening") && !page.says("Nothing is listening"),
        "{}",
        said(&page)
    );
    // Where that fails again, the page does not go on asking: the card says so and Reload is the
    // person's.
    tell(&mut page, "tab-1", |state| {
        state.url = "http://localhost:4000/".to_owned();
        state.error = Some(failed());
    });
    page.wait_for(WITHIN, |page| {
        page.says("Something is listening on :4000 now")
    })
    .expect("said again");
    page.advance(3.2).expect("time passes");
    assert_eq!(goes(&page), 1, "{:?}", asked_of(&page, "tab-1"));
    page.click("card-reload").expect("reload");
    assert!(
        asked_of(&page, "tab-1").contains(&BrowserAsk::Reload { cache: true }),
        "{:?}",
        asked_of(&page, "tab-1")
    );
}

#[test]
#[ignore = "opens the kit's interpreter: make test-page"]
fn an_address_is_read_without_its_scheme_where_what_is_written_comes_back_to_it() {
    let (_stand, _session, mut page) = at_a_page();
    tell(&mut page, "tab-1", |state| {
        state.url = "https://example.com/docs".to_owned()
    });
    page.advance(0.1).expect("settled");
    assert_eq!(page.field("address/field"), Some("example.com/docs"));
    tell(&mut page, "tab-1", |state| {
        state.url = "http://example.com/docs".to_owned()
    });
    page.advance(0.1).expect("settled");
    assert_eq!(page.field("address/field"), Some("http://example.com/docs"));
    tell(&mut page, "tab-1", |state| {
        state.url = "https://localhost:3000/".to_owned()
    });
    page.advance(0.1).expect("settled");
    assert_eq!(page.field("address/field"), Some("https://localhost:3000/"));
}

#[test]
#[ignore = "opens the kit's interpreter: make test-page"]
fn where_the_host_shows_no_browser_an_address_opens_in_the_persons_own() {
    let stand = Stand::with(&[]);
    let session = session_over(stand, History::memory(), None);
    let mut page = open_with(&session, WIDE, None, false).expect("opens");
    write_address(&mut page, "3000");
    let own = |by_person| ("http://localhost:3000".to_owned(), true, by_person);
    // The browser of the tab says there is none after the address was sent: that answer is not the person's.
    assert_eq!(opened(&page), [own(false)]);
    assert!(page.says("Open in Your Browser"), "{}", said(&page));
    page.click("card-outside").expect("the card's button");
    assert_eq!(opened(&page), [own(false), own(true)]);
    // The button is a command of the table: the palette has it, and does the same.
    key(&mut page, "f1");
    page.advance(0.3).expect("drawn");
    page.type_text("open in").expect("typed");
    page.advance(0.2).expect("settled");
    page.press("enter").expect("run");
    assert_eq!(opened(&page), [own(false), own(true), own(true)]);
    page.advance(0.3).expect("settled");
    // Reload does the same, and says nothing of a browser that is not there.
    page.press("cmd+r").expect("reload");
    assert_eq!(opened(&page), [own(false), own(true), own(true), own(true)]);
}

/// What the page asked to open, in order: the address, whether in the person's own browser, and whether in
/// answer to something the person did (the host opens that at once and asks about the rest).
fn opened(page: &Page) -> Vec<(String, bool, bool)> {
    page.opened()
        .iter()
        .map(|(open, by_person)| match &open.target {
            OpenTarget::Url(url) => (url.clone(), open.outside, *by_person),
            other => panic!("not an address: {other:?}"),
        })
        .collect()
}

/// The button of the bar that opens the page in the person's own browser, as a screen reader is told it.
fn outside_button(page: &Page) -> Accessible {
    page.laid()
        .expect("laid out")
        .accessible()
        .into_iter()
        .find(|element| element.id == Some(Id::named("outside")))
        .expect("the button is in the bar")
}

#[test]
#[ignore = "opens the kit's interpreter: make test-page"]
fn the_key_the_button_and_the_palette_open_the_page_in_the_persons_own_browser() {
    let own = || ("http://localhost:3000/".to_owned(), true, true);
    // The key is the page's while the browser has the keyboard: the web page never sees it.
    let (_stand, _session, mut page) = at_a_page();
    assert_eq!(keyboard(&page), format!("{:?}", Id::named("tab-1")));
    page.press("cmd+shift+o").expect("the key");
    assert_eq!(opened(&page), [own()]);
    assert!(page.browser_keys().is_empty(), "{:?}", page.browser_keys());
    // The button has the command's name and its key.
    let button = outside_button(&page);
    assert_eq!(button.words, "Open in Your Browser");
    assert_eq!(button.detail.keys.as_deref(), Some("⇧⌘O"));
    assert!(!button.state.disabled);
    page.click("outside").expect("the button");
    assert_eq!(opened(&page), [own(), own()]);
    from_the_palette(&mut page, "open in your");
    assert_eq!(opened(&page), [own(), own(), own()]);
    // The page stays where it is: no tab of its own came of it, and its browser went nowhere.
    assert_eq!(page.browsers().len(), 1);
    assert_eq!(
        asked_of(&page, "tab-1")
            .iter()
            .filter(|ask| matches!(ask, BrowserAsk::Go(_)))
            .count(),
        1,
        "{:?}",
        asked_of(&page, "tab-1")
    );
}

#[test]
#[ignore = "opens the kit's interpreter: make test-page"]
fn a_blank_tab_and_an_address_that_is_not_the_webs_open_nothing_in_the_persons_own_browser() {
    let nothing = |page: &mut Page, what: &str| {
        assert!(outside_button(page).state.disabled, "{what}");
        page.press("cmd+shift+o").expect("the key");
        page.click("outside").expect("the button");
        key(page, "f1");
        page.advance(0.3).expect("drawn");
        page.type_text("open").expect("typed");
        page.advance(0.2).expect("settled");
        assert!(
            shown(page).contains("Open Address") && !shown(page).contains("in Your Browser"),
            "{what}: {}",
            said(page)
        );
        page.press("escape").expect("closed");
        page.advance(0.2).expect("settled");
        assert_eq!(opened(page), [], "{what}");
    };
    let (_stand, _session, mut page) = open(WIDE);
    nothing(&mut page, "a blank tab");
    let (_stand, _session, mut page) = at_a_page();
    for url in ["about:blank", "data:text/html,hello"] {
        tell(&mut page, "tab-1", |state| state.url = url.to_owned());
        page.advance(0.1).expect("settled");
        nothing(&mut page, url);
    }
}

/// A load that failed may leave the browser at about:blank: what the person sees is the card of the address
/// that failed, and that is what their own browser is to open (its certificate may be one it trusts).
#[test]
#[ignore = "opens the kit's interpreter: make test-page"]
fn a_page_that_did_not_load_opens_in_the_persons_own_browser_by_the_address_that_failed() {
    let (_stand, _session, mut page) = at_a_page();
    tell(&mut page, "tab-1", |state| {
        state.url = "about:blank".to_owned();
        state.error = Some(BrowserError {
            url: "https://localhost:8443/".to_owned(),
            code: -202,
            message: "The certificate is not valid".to_owned(),
            certificate: Some("self-signed".to_owned()),
        });
    });
    page.advance(0.1).expect("settled");
    page.click("outside").expect("the button");
    assert_eq!(
        opened(&page),
        [("https://localhost:8443/".to_owned(), true, true)]
    );
}

/// In a pane of any width the bar keeps its buttons, one after the other and whole, and the address field has
/// what is left.
#[test]
#[ignore = "opens the kit's interpreter: make test-page"]
fn the_bar_keeps_its_buttons_whole_and_the_field_the_rest_in_a_narrow_pane() {
    for width in [1100.0, 480.0, 320.0, 240.0] {
        let (_stand, _session, mut page) = open((width, 480.0));
        write_address(&mut page, "3000");
        ready(&mut page, "tab-1", "", "");
        // The zoom stands in the field, which gives it the room.
        tell(&mut page, "tab-1", |state| {
            state.url = "http://localhost:3000/a/long/path?with=a&query=string".to_owned();
            state.zoom = 1.25;
        });
        page.advance(0.3).expect("settled");
        let bar: Vec<_> = ["back", "forward", "reload", "address-box", "outside"]
            .iter()
            .map(|name| page.bounds(name).expect("in the bar"))
            .collect();
        for pair in bar.windows(2) {
            assert!(
                pair[0].x + pair[0].w <= pair[1].x,
                "{width}: {bar:?} one over another"
            );
        }
        let (reload, field, outside) = (bar[2], bar[3], bar[4]);
        assert_eq!((outside.w, outside.h), (reload.w, reload.h), "{width}");
        let plus = page.bounds("new-tab").expect("in the strip");
        assert_eq!(outside.x, plus.x, "{width}: not under New Tab");
        assert!(outside.x + outside.w <= width, "{width}: {outside:?}");
        assert!(field.w >= 100.0, "{width}: {field:?}");
        page.click("outside").expect("the button");
        assert_eq!(opened(&page).len(), 1, "{width}");
    }
}

#[test]
#[ignore = "opens the kit's interpreter: make test-page"]
fn the_addresses_the_profile_has_been_to_are_offered_in_the_next_run() {
    let home = tempfile::tempdir().expect("a home");
    let stand = Stand::with(&[]);
    {
        let session = session_over(Arc::clone(&stand), History::open(home.path(), "test"), None);
        let mut page = open_with(&session, WIDE, None, true).expect("opens");
        write_address(&mut page, "3000");
        ready(&mut page, "tab-1", "", "");
        tell(&mut page, "tab-1", |state| {
            state.url = "http://localhost:3000/".to_owned();
            state.title = "Dashboard".to_owned();
        });
        page.wait_for(WITHIN, |page| page.says("Dashboard"))
            .expect("shown");
        page.advance(0.2).expect("kept");
    }
    let session = session_over(stand, History::open(home.path(), "test"), None);
    let page = open_with(&session, WIDE, None, true).expect("opens again");
    assert!(
        page.says("Recent") && page.says("Dashboard"),
        "{}",
        said(&page)
    );
}

#[test]
#[ignore = "opens the kit's interpreter: make test-page"]
fn the_arrow_keys_go_through_the_ports_and_enter_goes_to_the_one_they_are_on() {
    let (_stand, _session, mut page) = open(WIDE);
    page.press("down").expect("down");
    page.press("down").expect("down");
    page.press("enter").expect("enter");
    ready(&mut page, "tab-1", "", "");
    assert!(
        went_to(&page, "tab-1", "http://localhost:5173"),
        "{:?}",
        asked_of(&page, "tab-1")
    );
}

#[test]
#[ignore = "opens the kit's interpreter: make test-page"]
fn what_is_typed_narrows_the_ports_and_nothing_chosen_goes_to_what_was_typed() {
    let (_stand, _session, mut page) = open(WIDE);
    page.fill("address/field", "517").expect("typed");
    page.advance(0.1).expect("settled");
    assert!(page.says(":5173") && !page.says(":3000"), "{}", said(&page));
    page.press("enter").expect("enter");
    ready(&mut page, "tab-1", "", "");
    assert!(
        went_to(&page, "tab-1", "http://localhost:517"),
        "{:?}",
        asked_of(&page, "tab-1")
    );
}

#[test]
#[ignore = "opens the kit's interpreter: make test-page"]
fn the_list_of_commands_and_the_sheet_of_shortcuts_are_made_of_the_one_table() {
    let (_stand, _session, mut page) = at_a_page();
    key(&mut page, "f1");
    page.advance(0.3).expect("drawn");
    for title in [
        "Open Address",
        "Reload",
        "Zoom In",
        "Find",
        "Show All Commands",
    ] {
        assert!(page.says(title), "{title}: {}", said(&page));
    }
    // Back is not possible here, so it is not offered; nor is Stop with nothing loading.
    assert!(!page.says("Back") && !page.says("Stop"), "{}", said(&page));
    page.press("escape").expect("escape");
    key(&mut page, "cmd+?");
    page.advance(0.3).expect("drawn");
    assert!(
        page.says("Keyboard Shortcuts") && page.says("Go to Tab 1 to 8"),
        "{}",
        said(&page)
    );
}

/// The places of the bars: where each is, as the page says it.
fn places(page: &Page) -> Vec<(String, [f32; 4])> {
    [
        "back",
        "forward",
        "reload",
        "address-box",
        "outside",
        "new-tab",
    ]
    .iter()
    .map(|name| {
        let at = page
            .bounds(name)
            .unwrap_or_else(|| panic!("{name} is not on the page"));
        ((*name).to_owned(), [at.x, at.y, at.w, at.h])
    })
    .collect()
}

#[test]
#[ignore = "opens the kit's interpreter: make test-page"]
fn nothing_of_the_bars_moves_whatever_the_page_is_doing() {
    for size in [WIDE, NARROW] {
        let (stand, _session, mut page) = open(size);
        let blank = places(&page);
        let mut states = vec![("blank", blank.clone())];
        write_address(&mut page, "3000");
        ready(&mut page, "tab-1", "", "");
        tell(&mut page, "tab-1", |state| {
            state.url = "http://localhost:3000/".to_owned();
            state.title = "A page with a rather long title that does not fit".to_owned();
            state.loading = true;
        });
        states.push(("loading", places(&page)));
        tell(&mut page, "tab-1", |state| {
            state.url = "http://localhost:3000/a/long/path?with=a&query=string".to_owned();
            state.title = "Done".to_owned();
            state.back = true;
            state.forward = true;
        });
        for (tab, number) in [("tab-2", "5173"), ("tab-3", "3000")] {
            page.press("ctrl+t").expect("a tab");
            write_address(&mut page, number);
            ready(&mut page, tab, "", "");
        }
        states.push(("three tabs", places(&page)));
        key(&mut page, "cmd+f");
        page.type_text("x").expect("typed");
        states.push(("find bar", places(&page)));
        page.press("escape").expect("closed");
        tell(&mut page, "tab-3", |state| {
            state.url = "http://localhost:3000/".to_owned();
            state.zoom = 1.25;
        });
        states.push(("zoom 125%", places(&page)));
        tell(&mut page, "tab-3", |state| {
            state.url = "http://localhost:4000/".to_owned();
            state.error = Some(BrowserError {
                url: "http://localhost:4000/".to_owned(),
                code: -102,
                message: "Connection refused".to_owned(),
                certificate: None,
            });
        });
        page.wait_for(WITHIN, |page| page.says("Nothing is listening"))
            .expect("said");
        states.push(("nothing listening", places(&page)));
        stand.listen(4000, "dev");
        page.advance(1.6).expect("time");
        page.wait_for(WITHIN, |page| page.says("Something is listening"))
            .expect("said");
        states.push(("something listening", places(&page)));
        tell(&mut page, "tab-3", |state| {
            state.url = "https://nope.test/".to_owned();
            state.error = Some(BrowserError {
                url: "https://nope.test/".to_owned(),
                code: -105,
                message: "The server's name could not be found".to_owned(),
                certificate: None,
            });
        });
        states.push(("load error", places(&page)));
        page.browser_state(
            "tab-3",
            BrowserState::with_status(BrowserState::CRASHED, Some("The browser stopped.")),
        )
        .expect("told");
        states.push(("crashed", places(&page)));
        for (name, at) in &states {
            assert_eq!(at, &blank, "{name} at {size:?}: the bars moved");
        }
    }
}

/// Runs the command whose title has `words` from the palette, as a person does.
fn from_the_palette(page: &mut Page, words: &str) {
    key(page, "f1");
    page.advance(0.3).expect("drawn");
    page.type_text(words).expect("typed");
    page.advance(0.2).expect("settled");
    page.press("enter").expect("run");
    page.advance(0.2).expect("settled");
}

fn x_of<P: Peer>(page: &Headless<P>, tab: &str) -> f32 {
    page.bounds(&format!("tabs/tab/{tab}")).expect("a tab").x
}

#[test]
#[ignore = "opens the kit's interpreter: make test-page"]
fn what_a_tabs_menu_and_the_drag_do_the_keyboard_does_too_and_the_menu_says_the_tables_words() {
    let (_stand, _session, mut page) = at_a_page();
    // The menu's words are the table's.
    page.press("ctrl+t").expect("a new tab");
    write_address(&mut page, "5173");
    ready(&mut page, "tab-2", "", "");
    page.right_click("tabs/tab/tab-1").expect("the menu");
    let titles: Vec<String> = page
        .menu()
        .expect("a menu")
        .entries
        .iter()
        .filter_map(|entry| match entry {
            MenuEntry::Item { title, .. } => Some(title.clone()),
            _ => None,
        })
        .collect();
    assert_eq!(
        titles,
        [
            "Reload",
            "Duplicate Tab",
            "Copy Address",
            "Close Other Tabs",
            "Close Tabs to the Right"
        ]
    );
    page.press("escape").expect("closed");
    // Tab 2 is in front. Moving a tab left and right is the drag's: ⌃⇧PgUp and ⌃⇧PgDn.
    assert!(x_of(&page, "tab-1") < x_of(&page, "tab-2"));
    page.press("ctrl+shift+page_up").expect("left");
    assert!(x_of(&page, "tab-2") < x_of(&page, "tab-1"));
    page.press("ctrl+shift+page_down").expect("right");
    assert!(x_of(&page, "tab-1") < x_of(&page, "tab-2"));
    // Duplicate Tab, Close Other Tabs and Close Tabs to the Right are in the palette.
    from_the_palette(&mut page, "duplicate");
    ready(&mut page, "tab-3", "", "");
    assert!(
        went_to(&page, "tab-3", "http://localhost:5173/"),
        "{:?}",
        asks(&page)
    );
    // Tab 3 is the copy, after tab 2: close what is to the right of tab 1.
    page.press("ctrl+1").expect("tab one");
    from_the_palette(&mut page, "close tabs to the right");
    assert!(
        page.bounds("tabs/tab/tab-2").is_none() && page.bounds("tabs/tab/tab-3").is_none(),
        "{}",
        said(&page)
    );
    // And with only one tab left, there is nothing to move or to close.
    key(&mut page, "f1");
    page.advance(0.3).expect("drawn");
    assert!(
        !page.says("Move Tab") && !page.says("Close Other Tabs") && !page.says("to the Right"),
        "{}",
        said(&page)
    );
    page.press("escape").expect("closed");
    page.press("ctrl+t").expect("a new tab");
    write_address(&mut page, "8080");
    ready(&mut page, "tab-4", "", "");
    from_the_palette(&mut page, "close other");
    assert!(page.bounds("tabs/tab/tab-1").is_none() && page.bounds("tabs/tab/tab-4").is_some());
}

#[test]
#[ignore = "opens the kit's interpreter: make test-page"]
fn the_menu_of_a_tab_duplicates_it_and_a_tab_dragged_is_put_in_front_of_another() {
    let (_stand, _session, mut page) = at_a_page();
    page.right_click("tabs/tab/tab-1").expect("the menu");
    let menu = page.menu().expect("a menu").entries.len();
    assert_eq!(
        menu, 6,
        "Reload, Duplicate, Copy Address, a rule, and two to close"
    );
    page.pick_titled("Duplicate Tab").expect("duplicate");
    ready(&mut page, "tab-2", "", "");
    assert!(
        went_to(&page, "tab-2", "http://localhost:3000/"),
        "{:?}",
        asks(&page)
    );
    assert_eq!(keyboard(&page), format!("{:?}", Id::named("tab-2")));
    // The copy is the second tab, after the one it is of.
    let first = page.bounds("tabs/tab/tab-1").expect("tab 1").x;
    let second = page.bounds("tabs/tab/tab-2").expect("tab 2").x;
    assert!(first < second);
    // Copy Address is the pasteboard's.
    page.right_click("tabs/tab/tab-1").expect("the menu");
    page.pick_titled("Copy Address").expect("copied");
    assert_eq!(page.pasteboard(), Some("http://localhost:3000/"));
    // Dragged onto the other, the first goes behind it.
    tell(&mut page, "tab-2", |state| {
        state.url = "http://localhost:3000/".to_owned();
        state.title = "Copy".to_owned();
    });
    page.drag("tabs/tab/tab-1", "tabs/tab/tab-2")
        .expect("dragged");
    let first = page.bounds("tabs/tab/tab-1").expect("tab 1").x;
    let second = page.bounds("tabs/tab/tab-2").expect("tab 2").x;
    assert!(second < first, "{second} {first}");
}

#[test]
#[ignore = "opens the kit's interpreter: make test-page"]
fn the_suggestions_under_the_address_field_of_a_page_are_chosen_by_the_arrows_and_by_a_click() {
    // The arrows and Enter.
    let (_stand, _session, mut page) = at_a_page();
    page.press("cmd+l").expect("address");
    page.fill("address/field", "51").expect("typed");
    page.advance(0.2).expect("settled");
    assert!(page.says(":5173") && !page.says(":3000"), "{}", said(&page));
    page.press("down").expect("down");
    page.press("enter").expect("enter");
    assert!(
        went_to(&page, "tab-1", "http://localhost:5173/"),
        "{:?}",
        asked_of(&page, "tab-1")
    );
    assert_eq!(keyboard(&page), format!("{:?}", Id::named("tab-1")));
    // A click.
    let (_stand, _session, mut page) = at_a_page();
    page.press("cmd+l").expect("address");
    page.fill("address/field", "51").expect("typed");
    page.advance(0.2).expect("settled");
    page.click("row/port:5173").expect("a click on the row");
    assert!(
        went_to(&page, "tab-1", "http://localhost:5173/"),
        "{:?}",
        asked_of(&page, "tab-1")
    );
    assert_eq!(keyboard(&page), format!("{:?}", Id::named("tab-1")));
    // And on a blank tab, where the rows stand in the room.
    let (_stand, _session, mut page) = open(WIDE);
    page.fill("address/field", "51").expect("typed");
    page.advance(0.2).expect("settled");
    page.click("row/port:5173").expect("a click on the row");
    ready(&mut page, "tab-1", "", "");
    assert!(
        went_to(&page, "tab-1", "http://localhost:5173/"),
        "{:?}",
        asked_of(&page, "tab-1")
    );
}

/// Where the middle of the element named `name` is, the host's points.
fn middle_of(page: &Page, name: &str) -> Point {
    let rect = page.bounds(name).expect("the element is on show");
    Point::new(rect.x + rect.w / 2.0, rect.y + rect.h / 2.0)
}

/// The host takes the keyboard out of the field, and a frame is drawn for it: what a press on the
/// page does before the press itself is told (the headless click gives both at once).
fn the_keyboard_leaves_the_field(page: &mut Page) {
    page.page_mut().focus(None);
    page.settle().expect("settled");
}

#[test]
#[ignore = "opens the kit's interpreter: make test-page"]
fn a_click_on_a_suggestion_goes_there_before_or_after_the_keyboard_leaves_the_field() {
    // The keyboard leaves the field, a frame is drawn, and then the press is on the row.
    let (_stand, _session, mut page) = at_a_page();
    page.press("cmd+l").expect("address");
    page.fill("address/field", "51").expect("typed");
    page.advance(0.2).expect("settled");
    let row = middle_of(&page, "row/port:5173");
    the_keyboard_leaves_the_field(&mut page);
    assert!(
        page.says(":5173"),
        "the card waits for the press: {}",
        said(&page)
    );
    page.click_at(row).expect("a click where the row is");
    assert!(
        went_to(&page, "tab-1", "http://localhost:5173/"),
        "{:?}",
        asked_of(&page, "tab-1")
    );
    assert_eq!(keyboard(&page), format!("{:?}", Id::named("tab-1")));
    page.advance(0.1).expect("the field filled");
    assert!(!page.says(":5173"), "{}", said(&page));
    assert_eq!(page.field("address/field"), Some("localhost:5173"));

    // The same on a blank tab, where the rows stand in the room and what is not typed narrows them
    // the other way: the press is where the narrowed row was.
    let (_stand, _session, mut page) = open(WIDE);
    page.fill("address/field", "51").expect("typed");
    page.advance(0.2).expect("settled");
    let row = middle_of(&page, "row/port:5173");
    the_keyboard_leaves_the_field(&mut page);
    page.click_at(row).expect("a click where the row is");
    ready(&mut page, "tab-1", "", "");
    assert!(
        went_to(&page, "tab-1", "http://localhost:5173/"),
        "{:?}",
        asked_of(&page, "tab-1")
    );

    // The press first, and the keyboard leaves after it.
    let (_stand, _session, mut page) = at_a_page();
    page.press("cmd+l").expect("address");
    page.fill("address/field", "51").expect("typed");
    page.advance(0.2).expect("settled");
    page.click("row/port:5173").expect("a click on the row");
    the_keyboard_leaves_the_field(&mut page);
    assert!(
        went_to(&page, "tab-1", "http://localhost:5173/"),
        "{:?}",
        asked_of(&page, "tab-1")
    );
    page.advance(0.1).expect("the field filled");
    assert!(!page.says(":5173"), "{}", said(&page));
    assert_eq!(page.field("address/field"), Some("localhost:5173"));
}

#[test]
#[ignore = "opens the kit's interpreter: make test-page"]
fn the_suggestions_do_not_wait_when_the_page_itself_takes_the_keyboard_to_another_tab() {
    let (_stand, _session, mut page) = at_a_page();
    page.press("ctrl+t").expect("a new tab");
    write_address(&mut page, "5173");
    ready(&mut page, "tab-2", "", "");
    tell(&mut page, "tab-2", |state| {
        state.url = "http://localhost:5173/".to_owned();
        state.title = "Vite".to_owned();
    });
    page.press("cmd+l").expect("address");
    page.fill("address/field", "30").expect("typed");
    page.advance(0.2).expect("settled");
    assert!(page.says(":3000"), "{}", said(&page));
    // ⌃1 brings the first tab in front: what was written goes with the keyboard, and no press is coming.
    page.press("ctrl+1").expect("tab one");
    assert!(!page.says(":3000"), "{}", said(&page));
}

/// A page with tab 1 at localhost:3000, "51" written in the address field, its suggestions in a card, and the
/// keyboard let go of the field by the host (what a press on the page does before the press is told).
fn with_the_keyboard_let_go_of_the_field() -> (Arc<Stand>, Arc<Session>, Page) {
    let (stand, session, mut page) = at_a_page();
    page.press("cmd+l").expect("address");
    page.fill("address/field", "51").expect("typed");
    page.advance(0.2).expect("settled");
    the_keyboard_leaves_the_field(&mut page);
    assert!(page.says(":5173"), "the card waits: {}", said(&page));
    (stand, session, page)
}

#[test]
#[ignore = "opens the kit's interpreter: make test-page"]
fn the_suggestions_the_keyboard_let_go_of_stay_for_a_press_and_a_press_elsewhere_closes_them_at_once()
 {
    // What the browser says meanwhile (it loads, a title comes) does not close them.
    let (_stand, _session, mut page) = with_the_keyboard_let_go_of_the_field();
    tell(&mut page, "tab-1", |state| {
        state.url = "http://localhost:3000/".to_owned();
        state.title = "App again".to_owned();
    });
    assert!(page.says(":5173"), "{}", said(&page));

    // A press on the page's own parts that is not on a row: they close in the frame of the press.
    let (_stand, _session, mut page) = with_the_keyboard_let_go_of_the_field();
    page.click_at(Point::new(1050.0, 12.0))
        .expect("a click in the strip of tabs");
    assert!(!page.says(":5173"), "{}", said(&page));
    assert!(
        !went_to(&page, "tab-1", "http://localhost:5173/"),
        "{:?}",
        asked_of(&page, "tab-1")
    );
    page.advance(0.1).expect("the field filled");
    assert_eq!(page.field("address/field"), Some("localhost:3000"));

    // A press on the browser's room is the browser's and the page is told only that the keyboard is its.
    let (_stand, _session, mut page) = with_the_keyboard_let_go_of_the_field();
    page.click_at(Point::new(700.0, 600.0))
        .expect("a click in the browser");
    assert!(!page.says(":5173"), "{}", said(&page));
    assert_eq!(keyboard(&page), format!("{:?}", Id::named("tab-1")));
    page.advance(0.1).expect("the field filled");
    assert_eq!(page.field("address/field"), Some("localhost:3000"));

    // The keyboard going to a browser by itself does the same.
    let (_stand, _session, mut page) = with_the_keyboard_let_go_of_the_field();
    page.page_mut().focus(Some(Id::named("tab-1")));
    page.settle().expect("settled");
    assert!(!page.says(":5173"), "{}", said(&page));
}

#[test]
#[ignore = "opens the kit's interpreter: make test-page"]
fn esc_and_enter_and_a_change_of_tab_close_the_suggestions_the_keyboard_let_go_of() {
    // The keyboard is the page's now, so the key is told to the page (the headless host still holds the
    // field it let go of as the keyboard's). Esc ends what was written; Enter, as in the field, goes to it.
    for key in [Key::Escape, Key::Enter] {
        let (_stand, _session, mut page) = with_the_keyboard_let_go_of_the_field();
        page.page_mut()
            .key(pencere_view::Press::new(key, Mods::default()));
        page.settle().expect("settled");
        assert!(!page.says(":5173"), "{key:?}: {}", said(&page));
        assert_eq!(keyboard(&page), format!("{:?}", Id::named("tab-1")));
        assert!(
            !went_to(&page, "tab-1", "http://localhost:5173/"),
            "{key:?}: {:?}",
            asked_of(&page, "tab-1")
        );
        if key == Key::Escape {
            page.advance(0.1).expect("the field filled");
            assert_eq!(page.field("address/field"), Some("localhost:3000"));
        }
    }
    // A change of tab ends it too.
    let (_stand, _session, mut page) = at_a_page();
    page.press("ctrl+t").expect("a new tab");
    write_address(&mut page, "5173");
    ready(&mut page, "tab-2", "", "");
    tell(&mut page, "tab-2", |state| {
        state.url = "http://localhost:5173/".to_owned();
        state.title = "Vite".to_owned();
    });
    page.press("cmd+l").expect("address");
    page.fill("address/field", "30").expect("typed");
    page.advance(0.2).expect("settled");
    the_keyboard_leaves_the_field(&mut page);
    assert!(page.says(":3000"), "{}", said(&page));
    page.press("ctrl+1").expect("tab one");
    assert!(!page.says(":3000"), "{}", said(&page));
}

#[test]
#[ignore = "opens the kit's interpreter: make test-page"]
fn on_a_keyboard_that_is_not_a_macs_control_is_what_command_is() {
    let stand = Stand::with(&[(3000, "node")]);
    let session = session_over(stand, History::memory(), Some("3000"));
    let mut page =
        open_keyed(&session, WIDE, None, true, Some(KeyConvention::Linux)).expect("opens");
    ready(&mut page, "tab-1", "", "");
    tell(&mut page, "tab-1", |state| {
        state.url = "http://localhost:3000/".to_owned();
        state.title = "App".to_owned();
    });
    page.advance(0.2).expect("settled");
    page.press("ctrl+l").expect("address");
    assert!(
        matches!(page.focus(), Focus::Field(_)),
        "{:?}",
        page.focus()
    );
    page.press("ctrl+t").expect("a new tab");
    assert!(page.says("Ports"), "{}", said(&page));
    page.press("ctrl+1").expect("tab one");
    page.press("ctrl+w").expect("close");
    page.press("ctrl+shift+t").expect("reopen");
    ready(&mut page, "tab-3", "", "");
    assert!(
        went_to(&page, "tab-3", "http://localhost:3000/"),
        "{:?}",
        asks(&page)
    );
}

/// No key of the table is a shift with a mark or a digit (`rules/penler.md`: the host gives the page the
/// character the shift made, which the kit does not match to a written `shift+.`): `cmd+?` is the way.
#[test]
fn no_key_of_the_command_table_is_a_shift_with_a_mark_or_a_digit() {
    let table = include_str!("../view/parts/commands.lua");
    for line in table.lines().filter(|line| line.contains("keys = \"")) {
        let keys = line
            .split("keys = \"")
            .nth(1)
            .and_then(|rest| rest.split('"').next())
            .unwrap_or("");
        let last = keys.rsplit('+').next().unwrap_or("");
        let shifted = keys.split('+').any(|part| part == "shift");
        let plain = last.chars().count() == 1 && last.chars().all(|c| c.is_ascii_lowercase());
        assert!(
            !shifted || plain || last.len() > 1,
            "{keys}: a shift with a mark or a digit"
        );
        assert!(
            !shifted || plain || last.chars().all(|c| c.is_ascii_alphabetic() || c == '_'),
            "{keys}"
        );
    }
}

/// What a page asks of its browsers in a timer reaches the host as it does in the answer to a key: the page
/// goes to a server it found listening (`browse.lua`, `watch`) by it.
#[test]
#[ignore = "opens the kit's interpreter: make test-page"]
fn a_browsers_ask_in_a_timer_reaches_the_host_as_one_in_the_answer_to_a_key_does() {
    use pencere_view::{Key, Mods};
    let source = r#"
return {
	render = function()
		return pencere.div():child(pencere.browser("web"))
	end,
	handle = function(event)
		if event.type == "key" and event.key == "y" then
			pencere.time.after(0.1, function()
				pencere.tell_browser("web", { go = "https://timer.example/" })
			end)
			return true
		elseif event.type == "key" then
			pencere.tell_browser("web", { go = "https://key.example/" })
		end
	end,
}
"#;
    let mut page = Headless::script(source)
        .size(800.0, 600.0)
        .open()
        .expect("opens");
    page.key(pencere_view::Press::new(
        Key::Character('y'),
        Mods::default(),
    ))
    .expect("arms");
    page.advance(0.5).expect("the timer runs");
    assert_eq!(
        page.browser_asks()
            .iter()
            .map(|(_, ask)| ask.clone())
            .collect::<Vec<_>>(),
        [BrowserAsk::Go("https://timer.example/".to_owned())]
    );
    page.key(pencere_view::Press::new(
        Key::Character('x'),
        Mods::default(),
    ))
    .expect("key");
    assert_eq!(page.browser_asks().len(), 2, "{:?}", page.browser_asks());
}

/// Asks of a browser made in one answer go once each and in the order they were decided, wherever in the
/// page each was asked, and so do the asks of two browsers.
#[test]
#[ignore = "opens the kit's interpreter: make test-page"]
fn asks_of_one_answer_go_once_each_and_in_order() {
    use pencere_drive::headless::Files;
    use pencere_view::{Key, Mods};
    let dir = tempfile::tempdir().expect("a directory");
    std::fs::create_dir_all(dir.path().join("lib")).expect("lib");
    std::fs::copy(
        concat!(env!("CARGO_MANIFEST_DIR"), "/src/view/lib/kit.lua"),
        dir.path().join("lib/kit.lua"),
    )
    .expect("the page's kit module");
    std::fs::write(
        dir.path().join("page.lua"),
        r#"
local kit = require("./lib/kit")
local b = kit.b
return {
	render = function()
		return b.div():child(b.browser("web")):child(b.browser("other"))
	end,
	handle = function(event)
		if event.type == "key" then
			b.tell_browser("web", { go = "https://a.test/" })
			b.tell_browser("web", { { command = "reload", cache = true } })
			b.tell_browser("other", { { zoom = 1.5 } })
			b.tell_browser("web", { zoom = 2 })
			return kit.ended(true)
		end
	end,
}
"#,
    )
    .expect("the test page");
    let mut page = Headless::bundle(Files::dir(dir.path()), "page.lua")
        .size(800.0, 600.0)
        .open()
        .expect("opens");
    page.key(pencere_view::Press::new(
        Key::Character('x'),
        Mods::default(),
    ))
    .expect("key");
    let of = |name: &str| -> Vec<BrowserAsk> {
        page.browser_asks()
            .iter()
            .filter(|(id, _)| *id == Id::named(name))
            .map(|(_, ask)| ask.clone())
            .collect()
    };
    assert_eq!(
        of("web"),
        [
            BrowserAsk::Go("https://a.test/".to_owned()),
            BrowserAsk::Reload { cache: true },
            BrowserAsk::Zoom(2.0),
        ]
    );
    assert_eq!(of("other"), [BrowserAsk::Zoom(1.5)]);
}

#[test]
#[ignore = "opens the kit's interpreter: make test-page"]
fn the_palette_opened_again_starts_empty_whatever_was_written_in_it_before() {
    let (_stand, _session, mut page) = at_a_page();
    for round in 0..3 {
        key(&mut page, "f1");
        page.advance(0.3).expect("drawn");
        assert_eq!(
            page.field("palette/input/field").unwrap_or(""),
            "",
            "round {round}"
        );
        page.type_text("dup").expect("typed");
        page.advance(0.2).expect("settled");
        // The match is drawn in two pieces ("Dup", "licate Tab"); nothing else is found by it.
        assert!(
            page.says("licate Tab") && !page.says("Reload"),
            "round {round}: {}",
            said(&page)
        );
        page.press("escape").expect("closed");
        page.advance(0.2).expect("settled");
    }
}

#[test]
#[ignore = "opens the kit's interpreter: make test-page"]
fn a_click_in_the_address_field_gives_the_whole_address_selected_as_the_key_for_it_does() {
    let (_stand, _session, mut page) = at_a_page();
    assert_eq!(page.field("address/field"), Some("localhost:3000"));
    page.click("address/field").expect("a click in the field");
    page.advance(0.1).expect("filled");
    assert_eq!(page.field("address/field"), Some("http://localhost:3000/"));
    assert_eq!(page.field_selection("address/field"), Some(0..22));
}
