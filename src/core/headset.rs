//! Some wireless headsets stay listed as an output while they're switched
//! off, because their USB dongle stays plugged in. For the models listed
//! here, Fader asks the dongle whether the headset is on, so Follow
//! headphones can treat switching it off as unplugging it.
//!
//! Only a status question is ever sent: nothing that changes the headset's
//! settings. The dongle is opened shared, so SteelSeries GG and the like
//! keep working alongside.

use crate::core::devices::{headphones_score, DeviceInfo};
use std::collections::HashMap;
use std::sync::{Arc, Condvar, Mutex};
use std::thread;
use std::time::{Duration, Instant};

/// A USB vendor and product id.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct UsbId {
    pub vendor: u16,
    pub product: u16,
}

/// Whether the headset itself is on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Power {
    On,
    Off,
}

/// A headset whose dongle can say whether it's on.
#[derive(Debug)]
pub struct Model {
    pub name: &'static str,
    pub vendor: u16,
    pub products: &'static [u16],
    /// The USB interface that answers, and its HID usage.
    pub interface: u8,
    pub usage_page: u16,
    pub usage: u16,
    /// The status question, without a report id.
    pub request: &'static [u8],
    /// How long the dongle's reports are, without a report id.
    pub report_len: usize,
    /// Pieces of the names its outputs go by, in lower case, for when the
    /// system doesn't say which USB device an output belongs to.
    pub output_names: &'static [&'static str],
    /// What a reply (without a report id) says. None for a reply to
    /// something else, or one that can't be read.
    pub read: fn(&[u8]) -> Option<Power>,
}

impl Model {
    pub fn makes(&self, id: UsbId) -> bool {
        id.vendor == self.vendor && self.products.contains(&id.product)
    }

    fn named_in(&self, output: &str) -> bool {
        let output = output.to_lowercase();
        self.output_names.iter().any(|n| output.contains(n))
    }
}

/// The headsets Fader knows how to ask. Adding one takes its USB ids, the
/// interface and usage that answer, the question and how to read the reply.
pub static MODELS: &[Model] = &[Model {
    name: "Arctis Nova 5",
    vendor: 0x1038,
    // The Nova 5's dongle and the Nova 5X's.
    products: &[0x2232, 0x2253],
    interface: 3,
    usage_page: 0xffc0,
    usage: 0x01,
    request: &[0xb0],
    report_len: 64,
    output_names: &["arctis nova 5"],
    read: arctis_nova_status,
}];

/// The Nova's status reply starts with the question it answers, 0xb0.
/// The next byte is 0x02 while the headset is off or out of range. (Its
/// chat mix reply looks fine even when the headset is off, so that one
/// isn't used.)
fn arctis_nova_status(reply: &[u8]) -> Option<Power> {
    if reply.len() < 16 || reply[0] != 0xb0 {
        return None;
    }
    Some(if reply[1] == 0x02 {
        Power::Off
    } else {
        Power::On
    })
}

/// The model an output belongs to: by its USB ids when the system gives
/// them, else by its name.
pub fn model_of(name: &str, usb: Option<UsbId>) -> Option<&'static Model> {
    match usb {
        Some(id) => MODELS.iter().find(|m| m.makes(id)),
        None => MODELS.iter().find(|m| m.named_in(name)),
    }
}

/// The USB ids in a Windows device path or hardware id, such as
/// `USB\VID_1038&PID_2232&MI_00\...`, in any case.
pub fn usb_id_in(text: &str) -> Option<UsbId> {
    let text = text.to_ascii_lowercase();
    let hex_after = |tag: &str| {
        let at = text.find(tag)? + tag.len();
        u16::from_str_radix(text.get(at..at + 4)?, 16).ok()
    };
    Some(UsbId {
        vendor: hex_after("vid_")?,
        product: hex_after("pid_")?,
    })
}

/// Follow headphones' view of the outputs.
#[derive(Debug, Default)]
pub struct Following {
    /// The outputs that count as there: a known headset reading off doesn't.
    pub present: Vec<DeviceInfo>,
    /// The outputs of known headsets.
    pub headsets: Vec<String>,
    /// Headsets back in `present` only because their dongle stopped
    /// answering while they read off: there all along, not plugged in.
    pub quiet: Vec<String>,
    /// Headsets switched on after their dongle had gone quiet: newly
    /// there, though they never left the list.
    pub woke: Vec<String>,
}

/// Sorts the outputs for Follow headphones, and tells the watch which
/// models to ask about.
pub fn for_following(
    watch: &mut HeadsetWatch,
    outputs: Vec<(DeviceInfo, Option<UsbId>)>,
) -> Following {
    let mut wanted: Vec<&'static str> = Vec::new();
    let mut f = Following::default();
    let woke = watch.take_woke();
    for (device, usb) in outputs {
        if let Some(model) = model_of(&device.name, usb) {
            if !wanted.contains(&model.name) {
                wanted.push(model.name);
            }
            f.headsets.push(device.id.clone());
            if woke.contains(&model.name) {
                f.woke.push(device.id.clone());
            }
            match watch.power(model.name) {
                Some(Power::Off) => continue,
                None if watch.went_quiet(model.name) => f.quiet.push(device.id.clone()),
                _ => {}
            }
        }
        f.present.push(device);
    }
    watch.want(wanted);
    f
}

/// How much an output is headphones: by its name, and a known headset
/// always counts.
pub fn phones_score(headsets: &[String], d: &DeviceInfo) -> u8 {
    let by_name = headphones_score(&d.name);
    // Only a name that says nothing is lifted, so a chat output still
    // loses to the game output.
    if headsets.contains(&d.id) && by_name == 0 {
        2
    } else {
        by_name
    }
}

/// An open dongle that can be asked for its status.
pub trait Dongle: Send {
    /// Sends the model's question and returns the first reply that answers
    /// it, without a report id, or else the last other reply, for the log.
    /// `Ok(None)` when nothing came back in time.
    fn ask(&mut self, model: &Model) -> Result<Option<Vec<u8>>, String>;
}

/// Opens a model's dongle, if one is plugged in.
pub type Opener = fn(&Model) -> Result<Option<Box<dyn Dongle>>, String>;

/// Readings turn into a state only after two in a row agree, so one odd
/// reply doesn't switch outputs. A failed or unreadable read changes
/// nothing, and a run of them forgets the state, so a headset that can't
/// be asked is never kept off.
#[derive(Debug, Default)]
pub struct Reading {
    last: Option<Power>,
    streak: u8,
    misses: u8,
    pub settled: Option<Power>,
}

const AGREE: u8 = 2;
const FORGET_AFTER: u8 = 5;

impl Reading {
    /// Takes one read. Returns the new state when it changes.
    pub fn see(&mut self, read: Option<Power>) -> Option<Option<Power>> {
        let before = self.settled;
        match read {
            None => {
                self.misses = self.misses.saturating_add(1);
                if self.misses >= FORGET_AFTER {
                    self.settled = None;
                    self.last = None;
                    self.streak = 0;
                }
            }
            Some(p) => {
                self.misses = 0;
                self.streak = if self.last == Some(p) {
                    self.streak.saturating_add(1)
                } else {
                    1
                };
                self.last = Some(p);
                if self.streak >= AGREE {
                    self.settled = Some(p);
                }
            }
        }
        (self.settled != before).then_some(self.settled)
    }
}

/// How often the dongle is asked, and how often an absent one is looked for.
const ASK_EVERY: Duration = Duration::from_secs(3);
const LOOK_EVERY: Duration = Duration::from_secs(15);

#[derive(Default)]
struct Shared {
    /// The models to watch right now: Follow headphones is on and one of
    /// their outputs is listed. Empty means the thread sleeps.
    wanted: Vec<&'static str>,
    power: HashMap<&'static str, Power>,
    /// Models whose dongle stopped answering while the headset read off.
    quiet: Vec<&'static str>,
    /// Models that read on again after being quiet: switched on, so their
    /// outputs count as plugged in once more.
    woke: Vec<&'static str>,
    /// Goes up each time `wanted` changes, so a read begun before that
    /// isn't stored after it.
    generation: u64,
    log: Vec<String>,
}

/// Asks the dongles of the models in use, on a thread of its own so a slow
/// reply never holds up the window.
pub struct HeadsetWatch {
    shared: Arc<(Mutex<Shared>, Condvar)>,
    open: Opener,
    started: bool,
}

impl HeadsetWatch {
    pub fn new(open: Opener) -> Self {
        HeadsetWatch {
            shared: Arc::default(),
            open,
            started: false,
        }
    }

    /// Says which models to watch, starting the thread the first time one
    /// is wanted. Watching none puts it to sleep.
    pub fn want(&mut self, models: Vec<&'static str>) {
        let (lock, wake) = &*self.shared;
        {
            let mut s = lock.lock().unwrap_or_else(|e| e.into_inner());
            if s.wanted == models {
                return;
            }
            // A model dropped and wanted again starts from fresh reads.
            s.power.retain(|m, _| models.contains(m));
            s.quiet.retain(|m| models.contains(m));
            s.generation += 1;
            s.wanted = models;
            if self.started || s.wanted.is_empty() {
                drop(s);
                wake.notify_all();
                return;
            }
        }
        let shared = Arc::clone(&self.shared);
        let open = self.open;
        match thread::Builder::new()
            .name("headset".into())
            .spawn(move || watch(shared, open))
        {
            Ok(_) => self.started = true,
            Err(e) => {
                let mut s = lock.lock().unwrap_or_else(|e| e.into_inner());
                s.log.push(format!(
                    "Couldn't start asking headsets whether they're on: {e}"
                ));
                // Tried again at the next look.
                s.wanted.clear();
            }
        }
    }

    /// Models switched on since the last call after their dongle went quiet.
    fn take_woke(&self) -> Vec<&'static str> {
        let mut s = self.shared.0.lock().unwrap_or_else(|e| e.into_inner());
        std::mem::take(&mut s.woke)
    }

    /// Whether the model's dongle stopped answering while it read off.
    fn went_quiet(&self, model: &str) -> bool {
        let s = self.shared.0.lock().unwrap_or_else(|e| e.into_inner());
        s.quiet.contains(&model)
    }

    /// Whether the model's headset is on, once two reads agree.
    pub fn power(&self, model: &str) -> Option<Power> {
        let s = self.shared.0.lock().unwrap_or_else(|e| e.into_inner());
        s.power.get(model).copied()
    }

    /// Log lines since the last call.
    pub fn take_log(&self) -> Vec<String> {
        let mut s = self.shared.0.lock().unwrap_or_else(|e| e.into_inner());
        std::mem::take(&mut s.log)
    }
}

struct Watched {
    dongle: Option<Box<dyn Dongle>>,
    looked: Option<Instant>,
    reading: Reading,
    /// The last read's decision and reply, to log only what's new.
    last_said: String,
    /// The last error, logged once until it changes.
    last_error: String,
}

fn watch(shared: Arc<(Mutex<Shared>, Condvar)>, open: Opener) {
    let (lock, wake) = &*shared;
    let mut watched: HashMap<&'static str, Watched> = HashMap::new();
    let mut seen_generation = u64::MAX;
    loop {
        let (wanted, generation) = {
            let mut s = lock.lock().unwrap_or_else(|e| e.into_inner());
            while s.wanted.is_empty() {
                // Nothing to watch: close the dongles and sleep until asked.
                watched.clear();
                s = wake.wait(s).unwrap_or_else(|e| e.into_inner());
            }
            if s.generation != seen_generation {
                seen_generation = s.generation;
                let wanted = &s.wanted;
                watched.retain(|m, _| wanted.contains(m));
                // A model whose state `want` dropped reads from scratch.
                for (m, w) in &mut watched {
                    if !s.power.contains_key(m) {
                        w.reading = Reading::default();
                    }
                }
            }
            (s.wanted.clone(), s.generation)
        };
        let mut lines = Vec::new();
        let mut changes = Vec::new();
        for model in MODELS.iter().filter(|m| wanted.contains(&m.name)) {
            let w = watched.entry(model.name).or_insert_with(|| Watched {
                dongle: None,
                looked: None,
                reading: Reading::default(),
                last_said: String::new(),
                last_error: String::new(),
            });
            if let Some(change) = ask_once(model, w, open, &mut lines) {
                changes.push((model.name, change));
            }
        }
        {
            let mut s = lock.lock().unwrap_or_else(|e| e.into_inner());
            // Reads begun before `want` changed are left out; the next ones count.
            if s.generation != generation {
                // Dropped as stale, so read again from scratch: otherwise a
                // state already settled would never be reported.
                for (name, _) in &changes {
                    if let Some(w) = watched.get_mut(name) {
                        w.reading = Reading::default();
                    }
                }
            } else {
                for (name, change) in changes {
                    let was_off = s.power.get(name) == Some(&Power::Off);
                    let was_quiet = s.quiet.contains(&name);
                    s.quiet.retain(|m| *m != name);
                    match change {
                        Some(p) => {
                            if was_quiet && p == Power::On {
                                s.woke.push(name);
                            }
                            s.power.insert(name, p);
                        }
                        None => {
                            s.power.remove(name);
                            if was_off {
                                s.quiet.push(name);
                            }
                        }
                    }
                }
            }
            s.log.extend(lines);
            // Sleeps between questions, waking early if what's wanted changes.
            let _ = wake.wait_timeout(s, ASK_EVERY);
        }
    }
}

/// One question to one model's dongle, opening it first if need be.
/// Returns the new state when it changes.
fn ask_once(
    model: &Model,
    w: &mut Watched,
    open: Opener,
    lines: &mut Vec<String>,
) -> Option<Option<Power>> {
    let error = |w: &mut Watched, e: String, lines: &mut Vec<String>| {
        if e != w.last_error {
            lines.push(format!("{}: {e}", model.name));
            w.last_error = e;
        }
    };
    if w.dongle.is_none() {
        // Without a dongle to ask, every turn is a miss, so a headset last
        // read as off isn't kept off.
        if w.looked.is_some_and(|t| t.elapsed() < LOOK_EVERY) {
            return w.reading.see(None);
        }
        w.looked = Some(Instant::now());
        match open(model) {
            Ok(Some(d)) => {
                lines.push(format!(
                    "{}: asking its dongle whether the headset is on",
                    model.name
                ));
                w.dongle = Some(d);
                w.last_error.clear();
            }
            Ok(None) => {
                error(w, "its dongle's status interface isn't there".into(), lines);
                return w.reading.see(None);
            }
            Err(e) => {
                error(w, e, lines);
                return w.reading.see(None);
            }
        }
    }
    let dongle = w.dongle.as_mut()?;
    let (read, said) = match dongle.ask(model) {
        Ok(Some(reply)) => {
            let read = (model.read)(&reply);
            let what = match read {
                Some(Power::On) => "on",
                Some(Power::Off) => "off",
                None => "a reply Fader can't read",
            };
            (read, format!("reads {what} ({})", hex(&reply)))
        }
        Ok(None) => (None, "no answer in time, so unknown".to_string()),
        Err(e) => {
            // Unplugged, or taken away: look for it again later.
            w.dongle = None;
            error(w, format!("{e}, so unknown"), lines);
            (None, String::new())
        }
    };
    if !said.is_empty() && said != w.last_said {
        lines.push(format!("{}: {said}", model.name));
        w.last_said = said;
    }
    let change = w.reading.see(read);
    if let Some(now) = change {
        lines.push(format!(
            "{}: Follow headphones now treats the headset as {}",
            model.name,
            match now {
                Some(Power::On) => "on",
                Some(Power::Off) => "off (like unplugged)",
                None => "on, since its dongle isn't answering",
            }
        ));
    }
    change
}

/// The first bytes of a reply, for the log.
fn hex(bytes: &[u8]) -> String {
    bytes
        .iter()
        .take(8)
        .map(|b| format!("{b:02x}"))
        .collect::<Vec<_>>()
        .join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn reply(first: u8, status: u8) -> Vec<u8> {
        let mut r = vec![0u8; 64];
        r[0] = first;
        r[1] = status;
        r[3] = 80;
        r
    }

    #[test]
    fn the_nova_says_off_only_in_its_status_reply() {
        let read = MODELS[0].read;
        assert_eq!(read(&reply(0xb0, 0x02)), Some(Power::Off));
        assert_eq!(read(&reply(0xb0, 0x03)), Some(Power::On));
        assert_eq!(read(&reply(0x45, 0x02)), None, "a reply to something else");
        assert_eq!(read(&[0xb0, 0x02]), None, "too short to trust");
    }

    #[test]
    fn outputs_are_matched_by_usb_id_then_by_name() {
        let nova = UsbId {
            vendor: 0x1038,
            product: 0x2232,
        };
        let other = UsbId {
            vendor: 0x1038,
            product: 0x1234,
        };
        assert!(model_of("Speakers (USB Audio)", Some(nova)).is_some());
        assert!(model_of("Speakers (Arctis Nova 5)", Some(other)).is_none());
        assert!(model_of("Speakers (SteelSeries Arctis Nova 5)", None).is_some());
        assert!(model_of("Headphones (Arctis Nova 7)", None).is_none());
        assert!(model_of("Speakers (Realtek Audio)", None).is_none());
    }

    #[test]
    fn usb_ids_are_read_from_windows_ids() {
        let nova = Some(UsbId {
            vendor: 0x1038,
            product: 0x2232,
        });
        assert_eq!(
            usb_id_in(r"{1}.USB\VID_1038&PID_2232&MI_00\7&2B7AE6E&0&0000"),
            nova
        );
        assert_eq!(
            usb_id_in(r"\\?\hid#vid_1038&pid_2232&mi_03#8&1f&0&0000#{4d1e55b2}"),
            nova
        );
        assert_eq!(usb_id_in(r"HDAUDIO\FUNC_01&VEN_10EC&DEV_0897"), None);
        assert_eq!(usb_id_in("vid_10"), None);
    }

    #[test]
    fn two_reads_must_agree_and_misses_never_keep_it_off() {
        let mut r = Reading::default();
        assert_eq!(r.see(Some(Power::Off)), None, "one read isn't enough");
        assert_eq!(r.see(Some(Power::Off)), Some(Some(Power::Off)));
        assert_eq!(r.see(Some(Power::On)), None, "one odd read");
        assert_eq!(r.see(Some(Power::Off)), None);
        assert_eq!(r.see(None), None, "a failed read changes nothing");
        assert_eq!(r.see(Some(Power::On)), None);
        assert_eq!(r.see(Some(Power::On)), Some(Some(Power::On)));
        assert_eq!(r.see(Some(Power::Off)), None);
        assert_eq!(r.see(Some(Power::Off)), Some(Some(Power::Off)));
        for _ in 0..FORGET_AFTER - 1 {
            assert_eq!(r.see(None), None);
        }
        assert_eq!(r.see(None), Some(None), "too many misses: unknown again");
    }

    #[test]
    fn a_headset_reading_off_is_left_out_of_follow_headphones() {
        fn none(_: &Model) -> Result<Option<Box<dyn Dongle>>, String> {
            Ok(None)
        }
        let out = |id: &str, name: &str| {
            (
                DeviceInfo {
                    id: id.into(),
                    name: name.into(),
                },
                None,
            )
        };
        let outputs = || {
            vec![
                out("spk", "Speakers (Realtek Audio)"),
                out("nova", "Speakers (Arctis Nova 5)"),
            ]
        };
        let mut watch = HeadsetWatch::new(none);
        let Following {
            present, headsets, ..
        } = for_following(&mut watch, outputs());
        assert_eq!(
            (present.len(), headsets.clone()),
            (2, vec!["nova".to_string()])
        );
        assert_eq!(watch.shared.0.lock().unwrap().wanted, vec!["Arctis Nova 5"]);
        assert_eq!(phones_score(&headsets, &present[1]), 2);
        watch
            .shared
            .0
            .lock()
            .unwrap()
            .power
            .insert("Arctis Nova 5", Power::Off);
        let f = for_following(&mut watch, outputs());
        assert_eq!(f.present.len(), 1, "off counts as unplugged");
        // Its dongle went quiet while off: back, but not as plugged in.
        {
            let mut s = watch.shared.0.lock().unwrap();
            s.power.clear();
            s.quiet.push("Arctis Nova 5");
        }
        let f = for_following(&mut watch, outputs());
        assert_eq!((f.present.len(), f.quiet), (2, vec!["nova".to_string()]));
        // Then switched on: it counts as newly there, once.
        {
            let mut s = watch.shared.0.lock().unwrap();
            s.quiet.clear();
            s.power.insert("Arctis Nova 5", Power::On);
            s.woke.push("Arctis Nova 5");
        }
        assert_eq!(
            for_following(&mut watch, outputs()).woke,
            vec!["nova".to_string()]
        );
        assert!(for_following(&mut watch, outputs()).woke.is_empty());
        // A chat output stays below the game output.
        let chat = DeviceInfo {
            id: "nova".into(),
            name: "Headset Earphone (Arctis Nova 5 Chat)".into(),
        };
        assert_eq!(phones_score(&f.headsets, &chat), 1);
        // Without the headset listed, nothing is asked.
        let f = for_following(&mut watch, vec![out("spk", "Speakers")]);
        assert!(f.headsets.is_empty());
        assert!(watch.shared.0.lock().unwrap().wanted.is_empty());
    }

    struct Fake(Vec<Result<Option<Vec<u8>>, String>>);

    impl Dongle for Fake {
        fn ask(&mut self, _: &Model) -> Result<Option<Vec<u8>>, String> {
            if self.0.is_empty() {
                Ok(None)
            } else {
                self.0.remove(0)
            }
        }
    }

    #[test]
    fn asking_logs_each_new_decision() {
        fn open(_: &Model) -> Result<Option<Box<dyn Dongle>>, String> {
            Ok(Some(Box::new(Fake(vec![
                Ok(Some(reply(0xb0, 0x02))),
                Ok(Some(reply(0xb0, 0x02))),
                Ok(Some(reply(0xb0, 0x02))),
                Err("the dongle was unplugged".into()),
            ]))))
        }
        let mut w = Watched {
            dongle: None,
            looked: None,
            reading: Reading::default(),
            last_said: String::new(),
            last_error: String::new(),
        };
        let mut lines = Vec::new();
        let m = &MODELS[0];
        assert_eq!(ask_once(m, &mut w, open, &mut lines), None);
        assert_eq!(
            ask_once(m, &mut w, open, &mut lines),
            Some(Some(Power::Off))
        );
        assert_eq!(ask_once(m, &mut w, open, &mut lines), None);
        assert_eq!(ask_once(m, &mut w, open, &mut lines), None);
        assert!(w.dongle.is_none(), "looked for again later");
        assert_eq!(lines.len(), 4, "{lines:#?}");
        assert!(lines[1].contains("reads off (b0 02 00 50"));
        assert!(lines[2].contains("treats the headset as off"));
        assert!(lines[3].contains("unplugged, so unknown"));
    }
}
