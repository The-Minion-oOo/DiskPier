//! The updater against a server on this PC. Its answers are signed with a throwaway key.

use std::{
    env, fs,
    io::{self, BufRead, BufReader, Write},
    net::{TcpListener, TcpStream},
    path::PathBuf,
    process,
    sync::{
        Arc, Mutex,
        atomic::{AtomicU32, Ordering::Relaxed},
    },
    time::Instant,
};

use serde_json::json;
use tauri::test::{MockRuntime, mock_builder, mock_context, noop_assets};

use super::*;
use crate::clearing::Clearing;

const QUICK: Limits = Limits {
    manifest: 64_000,
    installer: 400_000,
    answer: Duration::from_secs(3),
    silence: Duration::from_secs(1),
    download: Duration::from_secs(20),
};

/// The file that the signatures in `fixtures` are for.
fn setup() -> Vec<u8> {
    let rest = (0..299_998u32).map(|i| ((i * 7 + i / 251) % 256) as u8);
    b"MZ".iter().copied().chain(rest).collect()
}

fn fixture(name: &str) -> String {
    let all: Value = serde_json::from_str(include_str!("fixtures/signatures.json")).unwrap();
    all[name].as_str().unwrap().to_owned()
}

type Reply = Arc<Mutex<Box<dyn Fn(&mut TcpStream) + Send + Sync>>>;

struct Lab {
    handle: AppHandle<MockRuntime>,
    _app: tauri::App<MockRuntime>,
    data: PathBuf,
    base: String,
    /// The address and the program of each request.
    asked: Arc<Mutex<Vec<(String, String)>>>,
    manifest: Reply,
    installer: Reply,
}

impl Drop for Lab {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.data);
    }
}

/// Writes an answer. `length` is what its header says, which can be wrong.
fn answer(out: &mut TcpStream, status: u16, length: Option<usize>, body: &[u8]) {
    let length = length.map_or(String::new(), |n| format!("Content-Length: {n}\r\n"));
    let head = format!("HTTP/1.1 {status} x\r\nConnection: close\r\n{length}\r\n");
    // The other side may have hung up, and that is often the point.
    let _ = out
        .write_all(head.as_bytes())
        .and_then(|()| out.write_all(body));
}

impl Lab {
    fn new() -> Self {
        Self::with(&fixture("key"), false)
    }

    fn with(key: &str, practice: bool) -> Self {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let n = NEXT.fetch_add(1, Relaxed);
        let data = env::temp_dir().join(format!("diskpier-update-{}-{n}", process::id()));
        fs::create_dir_all(&data).unwrap();
        let server = TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}/releases", server.local_addr().unwrap());
        let asked = Arc::new(Mutex::new(Vec::new()));
        let none = || -> Reply {
            Arc::new(Mutex::new(Box::new(|out: &mut TcpStream| {
                answer(out, 404, Some(0), b"");
            })))
        };
        let (manifest, installer) = (none(), none());
        thread::spawn({
            let (asked, manifest, installer) = (asked.clone(), manifest.clone(), installer.clone());
            move || {
                for stream in server.incoming() {
                    let mut stream = stream.unwrap();
                    let lines = BufReader::new(stream.try_clone().unwrap()).lines();
                    let lines: Vec<String> = lines
                        .map_while(Result::ok)
                        .take_while(|l| !l.is_empty())
                        .collect();
                    let Some(path) = lines.first().and_then(|l| l.split(' ').nth(1)) else {
                        continue;
                    };
                    let agent = lines.iter().find_map(|l| {
                        let (name, value) = l.split_once(": ")?;
                        (name.eq_ignore_ascii_case("user-agent")).then(|| value.to_owned())
                    });
                    let agent = agent.unwrap_or_default();
                    asked.lock().unwrap().push((path.to_owned(), agent));
                    let reply = match path.ends_with(".json") {
                        true => manifest.clone(),
                        false => installer.clone(),
                    };
                    thread::spawn(move || reply.lock().unwrap()(&mut stream));
                }
            }
        });
        let mut context = mock_context(noop_assets());
        context.package_info_mut().name = "DiskPier".into();
        context.config_mut().plugins.0.insert(
            "updater".into(),
            json!({
                "pubkey": key,
                "endpoints": [format!("{base}/latest/download/latest.json")],
                "requireSignedVersion": true,
                "dangerousInsecureTransportProtocol": true,
            }),
        );
        let app = mock_builder()
            .plugin(tauri_plugin_updater::Builder::new().build())
            .build(context)
            .unwrap();
        let handle = app.handle().clone();
        let clearing = Clearing::with(&data, practice);
        handle.manage(App::new(data.clone(), clearing, Settings::default()));
        handle.state::<App>().update.open();
        Self {
            handle,
            _app: app,
            data,
            base,
            asked,
            manifest,
            installer,
        }
    }

    fn app(&self) -> tauri::State<'_, App> {
        self.handle.state::<App>()
    }

    fn says(&self, reply: impl Fn(&mut TcpStream) + Send + Sync + 'static) {
        *self.manifest.lock().unwrap() = Box::new(reply);
    }

    fn sends(&self, reply: impl Fn(&mut TcpStream) + Send + Sync + 'static) {
        *self.installer.lock().unwrap() = Box::new(reply);
    }

    fn release(&self, version: &str, signature: &str) -> Value {
        let url = format!(
            "{}/download/v{version}/DiskPier_{version}_x64-setup.exe",
            self.base
        );
        let platform = json!({"url": url, "signature": fixture(signature)});
        json!({"version": version, "platforms": {"windows-x86_64": platform}})
    }

    fn says_json(&self, value: &Value) {
        let text = value.to_string();
        self.says(move |out| answer(out, 200, Some(text.len()), text.as_bytes()));
    }

    fn newest(&self) -> Result<Option<String>, Problem> {
        newest(&self.handle, QUICK).map(|u| u.map(|u| u.version))
    }

    /// Looks for the version on offer and returns its number.
    fn offer(&self) -> u64 {
        self.says_json(&self.release("0.2.0", "good"));
        self.app().update.later(u64::MAX);
        let ended = look_within(&self.handle, &self.app(), true, QUICK);
        assert_eq!(ended.unwrap(), Ended::Newer);
        let view = serde_json::to_value(self.app().update.view()).unwrap();
        view["offer"]["id"].as_u64().unwrap()
    }

    /// Everything up to the installer. Returns how often that was started.
    fn install(&self, launch: impl FnOnce() -> Result<(), Error>) -> (Answer<()>, u32) {
        let offer = self.offer();
        let app = self.app();
        let job = app.update.begin(app.update.window().unwrap(), offer);
        let mut started = 0;
        let done = carry_out(
            &app,
            &job.unwrap(),
            &agent(&self.handle),
            QUICK,
            || {},
            |bytes| {
                assert!(bytes == setup(), "other bytes than the signed ones");
                started += 1;
                launch()
            },
        );
        (done, started)
    }

    fn requests(&self) -> usize {
        self.asked.lock().unwrap().len()
    }
}

#[test]
fn only_a_newer_release_from_the_right_place_is_offered() {
    let lab = Lab::new();
    assert_eq!(lab.newest(), Err(Problem::NoRelease));
    lab.says(|out| answer(out, 500, Some(0), b""));
    assert_eq!(lab.newest(), Err(Problem::Unreachable));
    for version in ["0.1.0", "0.0.9"] {
        lab.says_json(&lab.release(version, "good"));
        assert_eq!(lab.newest(), Ok(None), "{version}");
    }
    lab.says_json(&lab.release("0.2.0", "good"));
    assert_eq!(lab.newest(), Ok(Some("0.2.0".into())));

    let mut odd = vec![json!({"hello": 1}), json!([]), json!("0.2.0")];
    let changed = |f: fn(&mut Value)| {
        let mut all = lab.release("0.2.0", "good");
        f(&mut all);
        all
    };
    odd.push(changed(|r| r["version"] = json!("newest")));
    odd.push(changed(|r| r["platforms"] = json!({})));
    odd.push(changed(|r| {
        let one = r["platforms"]["windows-x86_64"].as_object_mut();
        one.unwrap().remove("signature");
    }));
    // Somewhere else, or the file of another version.
    for url in [
        "http://127.0.0.1:1/other/setup.exe",
        "https://example.com/releases/download/v0.2.0/DiskPier_0.2.0_x64-setup.exe",
    ] {
        let mut one = lab.release("0.2.0", "good");
        one["platforms"]["windows-x86_64"]["url"] = json!(url);
        odd.push(one);
    }
    let mut one = lab.release("0.2.0", "good");
    one["version"] = json!("0.3.0");
    odd.push(one);
    for one in odd {
        lab.says_json(&one);
        assert_eq!(lab.newest(), Err(Problem::Odd), "{one}");
    }
    lab.says(|out| answer(out, 200, Some(8), b"{\"versio"));
    assert_eq!(lab.newest(), Err(Problem::Odd));

    // Cut off, and never finished.
    lab.says(|out| answer(out, 200, Some(500), b"{\"versio"));
    assert_eq!(lab.newest(), Err(Problem::Unreachable));
    lab.says(|out| {
        answer(out, 200, Some(500), b"{");
        thread::sleep(Duration::from_secs(6));
    });
    let asked = Instant::now();
    assert_eq!(lab.newest(), Err(Problem::Unreachable));
    assert!(asked.elapsed() < Duration::from_secs(5));
    // GitHub learns the version and nothing else.
    let agents = lab.asked.lock().unwrap().clone();
    assert!(agents.iter().all(|(_, a)| a == "DiskPier/0.1.0"));
}

/// Sends the same bytes until the other side hangs up. Returns how many it took.
fn endless(out: &mut TcpStream) -> u64 {
    let mut sent = 0;
    while sent < 200_000_000 && out.write_all(&[b' '; 8192]).is_ok() {
        sent += 8192;
    }
    sent
}

#[test]
fn oversized_update_responses_are_rejected() {
    let lab = Lab::new();
    // Just small enough, filled up with spaces.
    let text = lab.release("0.2.0", "good").to_string();
    let fits = format!("{text:<63999}");
    lab.says(move |out| answer(out, 200, Some(fits.len()), fits.as_bytes()));
    assert_eq!(lab.newest(), Ok(Some("0.2.0".into())));
    let more = format!("{text:<64000}");
    lab.says(move |out| answer(out, 200, Some(more.len()), more.as_bytes()));
    assert_eq!(lab.newest(), Err(Problem::TooBig));
    // One that doesn't say how big it is, and never ends.
    let (count, sent) = mpsc::channel();
    let without_end = move |out: &mut TcpStream| {
        answer(out, 200, None, b"");
        count.send(endless(out)).unwrap();
    };
    lab.says(without_end.clone());
    assert_eq!(lab.newest(), Err(Problem::TooBig));
    assert!(lab.requests() == 3);
    let all_sent = || sent.recv_timeout(Duration::from_secs(10)).unwrap();
    all_sent();

    // The installer, which is refused for what it says and for what it does.
    let too_big = Problem::TooBig.to_string();
    lab.sends(|out| {
        answer(out, 200, Some(400_000), b"MZ");
        thread::sleep(Duration::from_millis(300));
    });
    assert_eq!(lab.install(|| Ok(())), (Err(too_big.clone()), 0));
    lab.sends(without_end);
    assert_eq!(lab.install(|| Ok(())), (Err(too_big), 0));
    // What is on its way when it stops is all that is read on top.
    let sent = all_sent();
    assert!((400_000..50_000_000).contains(&sent), "{sent}");
    // The real limits leave room for a real installer.
    assert_eq!((LIMITS.manifest, LIMITS.installer), (64_000, 64_000_000));
}

/// The page can be slower than the download. Nothing waits for it, and nothing piles up.
#[test]
fn a_slow_page_makes_no_backlog() {
    let lab = Lab::new();
    let (count, sent) = mpsc::channel();
    lab.sends(move |out| {
        answer(out, 200, None, b"");
        count.send(endless(out)).unwrap();
    });
    lab.says_json(&lab.release("0.2.0", "good"));
    let update = newest(&lab.handle, QUICK).unwrap().unwrap();
    // It stops right at the limit, although the page is busy with the first number until
    // everything has arrived.
    let told = std::cell::Cell::new(0);
    let slow = |_| {
        told.set(told.get() + 1);
        thread::sleep(Duration::from_millis(500));
    };
    let got = fetch(&update, "", QUICK, || false, slow);
    assert_eq!(got, Err(Problem::TooBig));
    assert!(told.get() <= 1, "{} numbers were waiting", told.get());
    // What the network itself holds back comes on top.
    let sent = sent.recv_timeout(Duration::from_secs(10)).unwrap();
    assert!((400_000..10_000_000).contains(&sent), "{sent}");
}

/// What is kept in memory never gets more room than the limit, not even for a moment.
#[test]
fn a_download_never_gets_more_room_than_the_limit() {
    let lab = Lab::new();
    let time = (QUICK.silence, QUICK.download);
    let get = |limit| {
        let (address, meter) = (format!("{}/setup.exe", lab.base), Meter::default());
        let bytes = block_on(load(&address, "", limit, time, &meter));
        (bytes, meter.got.into_inner())
    };
    for length in [Some(300_000), None] {
        lab.sends(move |out| answer(out, 200, length, &setup()));
        let (bytes, got) = get(300_001);
        let bytes = bytes.unwrap();
        assert!(bytes == setup() && got == 300_000);
        assert!(bytes.capacity() <= 300_001, "{}", bytes.capacity());
        // One byte too many is refused before it is kept.
        let (bytes, got) = get(300_000);
        assert_eq!(bytes, Err(Problem::TooBig));
        assert!(got < 300_000, "{got}");
    }
}

/// The same version is on offer again, but signed as something else. A click on what the page
/// showed before downloads nothing.
#[test]
fn a_click_on_an_answer_that_was_replaced_downloads_nothing() {
    let lab = Lab::new();
    lab.sends(|out| answer(out, 200, Some(300_000), &setup()));
    let (app, old) = (lab.app(), lab.offer());
    lab.says_json(&lab.release("0.2.0", "otherKey"));
    look_within(&lab.handle, &app, true, QUICK).unwrap();
    let asked = lab.requests();
    let window = app.update.window().unwrap();
    assert!(app.update.begin(window, old).is_err());
    assert_eq!(lab.requests(), asked);
    // And back again.
    assert_eq!(lab.install(|| Ok(())), (Ok(()), 1));
}

/// Starting DiskPier without a key leaves the temporary folder alone, whatever is in there.
#[test]
fn a_build_that_cannot_update_never_tidies() {
    for (key, goes) in [(String::new(), false), (fixture("key"), true)] {
        let lab = Lab::with(&key, false);
        let temp = lab.data.join("temp");
        let folder = temp.join("DiskPier-0.2.0-updater-aB3xYz");
        fs::create_dir_all(&folder).unwrap();
        fs::write(folder.join("DiskPier-0.2.0-installer.exe"), "x").unwrap();
        leftover::note(&lab.data, "0.2.0", b"x", now()).unwrap();
        leftover::locate(&temp, &lab.data, "DiskPier").unwrap();
        tidy(&lab.handle, &lab.data, &temp);
        assert_eq!(folder.exists(), !goes);
    }
}

#[test]
fn only_an_installer_with_the_right_signature_is_started() {
    let lab = Lab::new();
    lab.sends(|out| answer(out, 200, Some(300_000), &setup()));
    assert_eq!(lab.install(|| Ok(())), (Ok(()), 1));
    // Without a length, it still works.
    lab.sends(|out| answer(out, 200, None, &setup()));
    assert_eq!(lab.install(|| Ok(())), (Ok(()), 1));

    let (cut, unsigned) = (Problem::Cut.to_string(), Problem::Unsigned.to_string());
    lab.sends(|out| {
        let mut changed = setup();
        changed[5000] ^= 1;
        answer(out, 200, Some(changed.len()), &changed);
    });
    assert_eq!(lab.install(|| Ok(())), (Err(unsigned.clone()), 0));
    // It says it is shorter, or longer, than it is.
    lab.sends(|out| answer(out, 200, Some(200_000), &setup()));
    assert_eq!(lab.install(|| Ok(())), (Err(unsigned.clone()), 0));
    lab.sends(|out| answer(out, 200, Some(300_001), &setup()));
    assert_eq!(lab.install(|| Ok(())), (Err(cut.clone()), 0));
    lab.sends(|out| answer(out, 404, Some(0), b""));
    assert_eq!(lab.install(|| Ok(())), (Err(cut.clone()), 0));
    // It goes silent.
    lab.sends(|out| {
        answer(out, 200, Some(300_000), &setup()[..1000]);
        thread::sleep(Duration::from_secs(3));
    });
    assert_eq!(lab.install(|| Ok(())), (Err(cut), 0));

    // The right file with a signature from another key, for another version, for none.
    lab.sends(|out| answer(out, 200, Some(300_000), &setup()));
    for signature in ["otherKey", "olderVersion", "noVersion"] {
        lab.says_json(&lab.release("0.2.0", signature));
        let update = newest(&lab.handle, QUICK).unwrap().unwrap();
        let got = fetch(&update, "", QUICK, || false, |_| {});
        assert_eq!(got, Err(Problem::Unsigned), "{signature}");
        assert!(update.install(setup()).is_err(), "{signature}");
    }
    // A good installer of 0.2.0 can't be passed off as 0.3.0.
    lab.says_json(&lab.release("0.3.0", "good"));
    let update = newest(&lab.handle, QUICK).unwrap().unwrap();
    let got = fetch(&update, "", QUICK, || false, |_| {});
    assert_eq!(got, Err(Problem::Unsigned));
}

#[test]
fn an_installer_that_does_not_start_can_be_tried_again() {
    let lab = Lab::new();
    lab.sends(|out| answer(out, 200, Some(300_000), &setup()));
    let (done, started) = lab.install(|| Err(io::Error::other("no").into()));
    assert_eq!(started, 1);
    assert_eq!(done.unwrap_err(), "Couldn't start the installer: no");
    // The offer is back, and nothing is held any more.
    assert_eq!(lab.app().update.version().as_deref(), Some("0.2.0"));
    assert!(lab.app().work.try_lock().is_ok());
    assert_eq!(lab.install(|| Ok(())), (Ok(()), 1));
}

#[test]
fn a_window_that_closes_takes_its_permission_along() {
    // With the next window open before the download is there, and without one.
    for reopen in [false, true] {
        let lab = Lab::new();
        let offer = lab.offer();
        lab.sends(|out| {
            answer(out, 200, Some(300_000), &setup()[..1000]);
            thread::sleep(Duration::from_millis(900));
            let _ = out.write_all(&setup()[1000..]);
        });
        let app = lab.app();
        let job = app.update.begin(app.update.window().unwrap(), offer);
        let job = job.unwrap();
        // A scan that the next window started isn't this one's to stop.
        let scan = app.work.lock().unwrap();
        let begun = Instant::now();
        let done = thread::scope(|s| {
            let run = || carry_out(&app, &job, "", QUICK, || {}, |_| panic!("it was started"));
            let run = s.spawn(run);
            thread::sleep(Duration::from_millis(300));
            app.update.close(app.update.window().unwrap());
            if reopen {
                app.update.open();
            }
            run.join().unwrap()
        });
        assert_eq!(done, Err(CLOSED.to_owned()));
        assert!(begun.elapsed() < Duration::from_millis(900), "it went on");
        drop((scan, job));
        // Whoever opened the new window can still agree to it there.
        if reopen {
            lab.sends(|out| answer(out, 200, Some(300_000), &setup()));
            assert_eq!(lab.install(|| Ok(())), (Ok(()), 1));
        }
    }
}

#[test]
fn clearing_cannot_be_interrupted_by_update() {
    let lab = Lab::new();
    let offer = lab.offer();
    lab.sends(|out| answer(out, 200, Some(300_000), &setup()));
    let app = lab.app();
    let window = app.update.window().unwrap();
    let job = app.update.begin(window, offer).unwrap();
    // Longer than the five seconds that other commands wait for each other.
    let clearing = app.work.lock().unwrap();
    let (ended, begun) = (AtomicU32::new(0), Instant::now());
    thread::scope(|s| {
        let told = Mutex::new(Vec::new());
        let (app, job, ended) = (&app, &job, &ended);
        let run = s.spawn(move || {
            let tell = || {
                let view = serde_json::to_value(app.update.view()).unwrap();
                told.lock().unwrap().push(view["job"]["stage"].clone());
            };
            let launch = |_: &[u8]| {
                assert_eq!(ended.load(Relaxed), 1, "the clearing was still going");
                assert!(app.work.try_lock().is_err(), "another one could begin");
                Ok(())
            };
            let done = carry_out(app, job, "", QUICK, tell, launch);
            (done, told.into_inner().unwrap())
        });
        thread::sleep(Duration::from_millis(5600));
        assert!(!job.is_over(), "the download was thrown away");
        ended.store(1, Relaxed);
        drop(clearing);
        let (done, told) = run.join().unwrap();
        assert_eq!(done, Ok(()));
        // It was downloaded once, and the page knows why it waits.
        assert_eq!(told[told.len() - 2..], ["waiting", "starting"]);
        assert!(begun.elapsed() > Duration::from_millis(5500));
    });
    drop(job);
    let asked = lab.asked.lock().unwrap().clone();
    assert_eq!(asked.iter().filter(|(p, _)| p.ends_with(".exe")).count(), 1);

    // DiskPier quits while the update still waits for its turn.
    let job = app.update.begin(window, offer).unwrap();
    let clearing = app.work.lock().unwrap();
    thread::scope(|s| {
        let run = || carry_out(&app, &job, "", QUICK, || {}, |_| panic!("it was started"));
        let run = s.spawn(run);
        thread::sleep(Duration::from_millis(500));
        app.update.end();
        assert_eq!(run.join().unwrap(), Err(CLOSED.to_owned()));
    });
    drop(clearing);
}

/// The clearing is over, and how it went is still on the screen.
#[test]
fn an_update_waits_until_the_result_was_read() {
    let lab = Lab::new();
    let offer = lab.offer();
    lab.sends(|out| answer(out, 200, Some(300_000), &setup()));
    let app = lab.app();
    let job = app.update.begin(app.update.window().unwrap(), offer);
    let job = job.unwrap();
    let control = app.clearing.control(7);
    app.clearing.show(7, &control);
    let read = AtomicU32::new(0);
    let told = Mutex::new(Vec::new());
    thread::scope(|s| {
        let run = s.spawn(|| {
            let tell = || {
                let view = serde_json::to_value(app.update.view()).unwrap();
                told.lock().unwrap().push(view["job"]["stage"].clone());
            };
            carry_out(&app, &job, "", QUICK, tell, |_| {
                assert_eq!(read.load(Relaxed), 1, "nobody could read it");
                Ok(())
            })
        });
        thread::sleep(Duration::from_millis(1200));
        read.store(1, Relaxed);
        app.clearing.close(7);
        assert_eq!(run.join().unwrap(), Ok(()));
    });
    let told = told.into_inner().unwrap();
    assert_eq!(told[told.len() - 2..], ["waiting", "starting"]);
}

/// A crash in a scan or a clearing must not block everything else until a restart.
#[test]
fn a_crash_does_not_look_busy_for_good() {
    let lab = Lab::new();
    let app = lab.app();
    let crash = thread::scope(|s| {
        let crash = s.spawn(|| {
            let _alone = app.work.lock().unwrap();
            std::panic::resume_unwind(Box::new("a crash"));
        });
        crash.join()
    });
    assert!(crash.is_err() && app.work.is_poisoned());
    assert!(app.alone().is_ok());
}

#[test]
fn checks_come_once_a_day_and_when_asked_for() {
    let lab = Lab::new();
    let app = lab.app();
    let look = |asked| look_within(&lab.handle, &app, asked, QUICK);
    let looked_ago = |ago| {
        let at = Some(now() - ago);
        let with = |old: &Settings| Settings {
            looked: at,
            ..old.clone()
        };
        app.set(with).unwrap();
    };
    // It fails, so the next one comes after an hour and not at every start.
    assert_eq!(look(false), Err(Problem::NoRelease.to_string()));
    assert_eq!((look(false), lab.requests()), (Ok(Ended::Skipped), 1));
    let next = app.settings().looked.unwrap() + DAY - now();
    assert!((HOUR - 5..=HOUR).contains(&next), "{next}");
    // It's the same after a restart.
    assert_eq!(Settings::load(&lab.data).looked, app.settings().looked);

    lab.says_json(&lab.release("0.1.0", "good"));
    looked_ago(DAY);
    assert_eq!((look(false), lab.requests()), (Ok(Ended::Newest), 2));
    assert_eq!((look(false), lab.requests()), (Ok(Ended::Skipped), 2));
    // One that somebody asked for always looks, and counts as the one for today.
    looked_ago(DAY);
    lab.says_json(&lab.release("0.2.0", "good"));
    assert_eq!((look(true), lab.requests()), (Ok(Ended::Newer), 3));
    assert_eq!((look(false), lab.requests()), (Ok(Ended::Skipped), 3));
    // The clock was wrong, and is right again.
    looked_ago(-9 * DAY);
    assert_eq!((look(false), lab.requests()), (Ok(Ended::Newer), 4));

    // Turned off, only asking helps.
    looked_ago(9 * DAY);
    let set = |updates| {
        app.set(|old| Settings {
            updates,
            ..old.clone()
        })
        .unwrap()
    };
    set(false);
    assert_eq!((look(false), lab.requests()), (Ok(Ended::Skipped), 4));
    assert_eq!((look(true), lab.requests()), (Ok(Ended::Newer), 5));
    set(true);

    // Windows that open and close quickly.
    looked_ago(9 * DAY);
    thread::scope(|s| {
        for _ in 0..8 {
            s.spawn(|| look(false).unwrap());
        }
    });
    assert_eq!(lab.requests(), 6);
}

#[test]
fn practice_and_builds_without_a_key_never_go_online() {
    for (key, practice) in [(fixture("key"), true), (String::new(), false)] {
        let lab = Lab::with(&key, practice);
        assert_eq!(is_possible(&lab.handle), !key.is_empty());
        let app = lab.app();
        let look = |asked| look_within(&lab.handle, &app, asked, QUICK);
        assert_eq!(look(false), Ok(Ended::Skipped));
        assert!(look(true).is_err());
        assert_eq!(lab.requests(), 0);
        assert_eq!(app.settings().looked, None);
    }
}

#[test]
fn old_installers_are_removed_and_nothing_else() {
    let temp = env::temp_dir().join(format!("diskpier-tidy-{}", process::id()));
    let put = |path: &str| {
        let path = temp.join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, "x").unwrap();
    };
    put(r"DiskPier-0.2.0-updater-aB3\DiskPier-0.2.0-installer.exe");
    let stays = [
        r"DiskPier-0.4.0-updater-x\notes.txt",
        r"Other-0.2.0-updater-x\Other-0.2.0-installer.exe",
        r"DiskPier-notes\DiskPier-0.2.0-installer.exe",
        "DiskPier-0.5.0-updater-file",
    ];
    stays.iter().for_each(|f| put(f));
    // Nothing proves that an empty folder was DiskPier's.
    fs::create_dir(temp.join("DiskPier-0.3.0-updater-x")).unwrap();
    // DiskPier noted these two when it put them there.
    let data = env::temp_dir().join(format!("diskpier-tidy-data-{}", process::id()));
    fs::create_dir_all(&data).unwrap();
    for version in ["0.2.0", "0.3.0"] {
        leftover::note(&data, version, b"x", now()).unwrap();
        leftover::locate(&temp, &data, "DiskPier").unwrap();
    }
    // Once more, without that last step.
    leftover::note(&data, "0.3.0", b"x", now()).unwrap();
    leftover::tidy(&temp, &data, "DiskPier").unwrap();
    fs::remove_dir_all(data).unwrap();
    assert!(stays.iter().all(|f| temp.join(f).exists()));
    assert!(temp.join("DiskPier-0.3.0-updater-x").exists());
    assert_eq!(fs::read_dir(&temp).unwrap().count(), stays.len() + 1);
    fs::remove_dir_all(temp).unwrap();
}

/// From the click to the next start, with and without trouble on the way.
#[test]
fn only_the_note_of_this_update_gets_a_place() {
    let place = |temp: &Path, id: &str| {
        let folder = temp.join(format!("DiskPier-0.2.0-updater-{id}"));
        fs::create_dir_all(&folder).unwrap();
        fs::write(folder.join("DiskPier-0.2.0-installer.exe"), "x").unwrap();
        folder
    };
    let lab = || {
        let lab = Lab::new();
        let temp = lab.data.join("temp");
        fs::create_dir_all(&temp).unwrap();
        (lab, temp)
    };
    let has_notes = |lab: &Lab| lab.data.join("installers.json").exists();

    // It goes well, and somebody makes a copy later.
    let (one, temp) = lab();
    let app = one.handle.state::<App>();
    let done: Result<(), ()> = start(&app, "0.2.0", b"x", || {
        place(&temp, "real");
        locate(&app, &temp, "DiskPier");
        Ok(())
    });
    done.unwrap();
    let copy = place(&temp, "backup");
    tidy(&one.handle, &one.data, &temp);
    assert!(!temp.join("DiskPier-0.2.0-updater-real").exists());
    assert!(copy.exists() && !has_notes(&one));

    // The installer doesn't start, so its note goes again.
    let (one, temp) = lab();
    let app = one.handle.state::<App>();
    let done = start(&app, "0.2.0", b"x", || Err("blocked"));
    assert_eq!(done, Err("blocked"));
    assert!(!has_notes(&one));
    let copy = place(&temp, "backup");
    locate(&app, &temp, "DiskPier");
    tidy(&one.handle, &one.data, &temp);
    assert!(copy.exists());

    // An earlier update got no further than its note, and this one can't write its own. The
    // older note isn't about what is there now.
    let (one, temp) = lab();
    let app = one.handle.state::<App>();
    leftover::note(&one.data, "0.2.0", b"x", now()).unwrap();
    let blocked = one.data.join("installers.tmp");
    fs::create_dir(&blocked).unwrap();
    let done: Result<(), ()> = start(&app, "0.2.0", b"x", || {
        place(&temp, "unknown");
        fs::remove_dir(&blocked).unwrap();
        locate(&app, &temp, "DiskPier");
        Ok(())
    });
    done.unwrap();
    tidy(&one.handle, &one.data, &temp);
    assert!(temp.join("DiskPier-0.2.0-updater-unknown").exists() && !has_notes(&one));
}

#[test]
fn asks_once_a_day_and_only_if_it_may() {
    let at = 1_800_000_000;
    let with = |updates, looked| Settings {
        updates,
        looked,
        ..Settings::default()
    };
    assert!(is_due(&Settings::default(), at));
    assert!(!is_due(&with(true, Some(at - DAY + 1)), at));
    assert!(is_due(&with(true, Some(at - DAY)), at));
    assert!(is_due(&with(true, Some(at + 60)), at));
    assert!(!is_due(&with(false, None), at));
    assert!(!is_due(&with(false, Some(0)), at));
}

#[test]
fn installers_come_from_this_project_only() {
    let config: Value = serde_json::from_str(include_str!("../../tauri.conf.json")).unwrap();
    let updater = &config["plugins"]["updater"];
    let endpoint = updater["endpoints"][0].as_str().unwrap();
    assert_eq!(
        installer(endpoint, "DiskPier", "1.2.3").unwrap(),
        format!("{PROJECT}/releases/download/v1.2.3/DiskPier_1.2.3_x64-setup.exe")
    );
    assert_eq!(updater["endpoints"].as_array().unwrap().len(), 1);
    // An older installer can't pass for a newer one.
    assert_eq!(updater["requireSignedVersion"], true);
    assert!(installer("https://example.com/other.json", "DiskPier", "1.2.3").is_none());
}
