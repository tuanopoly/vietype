// Comprehensive port of vietype's unit, model, known-limit and property tests.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use vietype::composer::{Composer, Edit};
use vietype::crash_report::{self, ErrorInfo};
use vietype::engine::{self, InputMethod};
use vietype::features::{self, AppStateTracker, HookWatch, ShortcutMap};
use vietype::lang_model::LangModel;
use vietype::password_watch::{PasswordState, FRESH_MS, SETTLE_MS, WAIT_MS};
use vietype::update_check;
use vietype::usage::{Date, Usage};

fn small_model() -> Arc<LangModel> {
    let en: HashMap<String, f32> = [
        ("test", 5.19), ("the", 7.7), ("best", 5.5), ("part", 5.4), ("of", 7.4),
        ("is", 7.2), ("hair", 5.08), ("my", 6.6), ("mix", 4.8), ("this", 7.0),
        ("now", 6.18), ("windows", 4.5), ("tool", 5.0), ("too", 5.95),
        ("off", 5.93), ("as", 6.77), ("ass", 5.0), ("pass", 5.3), ("pas", 3.0),
        ("his", 6.51), ("hiss", 3.05), ("ij", 2.61), ("hats", 4.2),
        ("we", 6.9), ("should", 5.9), ("try", 5.6), ("buns", 3.4), ("char", 3.5),
        ("near", 5.2), ("are", 6.9), ("hot", 5.3),
        ("paf", 2.42), ("memes", 3.6), ("legs", 4.5), ("zoo", 4.14), ("dd", 3.68),
    ]
    .into_iter()
    .map(|(k, v)| (k.to_string(), v))
    .collect();
    let vi: HashMap<String, f32> = [
        ("em", 6.5), ("anh", 6.5), ("lại", 6.3), ("hải", 5.3), ("tết", 4.5),
        ("mĩ", 4.6), ("không", 6.8), ("đi", 6.5), ("nhé", 5.0), ("thử", 5.2),
        ("tôi", 6.5), ("ị", 3.09), ("hát", 5.5), ("thích", 5.5),
        ("bún", 3.9), ("chả", 4.7), ("í", 3.65), ("vô", 5.6), ("đ", 4.54),
        ("thông", 6.09), ("thư", 5.73),
    ]
    .into_iter()
    .map(|(k, v)| (k.to_string(), v))
    .collect();
    let mut pairs = HashSet::new();
    pairs.insert("bún chả".to_string());
    Arc::new(LangModel::from_dicts(en, vi, pairs))
}

fn apply(text: &mut Vec<char>, e: Option<Edit>) {
    if let Some(ed) = e {
        let new_len = text.len().saturating_sub(ed.backspaces);
        text.truncate(new_len);
        text.extend(ed.text.chars());
    }
}

fn type_keys(c: &mut Composer, keys: &str) -> String {
    let mut text: Vec<char> = Vec::new();
    for k in keys.chars() {
        if matches!(k, ' ' | '\n' | '.' | '@' | '\'') {
            let e = c.word_end(if k == '@' { '#' } else { k });
            apply(&mut text, e);
            text.push(k);
        } else if k == '<' {
            let e = c.backspace();
            if e.is_some() {
                apply(&mut text, e);
            } else {
                text.pop();
            }
        } else if k == '^' {
            let e = c.flip();
            apply(&mut text, e);
        } else {
            let e = c.letter(k);
            if e.is_some() {
                apply(&mut text, e);
            } else {
                text.push(k);
            }
        }
    }
    text.into_iter().collect()
}

fn new_composer(with_model: bool) -> Composer {
    let mut c = Composer::new();
    c.shortcuts = Some(features::default_shortcuts());
    if with_model {
        c.model = Some(small_model());
    }
    c
}

#[test]
fn engine_telex_vni_and_validation() {
    let type_word = |keys: &str, method: InputMethod, ns: bool| -> String {
        let mut w = String::new();
        for ch in keys.chars() {
            w = engine::process(&w, ch, method, ns);
        }
        w
    };

    assert_eq!(type_word("tieengs", InputMethod::Telex, false), "tiếng");
    assert_eq!(type_word("vieetj", InputMethod::Telex, false), "việt");
    assert_eq!(type_word("nguowif", InputMethod::Telex, false), "người");
    assert_eq!(type_word("nguowfi", InputMethod::Telex, false), "người");
    assert_eq!(type_word("hoaf", InputMethod::Telex, false), "hòa");
    assert_eq!(type_word("hoaf", InputMethod::Telex, true), "hoà");
    assert_eq!(type_word("hoafn", InputMethod::Telex, false), "hoàn");
    assert_eq!(type_word("thuys", InputMethod::Telex, false), "thúy");
    assert_eq!(type_word("thuys", InputMethod::Telex, true), "thuý");
    assert_eq!(type_word("ddi", InputMethod::Telex, false), "đi");
    assert_eq!(type_word("dddi", InputMethod::Telex, false), "ddi");
    assert_eq!(type_word("ww", InputMethod::Telex, false), "w");
    assert_eq!(type_word("ass", InputMethod::Telex, false), "as");
    assert_eq!(type_word("hoawcj", InputMethod::Telex, false), "hoặc");
    assert_eq!(type_word("thuowr", InputMethod::Telex, false), "thuở");
    assert_eq!(type_word("ruiiif", InputMethod::Telex, false), "rùiii");
    assert_eq!(type_word("100cur", InputMethod::Telex, false), "100củ");

    // VNI
    assert_eq!(type_word("tie6ng1", InputMethod::Vni, false), "tiếng");
    assert_eq!(type_word("vie6t5", InputMethod::Vni, false), "việt");
    assert_eq!(type_word("d9i", InputMethod::Vni, false), "đi");
    assert_eq!(type_word("a81", InputMethod::Vni, false), "ắ");
    assert_eq!(type_word("nguoi72", InputMethod::Vni, false), "người");
    assert_eq!(type_word("a10", InputMethod::Vni, false), "a");

    // Validation
    assert!(engine::is_valid_vietnamese_str("tiếng"));
    assert!(engine::is_valid_vietnamese_str("thuở"));
    assert!(engine::is_valid_vietnamese_str("quỵu"));
    assert!(!engine::is_valid_vietnamese_str("class"));
    assert!(!engine::is_valid_vietnamese_str("string"));
    assert!(!engine::is_valid_vietnamese_str("zậy"));
    assert!(engine::is_chat_spelling_str("zậy"));
    assert!(engine::is_chat_spelling_str("khók"));
    assert!(engine::is_chat_spelling_str("ơiii"));
    assert!(!engine::is_chat_spelling_str("nhâ"));
}

#[test]
fn composer_all_cases() {
    let cases = [
        ("em test laij ", "em test lại ", true),
        ("the best part of Teets ", "the best part of Tết ", true),
        ("my hair is ", "my hair is ", true),
        ("hair of ", "hair of ", true),
        ("em mix ", "em mĩ ", true),
        ("khoong ", "không ", true),
        ("em paf ", "em pà ", true),
        ("em pass ", "em pass ", true),
        // Uncapped emit_en keeps high-frequency English "is" (Zipf 7.2) over rare "í" (3.65)
        // even inside a Vietnamese line, cutting mixed vi+en errors.
        ("em ddi is ", "em đi is ", true),
        ("this is ", "this is ", true),
        ("em zaayj ", "em zậy ", true),
        ("em zoo ", "em zô ", true),
        ("the zoo ", "the zoo ", true),
        ("owiii", "ơiii", true),
        ("em owiii ", "em ơiii ", true),
        ("em nhaa ", "em nhaa ", true),
        ("em khoks", "em khoks", true),
        ("em khoks ", "em khók ", true),
        ("em khosk ", "em khók ", true),
        ("em legs ", "em legs ", true),
        ("em tooy ", "em tôy ", true),
        ("em ddki ", "em đki ", true),
        ("gdd ", "gđ ", true),
        ("em ddi dd ", "em đi đ ", true),
        ("10dd ", "10đ ", true),
        ("em memes ", "em memes ", true),
        ("em thongo ", "em thông ", true),
        ("the hw ", "the hw ", true),
        ("em thw ", "em thư ", true),
        ("k k k k em ddi is ", "k k k k em đi is ", true),
        ("em dzad ", "em dzad ", true),
        ("em dzood ", "em dzood ", true),
        ("em ddcdd ", "em đcdd ", true),
        ("em gifii ", "em gìii ", true),
        ("em dduowkj ", "em đượk ", true),
        ("em hoafk ", "em hoàk ", true),
        ("the best ux ", "the best ux ", true),
        ("the best ox ", "the best ox ", true),
        ("the best 0xdd ", "the best 0xdd ", true),
        ("the best vdd ", "the best vdd ", true),
        ("the best 10dd ", "the best 10dd ", true),
        ("em ddi 10dd ", "em đi 10đ ", true),
        ("em ddi zoo ", "em đi zô ", true),
        ("the best zoo ", "the best zoo ", true),
        ("tes^t ", "test ", true),
        ("tes^^t ", "tét ", true),
        ("em mix ^", "em mix ", true),
        ("em mix ^^", "em mĩ ", true),
        ("em mix\n^", "em mĩ\n", true),
        ("em mix.^", "em mĩ.", true),
        ("em ^", "em ", true),
        ("ko ", "không ", true),
        ("dc bn ", "được bạn ", true),
        ("hoaf<an ", "hoàn ", true),
        ("windows ", "windows ", false),
        ("test ", "tét ", false),
        ("windows.", "windows.", true),
        ("tool", "tool", true),
        ("tool ", "tool ", true),
        ("toool ", "tool ", true),
        ("tooo ", "too ", true),
        ("tooi ", "tôi ", true),
        ("class", "class", true),
        ("off ", "off ", true),
        ("pass ", "pass ", true),
        ("ass ", "ass ", true),
        ("hiss ", "his ", true),
        ("tool<i ", "tôi ", true),
        ("tol<i ", "toi ", true),
        ("tool^", "tôl", true),
        ("tool^ ", "tôl ", true),
        ("ddc ", "đc ", true),
        ("ddc em ", "đc em ", true),
        ("tool ", "tool ", false),
        ("the ij ", "the ị ", true),
        ("the of ", "the of ", true),
        ("hats ", "hát ", true),
        ("the best hats ", "the best hats ", true),
        ("my hats ", "my hats ", true),
        ("em thichs hats ", "em thích hát ", true),
        ("hats of ", "hats of ", true),
        ("the best part\nhats ", "the best part\nhát ", true),
        ("we should try buns char ", "we should try bún chả ", true),
        ("we should try buns char near ", "we should try bún chả near ", true),
        ("we should try buns ", "we should try buns ", true),
        ("the buns are hot ", "the buns are hot ", true),
        ("ddi ko.", "đi không.", true),
        ("ko\n", "không\n", true),
        ("Ng@123456\n", "Ng@123456\n", true),
        ("the@vn ", "the@vn ", true),
        ("the.vn\n", "the.vn\n", true),
        ("the..vn ", "the..vn ", true),
        ("the. vn ", "the. Việt Nam ", true),
        ("the.\nvn ", "the.\nViệt Nam ", true),
        ("em mix ^laij ", "em mix lại ", true),
        ("the best hats ^are ", "the best hát are ", true),
        ("hiss ^", "hiss ", true),
        ("hiss ^^", "his ", true),
        ("hiss of ", "his of ", true),
        ("ddc ^", "ddc ", true),
        ("toool^", "toool", true),
        ("toool^^", "tool", true),
        ("toool<<oi ", "tôi ", true),
        ("hasn't ", "hasn't ", true),
        ("didn't ", "didn't ", true),
        ("the best isn't ", "the best isn't ", true),
        ("ng's ", "ng's ", true),
    ];

    for (keys, expected, with_model) in cases {
        let mut c = new_composer(with_model);
        let got = type_keys(&mut c, keys);
        assert_eq!(got, expected, "keys={:?}, with_model={}", keys, with_model);
    }

    // Very long word (>64 keys)
    let run = "x".repeat(80);
    assert_eq!(type_keys(&mut new_composer(true), &(run.clone() + " ")), run.clone() + " ");
    assert_eq!(type_keys(&mut new_composer(true), &(run.clone() + " tooi ")), run.clone() + " tôi ");
    assert_eq!(type_keys(&mut new_composer(true), &(run.clone() + "<^ ")), run[1..].to_string() + " ");

    // VNI doubled digit
    let mut vni = new_composer(true);
    vni.method = InputMethod::Vni;
    assert_eq!(type_keys(&mut vni, "a11 d99 ta11 "), "a1 d9 ta1 ");

    // Custom shortcuts
    let mut sm = ShortcutMap::new();
    sm.insert("as".into(), "ánh sáng".into());
    sm.insert("bc".into(), "bún".into());
    let mut custom = new_composer(true);
    custom.shortcuts = Some(sm.clone());
    assert_eq!(type_keys(&mut custom, "as as^ "), "ánh sáng as ");
    let mut paired = new_composer(true);
    paired.shortcuts = Some(sm);
    assert_eq!(type_keys(&mut paired, "we should try bc char "), "we should try bún chả ");

    // Nested shortcuts
    let mut nsm = ShortcutMap::new();
    nsm.insert("/h".into(), "xin chào".into());
    nsm.insert("/h3".into(), "ba".into());
    let mut nested = new_composer(false);
    nested.shortcuts = Some(nsm);
    assert_eq!(type_keys(&mut nested, "/h3 /h /h3x "), "ba xin chào /h3x ");

    // AutoDetect off
    let mut plain = new_composer(true);
    plain.auto_detect = false;
    assert_eq!(type_keys(&mut plain, "tool "), "tôl ");
    let mut off = new_composer(true);
    off.auto_detect = false;
    assert_eq!(type_keys(&mut off, "test "), "tét ");
}

#[test]
fn known_limits_with_real_tables() {
    let model = Arc::new(LangModel::from_resource().expect("load embedded lang-data.bin.gz"));
    let run = |keys: &str| -> String {
        let mut c = Composer::new();
        c.shortcuts = Some(features::default_shortcuts());
        c.model = Some(model.clone());
        type_keys(&mut c, keys)
    };

    // Pinned known limits (must match C# v0.6.0 exactly)
    assert_eq!(run("ruiif "), "ruiif ");
    assert_eq!(run("2morow "), "2mở ");
    assert_eq!(run("zoo "), "zô ");
    assert_eq!(run("the qas "), "the qá ");
    assert_eq!(run("zero"), "zẻo");
    assert_eq!(run("er "), "er ");
    assert_eq!(run("I want to hats "), "I want to hats ");
    assert_eq!(run("em mix nhajc "), "em mĩ nhạc ");

    // Fixed cases
    assert_eq!(run("there's "), "there's ");
    assert_eq!(run("ruiiif "), "rùiii ");
    assert_eq!(run("em lawmmms "), "em lắmmm ");
    assert_eq!(run("henggggf "), "hèngggg ");
    assert_eq!(run("100cur "), "100củ ");
    assert_eq!(run("5trieeuj "), "5triệu ");
    assert_eq!(run("em cos 2dduwas "), "em có 2đứa ");
    assert_eq!(run("apps "), "apps ");
    assert_eq!(run("the approach "), "the approach ");
    assert_eq!(run("iris "), "iris ");
    assert_eq!(run("20mins "), "20mins ");
    assert_eq!(run("see you 2day "), "see you 2day ");
    assert_eq!(run("the 1st 3days "), "the 1st 3days ");
    assert_eq!(run("10dd "), "10đ ");
    assert_eq!(run("the best 10dd "), "the best 10dd ");
}

#[test]
fn hook_watch_all_scenarios() {
    struct World {
        watch: HookWatch,
        now: i32,
        key: i32,
        mouse: i32,
        input: i32,
        old_hooks_gone: bool,
        alarms: Vec<i32>,
        reasons: Vec<i32>,
    }
    impl World {
        fn new(start: i32) -> Self {
            let mut watch = HookWatch::new();
            watch.started(start);
            Self {
                watch,
                now: start,
                key: start,
                mouse: start,
                input: start,
                old_hooks_gone: false,
                alarms: Vec::new(),
                reasons: Vec::new(),
            }
        }
        fn tick(&mut self, step: i32) -> i32 {
            self.now = self.now.wrapping_add(step);
            let why = self.watch.tick(self.now, self.input, self.key, self.mouse);
            if why != HookWatch::NONE {
                self.alarms.push(self.now);
                self.reasons.push(why);
                self.key = self.now;
                self.mouse = self.now;
                self.watch.installed(self.now, why, self.old_hooks_gone);
            }
            why
        }
        fn tick_unseen(&mut self, step: i32) -> i32 {
            self.input = self.now.wrapping_add(step).wrapping_sub(50);
            self.tick(step)
        }
        fn seen_key(&mut self, ago: i32) {
            let t = self.now.wrapping_sub(ago);
            self.key = t;
            self.input = t;
        }
        fn unseen_input(&mut self, ago: i32) {
            self.input = self.now.wrapping_sub(ago);
        }
    }

    // Quiet
    let mut w = World::new(5000);
    for i in 0..600 {
        if i % 3 == 0 {
            w.now += 400;
            w.seen_key(0);
            w.now -= 400;
        }
        assert_eq!(w.tick(1000), HookWatch::NONE);
    }

    // Unseen
    let mut w = World::new(0);
    w.tick(1000);
    w.unseen_input(-500);
    assert_eq!(w.tick(1000), HookWatch::NONE);
    assert_eq!(w.tick(1000), HookWatch::UNSEEN);
    assert_eq!(w.alarms[0], 3000);

    // Stalled
    let mut w = World::new(0);
    w.tick(1000);
    assert_eq!(w.tick(1250), HookWatch::NONE);
    assert_eq!(w.tick(1251), HookWatch::STALLED);
    assert_eq!(w.tick(1000), HookWatch::NONE);

    let mut fresh = HookWatch::new();
    assert_eq!(fresh.tick(900000, 0, 0, 0), HookWatch::NONE);

    // Back-off
    let mut w = World::new(0);
    for _ in 0..300 {
        w.tick_unseen(1000);
    }
    let gaps: Vec<i32> = w.alarms.windows(2).map(|p| p[1] - p[0]).collect();
    assert_eq!(w.alarms[0], 2000);
    assert_eq!(&gaps[..8], &[2000, 4000, 8000, 16000, 30000, 30000, 30000, 30000]);
    assert!(w.alarms.len() <= 14);

    // Refresh
    let mut w = World::new(0);
    for _ in 0..2400 {
        w.now += 500;
        w.seen_key(0);
        w.now -= 500;
        w.tick(1000);
    }
    assert_eq!(w.alarms.len(), 0);
    for _ in 0..4 {
        w.tick(1000);
    }
    assert_eq!(w.alarms.len(), 0);
    w.tick(1000);
    assert_eq!(w.alarms.len(), 1);
    assert_eq!(w.reasons[0], HookWatch::REFRESH);

    // 25-day wrap audit
    let mut w = World::new(0);
    w.tick(1000);
    w.tick_unseen(1000);
    assert_eq!(w.tick_unseen(1000), HookWatch::UNSEEN);
    for _ in 0..(25 * 24 * 3600) {
        w.tick(1000);
    }
    assert_eq!(w.watch.false_alarms(), 1);
    let mut found = -1;
    for s in 1..=40 {
        if w.tick_unseen(1000) == HookWatch::UNSEEN {
            found = s;
            break;
        }
    }
    assert!(found > 0 && found <= 32, "found={}", found);

    // Forget rules
    assert!(!HookWatch::forget(HookWatch::STALLED, false, false));
    assert!(HookWatch::forget(HookWatch::STALLED, false, true));
    assert!(HookWatch::forget(HookWatch::STALLED, true, false));
    assert!(HookWatch::forget(HookWatch::REFRESH, true, false));
    assert!(HookWatch::forget(HookWatch::UNSEEN, false, true));
    assert!(!HookWatch::forget(HookWatch::REFRESH, false, false));
}

#[test]
fn update_uses_only_complete_top_level_release_fields() {
    let nested = br#"{
        "author":{"tag_name":"v9.9.9","assets":[{"name":"vietype-v9.9.9.zip"}]},
        "label":"tag_name", "tag_name": "v1.2.3",
        "assets":[{"name":"vietype-v1.2.3.zip"}]
    }"#;
    assert_eq!(update_check::parse_release(nested, "vietype-v"), update_check::encode(1, 2, 3));
    assert!(!update_check::has_asset(nested, "vietype-v9.9.9.zip"));
    assert_eq!(update_check::parse_tag(br#"{"author":{"tag_name":"v1.2.3"}}"#), 0);
    assert_eq!(update_check::parse_tag(br#"{"tag_name":"v1.2.3","tag_name":"v2.0.0"}"#), 0);
    let truncated = br#"{"tag_name":"v1.2.3","assets":[{"name":"vietype-v1.2.3.zip"}"#;
    assert_eq!(update_check::parse_release(truncated, "vietype-v"), update_check::NO_ANSWER);
    assert!(!update_check::has_asset(truncated, "vietype-v1.2.3.zip"));
}

#[test]
fn update_check_all_cases() {
    let t0 = 639_321_960_000_000_000i64;
    let day = update_check::DAY_TICKS;
    let hour = update_check::HOUR_TICKS;

    assert!(update_check::due(t0, 0));
    assert!(update_check::due(t0, -5));
    assert!(!update_check::due(t0, t0));
    assert!(!update_check::due(t0 + day - 1, t0));
    assert!(update_check::due(t0 + day, t0));
    assert!(!update_check::due(t0, t0 + hour));
    assert!(update_check::due(t0, t0 + hour + 1));
    assert!(update_check::due(t0, i64::MAX));

    assert_eq!(update_check::next(true, true, false, 120, t0 + day, t0), update_check::ASK);
    assert_eq!(update_check::next(true, false, false, 120, t0 + day, t0), update_check::NOTICE);
    assert_eq!(update_check::next(false, true, false, 120, t0 + day, t0), update_check::WAIT);
    assert_eq!(update_check::next(true, true, true, 120, t0 + day, t0), update_check::WAIT);
    assert_eq!(update_check::next(true, true, false, 119, t0 + day, t0), update_check::WAIT);
    assert_ne!(update_check::next(true, true, false, 120, t0 - 2 * hour, t0), update_check::ASK);
    assert_ne!(update_check::next(true, true, false, 120, t0, i64::MAX), update_check::ASK);
    assert_eq!(update_check::next(true, false, false, 120, t0 - 2 * hour, t0), update_check::NOTICE);

    let v060 = update_check::encode(0, 6, 0);
    let v061 = update_check::encode(0, 6, 1);
    assert_eq!(v060, 0x5600_0600);
    assert_eq!(update_check::encode(256, 0, 0), 0);
    assert_eq!(update_check::text(v060).as_deref(), Some("0.6.0"));
    assert!(update_check::newer(v061, v060));
    assert!(!update_check::newer(v060, v060));
    assert!(update_check::tell(v061, v060, 0));
    assert!(!update_check::tell(v061, v060, v061));

    assert_eq!(update_check::parse_version("0.6.0"), v060);
    assert_eq!(update_check::parse_version("v0.6.0"), 0);
    assert_eq!(update_check::parse_version("0.06.0"), 0);
    assert_eq!(update_check::parse_version("0.256.0"), 0);

    assert_eq!(update_check::parse_tag(br#"{"tag_name":"v0.6.1"}"#), v061);
    assert_eq!(update_check::parse_tag(br#"{"tag_name":"0.6.1"}"#), v061);
    assert_eq!(update_check::parse_tag(br#"{"tag_name" :	"#), 0);
    assert_eq!(update_check::parse_tag(br#"{"body":"\"tag_name\":\"v99.0.0\"","tag_name":"v0.6.1"}"#), v061);
    assert_eq!(update_check::parse_tag(br#"{"body":"x\"tag_name","tag_name":"v0.6.1"}"#), v061);
    assert_eq!(update_check::parse_tag(br#"{"x\"tag_name":"v9.9.9"}"#), 0);
    assert_eq!(update_check::parse_tag(br#"prefix"tag_name":"v9.9.9""#), 0);
    assert_eq!(update_check::parse_tag(br#"{"tag_name":"v0.6.1-beta"}"#), 0);
    assert_eq!(update_check::parse_tag(br#"{"tag_name":"v0.6.01"}"#), 0);

    // 200,000 random buffers
    let mut rng = 12345u64;
    let prefix = b"\"tag_name\":\"v";
    let mut buf = [0u8; 300];
    let mut hits = 0usize;
    for i in 0..200_000 {
        for b in &mut buf {
            rng = rng.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            *b = (rng >> 33) as u8;
        }
        if (i & 1) == 1 {
            let at = ((rng >> 16) as usize) % (buf.len() - prefix.len() + 1);
            buf[at..at + prefix.len()].copy_from_slice(prefix);
        }
        if update_check::parse_tag(&buf) != update_check::NO_ANSWER {
            hits += 1;
        }
    }
    assert_eq!(hits, 0);

    // Cross-platform release asset matching and NO_PLATFORM_BUILD
    let v081 = update_check::encode(0, 8, 1);
    let v080 = update_check::encode(0, 8, 0);
    let win_and_mac = br#"{
        "tag_name": "v0.8.1",
        "name": "vietype v0.8.1",
        "author": {"login": "owner", "name": "vietype-v0.8.1.zip"},
        "assets": [
            {"id": 1, "name": "vietype-mac-v0.8.1.zip", "uploader": {"name": "vietype-v0.8.1.zip"}},
            {"id": 2, "name": "vietype-v0.8.1.zip"}
        ],
        "body": "release notes"
    }"#;
    assert!(update_check::has_asset(win_and_mac, "vietype-v0.8.1.zip"));
    assert!(update_check::has_asset(win_and_mac, "vietype-mac-v0.8.1.zip"));
    assert!(!update_check::has_asset(win_and_mac, "vietype-v0.8.0.zip"));
    assert_eq!(update_check::parse_release(win_and_mac, "vietype-v"), v081);

    // Mac-only release returns NO_PLATFORM_BUILD for Windows
    let mac_only = br#"{
        "tag_name": "v0.8.1",
        "name": "vietype-v0.8.1.zip",
        "assets": [
            {"id": 1, "name": "vietype-mac-v0.8.1.zip", "uploader": {"name": "vietype-v0.8.1.zip"}}
        ],
        "body": "Windows zip is not in this release: vietype-v0.8.1.zip"
    }"#;
    assert!(!update_check::has_asset(mac_only, "vietype-v0.8.1.zip"));
    assert_eq!(
        update_check::parse_release(mac_only, "vietype-v"),
        update_check::NO_PLATFORM_BUILD
    );

    // Escaped "assets" inside "name" or "body" or nested objects cannot spoof has_asset
    let spoofed_in_name = br#"{
        "tag_name": "v0.8.1",
        "name": "release mentioning \"assets\": [{\"name\": \"vietype-v0.8.1.zip\"}]",
        "author": {"assets": [{"name": "vietype-v0.8.1.zip"}]},
        "body": "notes with \\\"assets\\\":[{\"name\":\"vietype-v0.8.1.zip\"}] and trailing \\",
        "assets": [{"name": "vietype-mac-v0.8.1.zip"}]
    }"#;
    assert!(!update_check::has_asset(spoofed_in_name, "vietype-v0.8.1.zip"));
    assert!(update_check::has_asset(spoofed_in_name, "vietype-mac-v0.8.1.zip"));
    assert_eq!(
        update_check::parse_release(spoofed_in_name, "vietype-v"),
        update_check::NO_PLATFORM_BUILD
    );

    // Escaped quotes inside string before real assets still find real asset
    let escaped_before_real = br#"{
        "tag_name": "v0.8.1",
        "name": "quote \"assets\" \\",
        "assets": [{"name": "vietype-v0.8.1.zip"}]
    }"#;
    assert!(update_check::has_asset(escaped_before_real, "vietype-v0.8.1.zip"));
    assert_eq!(update_check::parse_release(escaped_before_real, "vietype-v"), v081);

    // Truncated / non-object / missing tag / null assets
    assert!(!update_check::has_asset(br#"{"assets":[{"name":"vietype-v0.8.1"#, "vietype-v0.8.1.zip"));
    assert!(!update_check::has_asset(br#"{"assets":null,"other":[{"name":"vietype-v0.8.1.zip"}]}"#, "vietype-v0.8.1.zip"));
    assert_eq!(update_check::parse_release(br#"{"message":"rate limit"}"#, "vietype-v"), update_check::NO_ANSWER);

    // status() handles NO_PLATFORM_BUILD and does not treat it as newer
    assert!(!update_check::newer(update_check::NO_PLATFORM_BUILD, v080));
    assert!(!update_check::tell(update_check::NO_PLATFORM_BUILD, v080, 0));
    let st = update_check::status(true, true, update_check::NO_PLATFORM_BUILD, v080, "2026-12-13 12:00");
    assert!(st.contains("chưa có bản cho Windows") && st.contains("0.8.0"));

    // merge_result preserves NO_PLATFORM_BUILD and preserves last known valid update on NO_ANSWER
    assert_eq!(
        update_check::merge_result(update_check::NO_ANSWER, update_check::NO_PLATFORM_BUILD, v080),
        update_check::NO_PLATFORM_BUILD
    );
    assert_eq!(
        update_check::merge_result(v081, update_check::NO_ANSWER, v080),
        v081
    );
    assert_eq!(
        update_check::merge_result(v080, update_check::NO_ANSWER, v080),
        update_check::NO_ANSWER
    );
    assert_eq!(
        update_check::merge_result(v081, update_check::NO_PLATFORM_BUILD, v080),
        update_check::NO_PLATFORM_BUILD
    );
}

#[test]
fn usage_and_composer_counters() {
    let d1 = Date::new(2026, 12, 1).unwrap();
    assert_eq!(Usage::name(d1), "2026-12-01");

    let empty = Usage::new();
    assert_eq!(
        empty.summary("0.6.0"),
        "vietype 0.6.0, số liệu sử dụng\r\n\
         Chỉ là số đếm: không có phím, không có chữ, không có tên chương trình.\r\n\
         Chưa có số liệu.\r\n"
    );

    let mut u = Usage::new();
    u.add(d1, "0.6.0", 1532, 12, 3, 87);
    u.add(d1.add_days(1), "0.6.0", 980, 4, 0, 51);
    assert_eq!(u.row(d1).as_deref(), Some("0.6.0 1532 12 3 87"));
    let got_summary = u.summary("0.6.0");
    assert_eq!(got_summary.encode_utf16().count(), 352);

    u.add(d1.add_days(1), "0.6.1", 20, 1, 1, 1);
    assert_eq!(u.row(d1.add_days(1)).as_deref(), Some("0.6.1 1000 5 1 52"));
    u.add(d1, "0.6.0", i32::MAX, -5, 0, 0);
    assert_eq!(u.row(d1).as_deref(), Some("0.6.0 99999999 12 3 87"));
    u.add(d1, "evil text", 1, 1, 1, 1);
    assert_eq!(u.row(d1).as_deref(), Some("0.6.0 99999999 12 3 87"));

    // 40-day rollover
    let mut roll = Usage::new();
    for i in 0..40 {
        roll.add(d1.add_days(i), "0.6.0", (i + 1) as i32, 0, 0, 0);
    }
    let gone = roll.expire(d1.add_days(39));
    assert_eq!(gone.len(), 10);
    assert_eq!(roll.days(), 30);
    assert!(gone.contains(&"2026-12-10".to_string()));
    assert!(!gone.contains(&"2026-12-11".to_string()));

    // 30-day UTF-16 lengths match C#
    let mut max30 = Usage::new();
    for i in 0..30 {
        max30.add(d1.add_days(i), "255.255.255", Usage::MAX_COUNT, Usage::MAX_COUNT, Usage::MAX_COUNT, Usage::MAX_COUNT);
    }
    assert_eq!(max30.summary("255.255.255").encode_utf16().count(), 2271);

    let mut norm30 = Usage::new();
    for i in 0..30 {
        norm30.add(d1.add_days(i), "0.6.0", 2500, 12, 3, 140);
    }
    assert_eq!(norm30.summary("0.6.0").encode_utf16().count(), 1397);

    // Load validation
    let mut loaded = Usage::new();
    assert!(loaded.load("2026-12-05", "0.6.0 1 2 3 4"));
    assert!(!loaded.load("2026-12-05", "0.6.0 1 2 3 4"));
    assert!(!loaded.load("2026-02-30", "0.6.0 1 2 3 4"));
    assert!(!loaded.load("1999-12-05", "0.6.0 1 2 3 4"));
    assert!(!loaded.load("2026-12-08", "0.6.0 1 2 3 123456789"));
    assert!(!loaded.load("2026-12-08", "0.6.0 %NUMBER_OF_PROCESSORS% 0 0 0"));

    // Composer counters with real tables
    let model = Arc::new(LangModel::from_resource().unwrap());
    let cases = [
        ("tool ", 1, 0, 1),
        ("tieengs vieetj ", 2, 0, 0),
        ("hair^ ", 1, 1, 0),
        ("hair ^", 1, 1, 0),
        ("class ", 1, 0, 0),
        ("toool ", 1, 0, 0),
        ("anh test thwr ", 3, 0, 1),
        ("I like hats ", 3, 0, 1),
        ("em ddi hats ", 3, 0, 0),
        ("the list ", 2, 0, 1),
        ("hasn't ", 1, 0, 1),
        ("ko ", 1, 0, 0),
        ("tooi\n", 1, 0, 0),
        ("tieengs", 0, 0, 0),
        ("a b c d e f ", 6, 0, 0),
        ("dc. ", 1, 0, 0),
        ("tool< ", 1, 0, 2),
        ("tool<i ", 1, 0, 1),
    ];
    for (keys, w, f, r) in cases {
        let mut c = Composer::new();
        c.shortcuts = Some(features::default_shortcuts());
        c.model = Some(model.clone());
        for k in keys.chars() {
            if matches!(k, ' ' | '\n' | '\t' | '.') {
                let _ = c.word_end(k);
            } else if k == '<' {
                let _ = c.backspace();
            } else if k == '^' {
                let _ = c.flip();
            } else {
                let _ = c.letter(k);
            }
        }
        assert_eq!((c.words_ended, c.flips, c.restores), (w, f, r), "keys={:?}", keys);
    }
}

#[test]
fn crash_report_clean_and_limits() {
    assert_eq!(crash_report::clean(Some("Vietype.KeyboardHook.OnKey")), "Vietype.KeyboardHook.OnKey");
    assert_eq!(crash_report::clean(Some("mật khẩu")), "m?t?kh?u");
    assert_eq!(crash_report::clean(Some("List`1[[System.String]]")), "List`1");
    assert_eq!(crash_report::clean(None), "?");
    assert_eq!(crash_report::clean(Some(&"a".repeat(500))).len(), crash_report::MAX_NAME);

    let err = ErrorInfo::win32("System.ComponentModel.Win32Exception", -5, vec![0x1234; 60]);
    let r = crash_report::build(Some(&err), crash_report::AT_START, true, "0.6.0", -2500);
    assert!(r.is_ascii());
    assert!(r.contains("ran: 0 s\r\n"));
    assert!(r.contains(", win32 -5\r\n"));
    assert!(r.contains("  (20 more)\r\n"));
    assert_eq!(r.matches("\r\n  at ").count(), crash_report::MAX_FRAMES);

    let r_none = crash_report::build(None, 99, true, "0.6.0", 83500);
    assert!(r_none.contains("error: none given\r\n"));
    assert!(r_none.contains("where: unknown\r\n"));
    assert!(r_none.contains("ran: 83 s\r\n"));
}

#[test]
fn password_state_exhaustive_model() {
    // Port of PasswordModelTests quick exhaustive + random schedule checks.
    const PAUSE: [i64; 5] = [0, 10, 50, SETTLE_MS, FRESH_MS];
    const KEY: usize = 0;
    const SEEN_TO_PW: usize = 5;
    const SEEN_TO_PW_LATE: usize = 6;
    const SEEN_TO_TEXT: usize = 7;
    const UNSEEN_TO_PW: usize = 8;
    const UNSEEN_TO_TEXT: usize = 9;
    const UNSEEN_TO_PW_SOON: usize = 10;
    const SEEN_TO_TEXT_LATE: usize = 11;
    const SEEN_TO_PW_VERY_LATE: usize = 12;

    struct Worker {
        latency: &'static [i64],
        works: &'static [i32],
        looks_at_end: bool,
        fast: bool,
        never_fails: bool,
        longest: i64,
    }
    impl Worker {
        fn new(latency: &'static [i64], works: &'static [i32], looks_at_end: bool) -> Self {
            let fast = latency.iter().all(|&l| l <= WAIT_MS);
            let longest = latency.iter().copied().max().unwrap_or(0);
            let never_fails = works.iter().all(|&w| w != 0);
            Self { latency, works, looks_at_end, fast, never_fails, longest }
        }
    }

    fn run_schedule(w: &Worker, moves: &[usize]) {
        let mut st = PasswordState::new();
        let mut now = 0i64;
        let mut pw = false;
        let mut pw_since = 0i64;
        let mut last_seen_move = i64::MIN / 4;
        let mut pw_since_seen_move = false;
        let mut due: Vec<(i64, bool)> = Vec::new();

        let mut busy = false;
        let mut looked = false;
        let mut works = true;
        let mut ask = 0;
        let mut gen = 0;
        let mut question = 0usize;
        let mut timeouts = 0;
        let mut done_ask = 0;
        let mut done_answer = 0;
        let mut started_at = 0i64;
        let mut ends_at = 0i64;

        let mut yes_held = false;
        let mut asker = -1i64;

        let set_field = |password: bool, now: i64, pw: &mut bool, pw_since: &mut i64, yes_held: &mut bool, asker: &mut i64, pw_since_seen_move: &mut bool| {
            if password == *pw { return; }
            *pw = password;
            *pw_since = now;
            *yes_held = false;
            *asker = -1;
            if *pw { *pw_since_seen_move = true; }
        };

        let start_q = |st: &PasswordState, now: i64, pw: bool, w: &Worker, ask: &mut i32, gen: &mut i32, started_at: &mut i64, ends_at: &mut i64, works: &mut bool, question: &mut usize, looked: &mut bool, busy: &mut bool, timeouts: &mut i32| {
            let (a, g) = st.take_question();
            *ask = a;
            *gen = g;
            *started_at = now;
            *ends_at = now + w.latency[*question % w.latency.len()];
            *works = w.works[*question % w.works.len()] == 1;
            *question += 1;
            *looked = pw;
            *busy = true;
            *timeouts = 0;
        };

        macro_rules! advance {
            ($to:expr) => {{
                let to = $to;
                loop {
                    let mut which = None;
                    let mut next = i64::MAX;
                    for (i, &(t, _)) in due.iter().enumerate() {
                        if t < next { next = t; which = Some(i); }
                    }
                    let worker_first = busy && ends_at < next;
                    if worker_first { next = ends_at; }
                    if next > to { break; }
                    now = next;
                    if worker_first {
                        let saw = if w.looks_at_end { pw } else { looked };
                        let ans = if works { if saw { 1 } else { 0 } } else { -1 };
                        st.answer(ask, gen, ans, started_at, now);
                        busy = false;
                        done_ask = ask;
                        done_answer = ans;
                        if st.has_question() {
                            start_q(&st, now, pw, w, &mut ask, &mut gen, &mut started_at, &mut ends_at, &mut works, &mut question, &mut looked, &mut busy, &mut timeouts);
                        }
                    } else if let Some(idx) = which {
                        let (_, target) = due.swap_remove(idx);
                        set_field(target, now, &mut pw, &mut pw_since, &mut yes_held, &mut asker, &mut pw_since_seen_move);
                    }
                }
                now = to;
            }};
        }

        for &m in moves {
            if (1..=4).contains(&m) {
                advance!(now + PAUSE[m]);
                continue;
            }
            match m {
                KEY => {
                    let t = now;
                    let since = pw_since;
                    let field = pw;
                    let had_yes = yes_held;
                    let want = st.key_needs_question(now);
                    let asked = want != 0;
                    if asked {
                        if !busy {
                            start_q(&st, now, pw, w, &mut ask, &mut gen, &mut started_at, &mut ends_at, &mut works, &mut question, &mut looked, &mut busy, &mut timeouts);
                        }
                        if st.waits_for_answers() {
                            let until = t + WAIT_MS;
                            while !st.handled(want) {
                                let mut next = i64::MAX;
                                for &(dt, _) in &due { if dt < next { next = dt; } }
                                if busy && ends_at < next { next = ends_at; }
                                if next > until { break; }
                                advance!(next);
                            }
                            if !st.handled(want) {
                                advance!(until);
                                st.wait_timed_out();
                                timeouts += 1;
                                assert!(timeouts <= 1, "oneWait failed");
                            }
                        }
                    }
                    let verdict = st.verdict();
                    let failed = asked && st.handled(want) && done_ask >= want && done_answer == -1;
                    let steady = pw == field && pw_since == since;
                    if w.fast && steady {
                        if field && t - since >= FRESH_MS { assert!(verdict || failed, "held"); }
                        if !field && t - since >= FRESH_MS { assert!(!verdict || failed, "back"); }
                        if field && since - last_seen_move < SETTLE_MS { assert!(verdict || failed, "announced"); }
                    }
                    assert!(!verdict || pw_since_seen_move, "noOldAnswer");
                    if steady && field {
                        if had_yes { assert!(verdict, "yesStays"); }
                        if verdict && !(busy && started_at <= since) { yes_held = true; }
                    }
                    if w.never_fails && steady {
                        let quiet = since.max(last_seen_move);
                        if asker >= 0 && t >= asker + 2 * w.longest { assert_eq!(verdict, field, "intime"); }
                        if asker < 0 && t >= quiet + FRESH_MS { asker = t; }
                    }
                }
                SEEN_TO_PW => {
                    set_field(true, now, &mut pw, &mut pw_since, &mut yes_held, &mut asker, &mut pw_since_seen_move);
                    st.focus_moved(now); last_seen_move = now; pw_since_seen_move = pw; yes_held = false; asker = -1;
                }
                SEEN_TO_TEXT => {
                    set_field(false, now, &mut pw, &mut pw_since, &mut yes_held, &mut asker, &mut pw_since_seen_move);
                    st.focus_moved(now); last_seen_move = now; pw_since_seen_move = pw; yes_held = false; asker = -1;
                }
                UNSEEN_TO_PW => set_field(true, now, &mut pw, &mut pw_since, &mut yes_held, &mut asker, &mut pw_since_seen_move),
                UNSEEN_TO_TEXT => set_field(false, now, &mut pw, &mut pw_since, &mut yes_held, &mut asker, &mut pw_since_seen_move),
                UNSEEN_TO_PW_SOON => if due.len() < 16 { due.push((now + 20, true)); },
                SEEN_TO_PW_LATE => { st.focus_moved(now); last_seen_move = now; pw_since_seen_move = pw; yes_held = false; asker = -1; if due.len() < 16 { due.push((now + 100, true)); } }
                SEEN_TO_TEXT_LATE => { st.focus_moved(now); last_seen_move = now; pw_since_seen_move = pw; yes_held = false; asker = -1; if due.len() < 16 { due.push((now + 100, false)); } }
                SEEN_TO_PW_VERY_LATE => { st.focus_moved(now); last_seen_move = now; pw_since_seen_move = pw; yes_held = false; asker = -1; if due.len() < 16 { due.push((now + SETTLE_MS + 10, true)); } }
                _ => {}
            }
        }
    }

    let latencies: &[&[i64]] = &[&[5], &[WAIT_MS], &[WAIT_MS + 1], &[200], &[5, 200], &[200, 5]];
    let works_list: &[&[i32]] = &[&[1], &[0, 1], &[1, 0]];
    let mut workers = Vec::new();
    for &l in latencies {
        for &wk in works_list {
            for end in [false, true] {
                workers.push(Worker::new(l, wk, end));
            }
        }
    }

    // 60,000 random long schedules (same seed count as C# quick run)
    let mut rng = 20261204u64;
    let mut next_u = |bound: usize| -> usize {
        rng = rng.wrapping_mul(6364136223846793005).wrapping_add(1);
        ((rng >> 33) as usize) % bound
    };
    let mut seq = Vec::with_capacity(60);
    for _ in 0..60_000 {
        let len = 8 + next_u(52);
        seq.clear();
        for _ in 0..len {
            seq.push(if next_u(3) == 0 { KEY } else { next_u(13) });
        }
        let w = &workers[next_u(workers.len())];
        run_schedule(w, &seq);
    }
}

#[test]
fn features_helpers_and_app_tracker() {
    assert!(features::takes_messages("RichEditD2DPT"));
    assert!(features::takes_messages("richeditd2dpt"));
    assert!(features::separates_backspaces("Photoshop"));
    assert!(!features::separates_backspaces("photoshop"));
    assert!(features::draws_own_controls("Chrome_WidgetWin_1"));
    assert!(features::draws_own_controls("MozillaWindowClass"));
    assert!(features::draws_own_controls("Qt672QWindowIcon"));
    assert!(!features::draws_own_controls("Edit"));
    assert!(features::is_ignored_window("explorer.exe", "Shell_TrayWnd", "vietype.exe"));
    assert!(!features::is_ignored_window("explorer.exe", "CabinetWClass", "vietype.exe"));
    assert!(features::is_ignored_window("VIETYPE.EXE", "Any", "vietype.exe"));

    let mut tr = AppStateTracker::new();
    tr.load(&[("Code.exe".into(), false)]);
    assert_eq!(tr.on_app_activated("code.exe"), Some(false));
    assert_eq!(tr.record_toggle(true).as_deref(), Some("code.exe"));
    assert_eq!(tr.on_app_activated("CODE.EXE"), Some(true));

    // clean_expansion UTF-16 boundary: 199 ASCII + non-BMP emoji (2 UTF-16 units) must stay <= 200
    let mut at_199 = "a".repeat(199);
    at_199.push('\u{1F600}');
    let cleaned_199 = features::clean_expansion(&at_199);
    assert_eq!(cleaned_199.encode_utf16().count(), 199);
    assert!(cleaned_199.encode_utf16().count() <= features::MAX_EXPANSION);

    let mut at_198 = "a".repeat(198);
    at_198.push('\u{1F600}');
    let cleaned_198 = features::clean_expansion(&at_198);
    assert_eq!(cleaned_198.encode_utf16().count(), 200);
    assert!(cleaned_198.ends_with('\u{1F600}'));
}

// ---------------------------------------------------------------- v0.9.0

use vietype::features::{FlipKeyMode, ToggleHotkey, WordList};
use vietype::shortcut_text;

fn chars(s: &str) -> Vec<char> {
    s.chars().collect()
}

#[test]
fn word_list_rules() {
    let mut w = WordList::new();
    assert!(w.is_empty());
    assert!(w.insert("  Hair ".into()));
    assert!(w.insert("\u{FEFF}deadline".into()));
    assert!(!w.insert("".into()));
    assert!(!w.insert("   ".into()));
    assert!(!w.insert("two words".into()));
    assert!(!w.insert("tab\there".into()));
    assert!(!w.insert("bell\u{7}".into()));
    assert!(!w.insert("x".repeat(features::MAX_SHORTCUT_KEY + 1)));
    assert!(w.insert("x".repeat(features::MAX_SHORTCUT_KEY)));
    assert_eq!(w.len(), 3);
    assert!(w.contains("hair") && w.contains("HAIR") && w.contains("Deadline"));
    assert!(!w.contains("hai"));
    assert!(w.contains_chars(&chars("hAiR")));
    assert!(!w.contains_chars(&[]));
    // A new spelling of a word already there replaces it and keeps one entry.
    assert!(w.insert("HAIR".into()));
    assert_eq!(w.len(), 3);
    assert!(w.sorted_words().contains(&"HAIR".to_string()));

    let mut full = WordList::new();
    for i in 0..features::MAX_ENGLISH_WORDS {
        assert!(full.insert(format!("w{}", i)));
    }
    assert_eq!(full.len(), features::MAX_ENGLISH_WORDS);
    assert!(!full.insert("one-more".into()));
    assert!(full.insert("W7".into()), "a word already there still updates when full");
    assert_eq!(full.len(), features::MAX_ENGLISH_WORDS);

    let p = WordList::parse("zoo, Apple;banana\r\n\u{FEFF}cherry\tdate  apple\n\n,;\nway-too-long-word-way-too-long-word");
    assert_eq!(p.sorted_words(), vec!["apple", "banana", "cherry", "date", "zoo"]);
    assert_eq!(p.format(), "apple\nbanana\ncherry\ndate\nzoo");
    assert_eq!(WordList::parse(&p.format()), p);
    let mixed = WordList::parse("b A c");
    assert_eq!(mixed.sorted_words(), vec!["A", "b", "c"]);
    assert_eq!(WordList::parse("").format(), "");
}

#[test]
fn hotkey_and_flip_modes() {
    assert_eq!(ToggleHotkey::default(), ToggleHotkey::CtrlShift);
    assert_eq!(FlipKeyMode::default(), FlipKeyMode::DoubleShift);
    for t in [ToggleHotkey::CtrlShift, ToggleHotkey::AltZ] {
        assert_eq!(ToggleHotkey::from_i32(t.as_i32()), t);
    }
    for f in [FlipKeyMode::DoubleShift, FlipKeyMode::DoubleCtrl, FlipKeyMode::Off] {
        assert_eq!(FlipKeyMode::from_i32(f.as_i32()), f);
    }
    assert_eq!(ToggleHotkey::AltZ.as_i32(), 1);
    assert_eq!(FlipKeyMode::DoubleCtrl.as_i32(), 1);
    assert_eq!(FlipKeyMode::Off.as_i32(), 2);
    assert_eq!(ToggleHotkey::from_i32(7), ToggleHotkey::CtrlShift);
    assert_eq!(ToggleHotkey::from_i32(-1), ToggleHotkey::CtrlShift);
    assert_eq!(FlipKeyMode::from_i32(3), FlipKeyMode::DoubleShift);
    assert_eq!(FlipKeyMode::from_i32(-1), FlipKeyMode::DoubleShift);
}

#[test]
fn shortcut_case_follows_typed_keys() {
    let c = |t: &str, e: &str| features::apply_shortcut_case(&chars(t), e);
    assert_eq!(c("ko", "không"), "không");
    assert_eq!(c("Ko", "không"), "Không");
    assert_eq!(c("K", "không"), "Không");
    assert_eq!(c("KO", "không"), "KHÔNG");
    assert_eq!(c("VN", "Việt Nam"), "VIỆT NAM");
    assert_eq!(c("Vn", "Việt Nam"), "Việt Nam");
    assert_eq!(c("vn", "Việt Nam"), "Việt Nam");
    assert_eq!(c("MN", "mọi người"), "MỌI NGƯỜI");
    assert_eq!(c("Mn", "mọi người"), "Mọi người");
    assert_eq!(c("kO", "không"), "không");
    assert_eq!(c("/h3", "xin chào"), "xin chào");
    assert_eq!(c("/H", "xin chào"), "XIN CHÀO");
    assert_eq!(c("/h", "xin chào"), "xin chào");
    assert_eq!(c("/HI", "xin chào"), "XIN CHÀO");
    assert_eq!(c("K2", "không"), "KHÔNG");
    assert_eq!(c("123", "một hai ba"), "một hai ba");
    assert_eq!(c("", "không"), "không");
    assert_eq!(c("KO", ""), "");
    assert_eq!(c("Dc", "đi chơi"), "Đi chơi");
    assert_eq!(c("DC", "ß"), "SS");

    let mut comp = new_composer(true);
    assert_eq!(type_keys(&mut comp, "ko Ko KO dc DC "), "không Không KHÔNG được ĐƯỢC ");
    let mut plain = new_composer(false);
    assert_eq!(type_keys(&mut plain, "Vn vn VN "), "Việt Nam Việt Nam VIỆT NAM ");
}

#[test]
fn always_english_words_keep_their_keys() {
    let base = type_keys(&mut new_composer(true), "hair ");
    assert_eq!(base, "hải ");
    let list = WordList::parse("hair\nTest");
    let with_list = || {
        let mut c = new_composer(true);
        c.always_english = Some(list.clone());
        c
    };
    assert_eq!(type_keys(&mut with_list(), "hair "), "hair ");
    assert_eq!(type_keys(&mut with_list(), "HAIR "), "HAIR ");
    // Double-tap flip still gives the Vietnamese reading.
    assert_eq!(type_keys(&mut with_list(), "hair ^"), "hải ");
    // The list does not pull the words around it to English.
    assert_eq!(type_keys(&mut with_list(), "em hair tooi "), "em hair tôi ");
    assert_eq!(
        type_keys(&mut with_list(), "hair anh tooi"),
        type_keys(&mut new_composer(true), "xx anh tooi").replacen("xx", "hair", 1)
    );
    // Shortcuts, a pinned word, a flipped word and detection off still win.
    let mut sc = with_list();
    let mut m = ShortcutMap::new();
    m.insert("hair".into(), "tóc".into());
    sc.shortcuts = Some(m);
    assert_eq!(type_keys(&mut sc, "hair "), "tóc ");
    assert_eq!(type_keys(&mut with_list(), "hair^ "), "hair ");
    let mut off = with_list();
    off.auto_detect = false;
    assert_eq!(type_keys(&mut off, "hair "), "hải ");
    // Also without the tables.
    let mut no_model = new_composer(false);
    no_model.always_english = Some(list.clone());
    assert_eq!(type_keys(&mut no_model, "hair "), "hair ");
    // An empty list changes nothing.
    let mut empty = new_composer(true);
    empty.always_english = Some(WordList::new());
    assert_eq!(type_keys(&mut empty, "hair "), base);
}

fn english_type(c: &mut Composer, keys: &str) -> String {
    let mut text: Vec<char> = Vec::new();
    for k in keys.chars() {
        match k {
            ' ' | '.' | '#' | '\'' | '\n' => {
                let e = c.english_word_end(k);
                apply(&mut text, e);
                text.push(k);
            }
            '<' => {
                c.english_backspace();
                text.pop();
            }
            _ => {
                c.english_letter(k);
                text.push(k);
            }
        }
    }
    text.into_iter().collect()
}

#[test]
fn english_mode_shortcuts() {
    let mut c = new_composer(true);
    c.english_letter('k');
    c.english_letter('o');
    assert_eq!(c.word(), "ko");
    assert_eq!(
        c.english_word_end(' '),
        Some(Edit { backspaces: 1, text: "hông".into() })
    );
    assert_eq!(c.word_length(), 0);
    assert_eq!(c.english_word_end(' '), None);

    let run = |keys: &str| english_type(&mut new_composer(true), keys);
    assert_eq!(run("ko "), "không ");
    assert_eq!(run("Ko KO "), "Không KHÔNG ");
    assert_eq!(run("hello vn world\n"), "hello Việt Nam world\n");
    assert_eq!(run("kox< "), "không ");
    assert_eq!(run("k<<ko "), "không ");
    assert_eq!(run("kox "), "kox ");
    // No Telex in English mode.
    assert_eq!(run("tieengs "), "tieengs ");
    // Glued to a dot, or ended by # or ', no shortcut.
    assert_eq!(run("a.ko "), "a.ko ");
    assert_eq!(run("ko# "), "ko# ");
    assert_eq!(run("ko'"), "ko'");
    assert_eq!(run("ko."), "không.");
    // Too long a word is dropped until the next word end.
    let long = "x".repeat(70);
    assert_eq!(run(&format!("{} ko ", long)), format!("{} không ", long));
    // Shortcuts off.
    let mut off = new_composer(true);
    off.shortcuts_enabled = false;
    assert_eq!(english_type(&mut off, "ko "), "ko ");
    // Nothing remembered for a flip.
    let mut f = new_composer(true);
    english_type(&mut f, "hair ");
    assert_eq!(f.flip(), None);
}

#[test]
fn shortcut_import_uses_only_the_vietype_section_and_complete_values() {
    let too_long = "x".repeat(features::MAX_EXPANSION + 1);
    let text = format!(r#"REGEDIT4
[HKEY_CURRENT_USER\Other\Software\vietype\Shortcuts]
"x"="wrong section"
[HKEY_CURRENT_USER\Software\vietype\Shortcuts]
"ko"="không"
"cut"="{too_long}"
"bad"="incomplete"junk
"path"="C:\\Temp"
"#);
    let im = shortcut_text::import(text.as_bytes());
    assert_eq!(im.pairs, vec![("ko".into(), "không".into()), ("path".into(), "C:\\Temp".into())]);
    assert_eq!(im.skipped, 2);
    assert_eq!(shortcut_text::lines("a\r\nb\rc\nd\u{2028}e\u{2029}"), ["a","b","c","d","e"]);
}

#[test]
fn bomless_utf16_shortcuts_can_start_with_vietnamese_letters() {
    let text = "đc = được\r\nđt\tđiện thoại";
    let le: Vec<_> = text.encode_utf16().flat_map(u16::to_le_bytes).collect();
    let be: Vec<_> = text.encode_utf16().flat_map(u16::to_be_bytes).collect();
    let expected = shortcut_text::import(text.as_bytes());
    assert_eq!(expected.pairs.len(), 2);
    assert_eq!(shortcut_text::import(&le), expected);
    assert_eq!(shortcut_text::import(&be), expected);
}

#[test]
fn shortcut_files_round_trip() {
    let mut map = ShortcutMap::new();
    map.insert("ko".into(), "không".into());
    map.insert("VN".into(), "Việt Nam".into());
    map.insert("q\"t".into(), "say \"hi\" \\ there".into());
    map.insert("/h".into(), "xin chào 🙂".into());

    let text = shortcut_text::export_text(&map);
    assert!(!text.starts_with(&[0xEF, 0xBB, 0xBF]));
    let s = String::from_utf8(text.clone()).unwrap();
    assert!(s.contains("ko = không\n") && s.contains("VN = Việt Nam\n"));
    let back = shortcut_text::import(&text);
    assert!(!back.from_windows);
    assert_eq!(back.skipped, 0);
    assert_eq!(shortcut_text::rows_to_map(&back.pairs).sorted_entries(), map.sorted_entries());

    let reg = shortcut_text::export_reg(&map);
    assert_eq!(&reg[..2], &[0xFF, 0xFE]);
    let reg_text = shortcut_text::decode(&reg);
    assert!(reg_text.starts_with(
        "Windows Registry Editor Version 5.00\r\n\r\n[HKEY_CURRENT_USER\\Software\\vietype\\Shortcuts]\r\n"
    ));
    assert!(reg_text.contains("\"q\\\"t\"=\"say \\\"hi\\\" \\\\ there\"\r\n"));
    let back = shortcut_text::import(&reg);
    assert!(back.from_windows);
    assert_eq!(back.skipped, 0);
    assert_eq!(shortcut_text::rows_to_map(&back.pairs).sorted_entries(), map.sorted_entries());

    // What `reg export HKCU\Software\vietype` writes: other sections and values are left out.
    let full = "Windows Registry Editor Version 5.00\r\n\r\n\
        [HKEY_CURRENT_USER\\Software\\vietype]\r\n\"Method\"=\"vni\"\r\n\"Enabled\"=dword:00000001\r\n\r\n\
        [HKEY_CURRENT_USER\\Software\\vietype\\Apps]\r\n\"Code.exe\"=dword:00000000\r\n\r\n\
        [HKEY_CURRENT_USER\\Software\\vietype\\Shortcuts]\r\n\"ko\"=\"không\"\r\n\"bad\"=dword:00000001\r\n\
        \"two words\"=\"x\"\r\n\"a=b\"=\"x\"\r\n\"empty\"=\"\"\r\n@=\"default\"\r\n\"dc\"=\"được\"\r\n\r\n\
        [HKEY_CURRENT_USER\\Software\\vietype\\Usage]\r\n\"2026-12-05\"=\"0.6.0 1 2 3 4\"\r\n";
    let utf16: Vec<u8> = std::iter::once(0xFEFFu16)
        .chain(full.encode_utf16())
        .flat_map(|u| u.to_le_bytes())
        .collect();
    let im = shortcut_text::import(&utf16);
    assert!(im.from_windows);
    assert_eq!(im.pairs, vec![("ko".to_string(), "không".to_string()), ("dc".to_string(), "được".to_string())]);
    assert_eq!(im.skipped, 4);
    // REGEDIT4, UTF-8, no BOM.
    let old = full.replace("Windows Registry Editor Version 5.00", "REGEDIT4");
    assert_eq!(shortcut_text::import(old.as_bytes()).pairs.len(), 2);
    // A .reg file with no vietype shortcuts.
    let none = "Windows Registry Editor Version 5.00\r\n\r\n[HKEY_CURRENT_USER\\Software\\vietype]\r\n\"Method\"=\"vni\"\r\n";
    let im = shortcut_text::import(none.as_bytes());
    assert!(im.from_windows && im.pairs.is_empty());

    // Text: tab tables, UTF-16 BE and LE without a BOM, bad lines.
    let t = "ko\tkhông\n\n  vn = Việt Nam  \nno separator\n = no key\nk2 =   \nsp ace = x\r\nlast=một = hai";
    let im = shortcut_text::import(t.as_bytes());
    assert_eq!(
        im.pairs,
        vec![
            ("ko".to_string(), "không".to_string()),
            ("vn".to_string(), "Việt Nam".to_string()),
            ("last".to_string(), "một = hai".to_string()),
        ]
    );
    assert_eq!(im.skipped, 4);
    let be: Vec<u8> = "ko = không\n".encode_utf16().flat_map(|u| u.to_be_bytes()).collect();
    assert_eq!(shortcut_text::import(&be).pairs, vec![("ko".to_string(), "không".to_string())]);
    let le: Vec<u8> = "ko = không\n".encode_utf16().flat_map(|u| u.to_le_bytes()).collect();
    assert_eq!(shortcut_text::import(&le).pairs, vec![("ko".to_string(), "không".to_string())]);
    let bom8 = [&[0xEF, 0xBB, 0xBF][..], "ko = không".as_bytes()].concat();
    assert_eq!(shortcut_text::import(&bom8).pairs.len(), 1);
    assert!(shortcut_text::import(b"").pairs.is_empty());
    let long_val = format!("k = {}", "a".repeat(features::MAX_EXPANSION + 1));
    assert_eq!(shortcut_text::import(long_val.as_bytes()).skipped, 1);

    // A key with = cannot be written as text.
    let mut eq = ShortcutMap::new();
    eq.insert("a=b".into(), "x".into());
    eq.insert("ok".into(), "y".into());
    assert_eq!(String::from_utf8(shortcut_text::export_text(&eq)).unwrap(), "ok = y\n");

    // Merge into the dialog's rows.
    let mut rows = features::default_shortcuts().sorted_entries();
    let m = shortcut_text::merge_rows(
        &mut rows,
        &[
            ("KO".to_string(), "không có".to_string()),
            ("dc".to_string(), "được".to_string()),
            ("new".to_string(), "mới".to_string()),
        ],
    );
    assert_eq!((m.added, m.updated, m.same, m.over_limit), (1, 1, 1, 0));
    assert_eq!(rows.len(), 7);
    assert!(rows.contains(&("KO".to_string(), "không có".to_string())));
    assert!(!rows.iter().any(|(k, _)| k == "ko"));
    let mut big: Vec<(String, String)> = (0..features::MAX_SHORTCUTS).map(|i| (format!("k{}", i), "v".to_string())).collect();
    let m = shortcut_text::merge_rows(&mut big, &[("k1".into(), "w".into()), ("extra".into(), "x".into())]);
    assert_eq!((m.added, m.updated, m.over_limit), (0, 1, 1));
    assert_eq!(big.len(), features::MAX_SHORTCUTS);

    let map = shortcut_text::rows_to_map(&[
        (" ko ".to_string(), "không".to_string()),
        ("KO".to_string(), "later".to_string()),
        ("".to_string(), "x".to_string()),
        ("e".to_string(), "  ".to_string()),
    ]);
    assert_eq!(map.len(), 1);
    assert_eq!(map.get("ko"), Some("không"));
}

#[test]
fn reopen_word_and_backspace_across_space() {
    // Backspacing across the trailing space re-opens the previous word for tone/mark edits.
    let mut c = new_composer(true);
    assert_eq!(type_keys(&mut c, "dduowc <j "), "được ");
    let mut c = new_composer(true);
    assert_eq!(type_keys(&mut c, "tieeng <s "), "tiếng ");
    // Two spaces then one backspace still leaves a space before the word: do not reopen.
    let mut c = new_composer(true);
    assert_eq!(type_keys(&mut c, "dduowc  <j "), "đươc j ");

    // Direct reopen_word (e.g. after clicking or arrowing back to the end of a word).
    let mut c = new_composer(true);
    assert!(c.reopen_word("đươc"));
    assert_eq!(c.letter('j'), Some(Edit { backspaces: 2, text: "ợc".into() }));
    assert_eq!(c.word_end(' '), None);

    // Pure ASCII reopened word: Vietnamese edits work, invalid English words stay literal.
    let mut c = new_composer(true);
    assert!(c.reopen_word("hoc"));
    assert_eq!(c.letter('j'), Some(Edit { backspaces: 2, text: "ọc".into() }));
    assert_eq!(c.word_end(' '), None);

    let mut c = new_composer(true);
    assert!(c.reopen_word("test"));
    assert_eq!(c.letter('s'), None);
    assert_eq!(c.word_end(' '), None);

    // Non-word inputs are rejected.
    let mut c = new_composer(true);
    assert!(!c.reopen_word(""));
    assert!(!c.reopen_word("a b"));
    assert!(!c.reopen_word("a.b"));

    // Bug fix #3 & #4: backspace across space after glued word must NOT reopen & expand shortcut.
    let mut c = new_composer(true);
    assert_eq!(type_keys(&mut c, "google.vn <\n"), "google.vn\n");

    // Bug fix #3: backspace across space after flipped/forced word restores forced state.
    let mut sm = ShortcutMap::new();
    sm.insert("as".into(), "ánh sáng".into());
    let mut c = new_composer(true);
    c.shortcuts = Some(sm);
    assert_eq!(type_keys(&mut c, "as^ < "), "as ");
    let mut c = new_composer(true);
    assert_eq!(type_keys(&mut c, "as^ <s "), "ass ");

    // Bug fix #3: 64-char word where reopen_word rejects len >= MAX_KEYS must forget_last
    // so a subsequent flip does not corrupt text across the deleted space.
    let mut c = new_composer(true);
    let w64 = format!("{}hair", "1".repeat(60));
    assert_eq!(
        type_keys(&mut c, &format!("the best {} <^", w64)),
        format!("the best {}", w64)
    );

    // Bug fix #4: reopen_word("vn") + Enter/Space without modifying must not expand shortcut.
    let mut c = new_composer(true);
    assert!(c.reopen_word("vn"));
    assert_eq!(c.word_end('\n'), None);
    let mut c = new_composer(true);
    assert!(c.reopen_word("ko"));
    assert_eq!(c.word_end(' '), None);

    // Bug fix #5: english_backspace after >64-char dropped word must keep dropped=true.
    let long = "x".repeat(70);
    assert_eq!(
        english_type(&mut new_composer(true), &format!("{}<ko ", long)),
        format!("{}ko ", &long[..69])
    );
}

#[test]
fn reopening_respects_the_last_flip_in_both_directions() {
    // ^ flips the previous word, < removes the space after it.
    assert_eq!(type_keys(&mut new_composer(true), "em mix ^<a "), "em mixa ");
    assert_eq!(type_keys(&mut new_composer(true), "as^ ^<f "), "à ");
    assert_eq!(type_keys(&mut new_composer(true), "as^ ^^<f "), "asf ");
    let mut vni = new_composer(true);
    vni.method = InputMethod::Vni;
    assert_eq!(type_keys(&mut vni, "a1^ ^<2 "), "à ");
    let mut c = new_composer(true);
    assert_eq!(type_keys(&mut c, "em mix < < ^"), "em mix ");
    assert_eq!(c.words_ended, 2);
    assert!(!c.reopen_word("İ"));
    assert!(!c.reopen_word("họ\u{0301}c"));
    assert!(c.reopen_word("ĐƯƠC"));
}

#[test]
fn deleting_a_boundary_does_not_expand_a_shortcut_inside_a_token() {
    for prefix in ["tuoitre.vn", "tuoitre.", "a@vn", "a@", "hello", &"x".repeat(70)] {
        let keys = format!("{prefix} <ko ko ");
        let expected = format!("{prefix}ko không ");
        assert_eq!(type_keys(&mut new_composer(true), &keys), expected);
        assert_eq!(english_type(&mut new_composer(true), &keys), expected);
    }
    assert_eq!(english_type(&mut new_composer(true), "hi  <ko "), "hi không ");
    let mut c = new_composer(true);
    c.resume_inside_token();
    assert_eq!(type_keys(&mut c, "ko ko "), "ko không ");
    c.resume_inside_token();
    assert_eq!(english_type(&mut c, "ko ko "), "ko không ");
}

#[test]
fn deleted_letters_do_not_exhaust_the_active_word_buffer() {
    let keys = format!("h{}as ", "a<".repeat(70));
    assert_eq!(type_keys(&mut new_composer(true), &keys), "há ");
    let mut vni = new_composer(true);
    vni.method = InputMethod::Vni;
    assert_eq!(type_keys(&mut vni, &format!("h{}a1 ", "a<".repeat(70))), "há ");
}

#[test]
fn generated_typing_keeps_the_active_word_at_the_cursor() {
    let model = Arc::new(LangModel::from_resource().unwrap());
    let mut seed = 0x615e_u64;
    for method in [InputMethod::Telex, InputMethod::Vni] {
        for new_style in [false, true] {
            let mut c = Composer::new();
            c.method = method;
            c.new_style = new_style;
            c.model = Some(model.clone());
            c.shortcuts = Some(features::default_shortcuts());
            let mut screen = Vec::new();
            let alphabet = b"aiueoydghnmtpkwrfxsjz1234567890     .'<^<^<<<";
            for _ in 0..20_000 {
                seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
                let k = alphabet[((seed >> 32) as usize) % alphabet.len()] as char;
                let sep = matches!(k, ' ' | '.' | '\'');
                let edit = match k {
                    '<' => c.backspace(),
                    '^' => c.flip(),
                    _ if sep => c.word_end(k),
                    _ => c.letter(k),
                };
                if let Some(e) = edit {
                    assert!(e.backspaces <= screen.len());
                    apply(&mut screen, Some(e));
                } else if k == '<' {
                    screen.pop();
                } else if !sep && k != '^' {
                    screen.push(k);
                }
                if sep {
                    screen.push(k);
                }
                let word = c.word();
                assert!(screen.ends_with(&chars(&word)), "word {word:?} after {k:?}");
            }
        }
    }
}

#[test]
fn tier2_accuracy_and_v2_lookup_regressions() {
    let model = Arc::new(LangModel::from_resource().expect("load embedded lang-data.bin.gz"));
    let run = |keys: &str| -> String {
        let mut c = Composer::new();
        c.shortcuts = Some(features::default_shortcuts());
        c.model = Some(model.clone());
        type_keys(&mut c, keys)
    };

    // Tier 2-I accuracy improvements
    assert_eq!(run("Ziri's "), "Ziri's ");
    assert_eq!(run("em ddi oo too buyts "), "em đi ô tô buýt ");
    assert_eq!(run("I took the oo too buyts "), "I took the ô tô buýt ");
    assert_eq!(run("em ddi arms "), "em đi arms ");
    assert_eq!(run("Did "), "Did ");
    assert_eq!(run("Mennad and Baya had an amazing day."), "Mennad and Baya had an amazing day.");
    assert_eq!(run("em dungf API "), "em dùng API ");

    // Engine count_telex_tone_overwrites
    let chars_of = |s: &str| -> Vec<char> { s.chars().collect() };
    assert_eq!(engine::count_telex_tone_overwrites(&chars_of("arms"), false), 1);
    assert_eq!(engine::count_telex_tone_overwrites(&chars_of("tieengs"), false), 0);
    assert_eq!(engine::count_telex_tone_overwrites(&chars_of("hoafs"), false), 1);

    // Bug fix #1: V2 front-coded EN lookup across varied block offsets (k=0..15)
    for w in [
        "the", "and", "computer", "vietnamese", "keyboard", "algorithm", "programming",
        "zebra", "xylophone", "quantum", "notarealenglishwordxyz", "supercalifragilistic",
    ] {
        let expected = w != "notarealenglishwordxyz" && w != "supercalifragilistic";
        assert_eq!(model.knows_en_str(w), expected, "word={}", w);
    }
}
