use super::*;
use crate::iphone::{Iphone, Post, CALENDAR, WHATSAPP};
use alloc::{format, vec};

fn all() -> Allowed {
    Allowed { calls: true, messages: true, apps: Some(vec![]), others: true }
}
/// Lets both talk until there is nothing left to say.
fn talk(a: &mut Ancs, p: &mut Iphone, now: u32) -> Vec<News> {
    let mut v = Vec::new();
    for _ in 0..200 {
        while let Some((source, d)) = p.next() {
            if source { a.on_source(&d, now) } else { a.on_data(&d) }
        }
        v.extend(core::iter::from_fn(|| a.news()));
        match a.next(now) {
            Some(q) => a.on_taken(p.control(&q).is_ok()),
            None => break,
        }
    }
    v
}

#[test]
fn a_message_comes_with_name_and_text() {
    for room in [20, 23, 60, 180] {
        let (mut a, mut p) = (Ancs::new(all()), Iphone::new(room));
        let uid = p.post(Post::message("Anna", "I am at the café, come and join us when you are done with your ride!"));
        assert_eq!(talk(&mut a, &mut p, 0), [News::Message { uid, app: 0, from: "Anna".into(), text: "I am at the café, come and join us when you are done with your ride!".into(), quiet: false }]);
        // Read on the iPhone.
        p.remove(uid);
        assert_eq!(talk(&mut a, &mut p, 0), [News::Gone(uid)]);
        p.remove(uid);
        assert_eq!(talk(&mut a, &mut p, 0), []);
    }
}

#[test]
fn a_call_rings_until_it_is_over() {
    let (mut a, mut p) = (Ancs::new(all()), Iphone::new(100));
    // It comes before messages that wait.
    for i in 0..5 {
        p.post(Post::message("Ben", &format!("{i}")));
    }
    let call = p.post(Post::call("Mum"));
    let v = talk(&mut a, &mut p, 0);
    assert_eq!((v.len(), &v[0]), (6, &News::Ring { uid: call, who: "Mum".into(), acts: true }), "{v:?}");
    p.remove(call);
    let missed = p.post(Post::missed("Mum"));
    assert_eq!(talk(&mut a, &mut p, 0), [News::Gone(call), News::Missed { uid: missed, who: "Mum".into() }]);
}

#[test]
fn a_call_is_answered_or_declined() {
    for answer in [true, false] {
        let (mut a, mut p) = (Ancs::new(all()), Iphone::new(20));
        let uid = p.post(Post::call("Mum"));
        assert_eq!(talk(&mut a, &mut p, 0), [News::Ring { uid, who: "Mum".into(), acts: true }]);
        a.act(uid, answer);
        assert_eq!(talk(&mut a, &mut p, 0), [News::Acted { answer, well: true }, News::Gone(uid)]);
        assert_eq!(p.done, [(uid, answer)]);
        // It is over: the iPhone cannot do it any more, and says so.
        a.act(uid, answer);
        assert_eq!(talk(&mut a, &mut p, 0), [News::Acted { answer, well: false }]);
    }
    // It does not wait for the answer to a question, but for the question to be taken; and what comes then is still understood.
    let (mut a, mut p) = (Ancs::new(all()), Iphone::new(20));
    let uid = p.post(Post::call("Mum"));
    let first = talk(&mut a, &mut p, 0);
    let other = p.post(Post::missed("Ben"));
    let (_, d) = p.next().unwrap();
    a.on_source(&d, 0);
    let q = a.next(0).unwrap();
    a.act(uid, false);
    assert_eq!((first.len(), a.next(0)), (1, None));
    a.on_taken(p.control(&q).is_ok());
    let done = a.next(0).unwrap();
    assert_eq!((&done[..], a.next(60_000)), (&[DO, uid as u8, 0, 0, 0, NEGATIVE][..], None));
    a.on_taken(p.control(&done).is_ok());
    assert_eq!(talk(&mut a, &mut p, 0), [News::Acted { answer: false, well: true }, News::Missed { uid: other, who: "Ben".into() }, News::Gone(uid)]);
    // The caller has given up first: nothing is written.
    let uid = p.post(Post::call("Mum"));
    talk(&mut a, &mut p, 0);
    a.act(uid, true);
    p.remove(uid);
    let (_, d) = p.next().unwrap();
    a.on_source(&d, 0);
    assert_eq!(a.next(0), None);
}

#[test]
fn an_app_that_is_off_says_nothing_but_its_name() {
    let (mut a, mut p) = (Ancs::new(all()), Iphone::new(100));
    let post = |p: &mut Iphone| p.post(Post { app: WHATSAPP, title: "Zoe", text: "secret", ..Post::default() });
    let app = app_number(WHATSAPP.0);
    a.allow(Allowed { others: false, ..all() });
    post(&mut p);
    assert_eq!(talk(&mut a, &mut p, 0), [News::App { app, name: "WhatsApp".into() }]);
    assert!(p.asked.iter().all(|q| *q == APP_ID), "its text has not been asked for");
    // Nobody asks for the name again, whatever becomes of the app.
    post(&mut p);
    assert_eq!(talk(&mut a, &mut p, 0), []);
    a.allow(Allowed { apps: Some(vec![(app, true)]), ..all() });
    let uid = post(&mut p);
    assert_eq!(talk(&mut a, &mut p, 0), [News::Message { uid, app, from: "Zoe".into(), text: "secret".into(), quiet: false }]);
    a.allow(Allowed { apps: Some(vec![(app, false)]), ..all() });
    p.asked.clear();
    post(&mut p);
    assert_eq!(talk(&mut a, &mut p, 0), []);
    assert_eq!(p.asked, [APP_ID]);
}

#[test]
fn a_new_app_says_its_name_and_then_what_it_has_to_say() {
    let (mut a, mut p) = (Ancs::new(all()), Iphone::new(100));
    let app = app_number(WHATSAPP.0);
    let post = |p: &mut Iphone| p.post(Post { app: WHATSAPP, title: "Zoe", text: "Hello", ..Post::default() });
    let said = |uid| News::Message { uid, app, from: "Zoe".into(), text: "Hello".into(), quiet: false };
    // Two at once: the name comes once, and before both.
    let (one, two) = (post(&mut p), post(&mut p));
    assert_eq!(talk(&mut a, &mut p, 0), [News::App { app, name: "WhatsApp".into() }, said(one), said(two)]);
    // Switched off between the question for the name and that for the text.
    let uid = post(&mut p);
    while let Some((_, d)) = p.next() {
        a.on_source(&d, 0);
    }
    let q = a.next(0).unwrap();
    a.on_taken(p.control(&q).is_ok());
    while let Some((_, d)) = p.next() {
        a.on_data(&d);
    }
    assert!(a.waiting.contains(&Ask::Text { uid, app, quiet: false }));
    a.allow(Allowed { apps: Some(vec![(app, false)]), ..all() });
    assert_eq!(talk(&mut a, &mut p, 0), []);
}

#[test]
fn do_not_disturb_asks_nothing_at_all() {
    let (mut a, mut p) = (Ancs::new(Allowed::default()), Iphone::new(100));
    p.post(Post::message("Anna", "hello"));
    p.post(Post::call("Mum"));
    p.post(Post::missed("Mum"));
    p.post(Post { app: CALENDAR, title: "Dentist", ..Post::default() });
    assert_eq!(talk(&mut a, &mut p, 0), []);
    assert!(p.asked.is_empty());
    // Switched on while questions wait: they are not asked any more, and an answer that is on its way is not shown.
    a.allow(all());
    p.post(Post::call("Mum"));
    p.post(Post::message("Anna", "hello"));
    while let Some((_, d)) = p.next() {
        a.on_source(&d, 0);
    }
    let q = a.next(0).unwrap();
    a.allow(Allowed::default());
    a.on_taken(p.control(&q).is_ok());
    assert_eq!(talk(&mut a, &mut p, 0), []);
    assert_eq!(p.asked.len(), 1);
}

#[test]
fn what_was_there_before_is_left_alone_and_the_burst_waited_for() {
    let (mut a, mut p) = (Ancs::new(all()), Iphone::new(100));
    for i in 0..40 {
        p.post(Post { old: true, ..Post::message("Old", &format!("{i}")) });
    }
    let call = p.post(Post { old: true, ..Post::call("Mum") });
    while let Some((_, d)) = p.next() {
        a.on_source(&d, 1000);
    }
    assert_eq!((a.next(1000), a.next(1600)), (None, None));
    // Only the call still matters.
    assert_eq!(talk(&mut a, &mut p, 1800), [News::Ring { uid: call, who: "Mum".into(), acts: true }]);
    let uid = p.post(Post::message("Anna", "new"));
    assert!(matches!(&talk(&mut a, &mut p, 1801)[..], [News::Message { uid: u, .. }] if *u == uid));
}

#[test]
fn a_silent_iphone_is_asked_twice_and_not_forever() {
    let (mut a, mut p) = (Ancs::new(all()), Iphone::new(100));
    let post = |p: &mut Iphone, a: &mut Ancs, t: &str| {
        p.post(Post::call(t));
        let (_, d) = p.next().unwrap();
        a.on_source(&d, 0);
    };
    post(&mut p, &mut a, "First");
    post(&mut p, &mut a, "Second");
    let q = a.next(0).unwrap();
    // Not even taken yet: nothing else may be asked.
    assert_eq!(a.next(60_000), None);
    a.on_taken(true);
    assert_eq!(a.next(4_000), None);
    assert_eq!(a.next(5_000), Some(q.clone()), "once more");
    a.on_taken(true);
    // The answer to the first try comes late, and that to the second still later: it does not harm the next question.
    p.control(&q).unwrap();
    let late: Vec<_> = core::iter::from_fn(|| p.next()).collect();
    late.iter().for_each(|(_, d)| a.on_data(d));
    assert!(matches!(a.news(), Some(News::Ring { who, .. }) if who == "Second"));
    let q = a.next(5_100).unwrap();
    a.on_taken(true);
    late.iter().for_each(|(_, d)| a.on_data(d));
    p.control(&q).unwrap();
    while let Some((_, d)) = p.next() {
        a.on_data(&d);
    }
    assert!(matches!(a.news(), Some(News::Ring { who, .. }) if who == "First"));
    assert_eq!(a.next(5_200), None);
    // Never answered at all: the next one has its turn.
    post(&mut p, &mut a, "Third");
    assert!(a.next(6_000).is_some());
    a.on_taken(true);
    assert!(a.next(11_000).is_some());
    a.on_taken(true);
    assert_eq!(a.next(16_000), None);
    post(&mut p, &mut a, "Fourth");
    assert!(a.next(16_001).is_some());
}

#[test]
fn a_question_that_is_refused_is_dropped() {
    let (mut a, mut p) = (Ancs::new(all()), Iphone::new(100));
    let uid = p.post(Post::message("Anna", "gone at once"));
    let (_, d) = p.next().unwrap();
    a.on_source(&d, 0);
    p.remove(uid);
    // The iPhone does not know it any more, and the word of that comes after the question.
    let q = a.next(0).unwrap();
    assert_eq!(p.control(&q), Err(0xA2));
    a.on_taken(false);
    assert_eq!(talk(&mut a, &mut p, 1), []);
    let uid = p.post(Post::message("Anna", "stays"));
    assert!(matches!(&talk(&mut a, &mut p, 2)[..], [News::Message { uid: u, .. }] if *u == uid));
}

#[test]
fn what_is_read_before_the_answer_comes_is_not_shown() {
    let (mut a, mut p) = (Ancs::new(all()), Iphone::new(20));
    let uid = p.post(Post::call("Mum"));
    let (_, d) = p.next().unwrap();
    a.on_source(&d, 0);
    let q = a.next(0).unwrap();
    a.on_taken(p.control(&q).is_ok());
    // Taken on the iPhone: the word of that overtakes the name.
    let answer: Vec<_> = core::iter::from_fn(|| p.next()).collect();
    p.remove(uid);
    let (_, d) = p.next().unwrap();
    a.on_source(&d, 0);
    answer.iter().for_each(|(_, d)| a.on_data(d));
    assert!(a.news().is_none() && a.next(0).is_none());
    // And if the answer never comes, it is not asked again.
    let uid = p.post(Post::call("Mum"));
    let (_, d) = p.next().unwrap();
    a.on_source(&d, 0);
    assert!(a.next(0).is_some());
    a.on_taken(true);
    p.remove(uid);
    let (_, d) = p.next().unwrap();
    a.on_source(&d, 0);
    assert_eq!((a.next(4_999), a.next(5_000), a.open.is_none()), (None, None, true));
}

#[test]
fn texts_are_made_fit_for_one_line() {
    assert_eq!(tidy("\u{2068}Anna\u{2069}".as_bytes()), "Anna");
    assert_eq!(tidy(b"  two\n\nlines\t \r\n"), "two lines");
    assert_eq!(tidy(&"café".as_bytes()[..4]), "caf", "cut in the middle of a character");
    assert_eq!(tidy(&[0xff, b'a']), "\u{fffd}a");
    assert_eq!(tidy(b""), "");
    // Groups and letters have a second line.
    let (mut a, mut p) = (Ancs::new(all()), Iphone::new(100));
    p.post(Post { subtitle: "Ben", ..Post::message("Family", "On my way") });
    p.post(Post { subtitle: "Photo", ..Post::message("Zoe", "") });
    let texts: Vec<_> = talk(&mut a, &mut p, 0).into_iter().filter_map(|n| if let News::Message { text, .. } = n { Some(text) } else { None }).collect();
    assert_eq!(texts, ["Ben: On my way", "Photo"]);
}

#[test]
fn nothing_it_says_can_be_printed() {
    let n = News::Message { uid: 1, app: 0, from: "Anna".into(), text: "secret".into(), quiet: false };
    assert_eq!(format!("{n:?}"), "a message");
}

#[test]
fn a_flood_does_not_fill_the_memory() {
    let mut a = Ancs::new(all());
    for i in 0..10_000u32 {
        let mut d = vec![ADDED, 0, if i == 100 { INCOMING } else { 4 }, 1];
        d.extend_from_slice(&i.to_le_bytes());
        a.on_source(&d, 0);
    }
    assert_eq!(a.waiting.len(), MOST_WAITING);
    assert!(a.waiting.contains(&Ask::Ring { uid: 100, acts: false }), "the call is still there");
    a.next(0);
    for _ in 0..1000 {
        a.on_data(&[0; 100]);
        assert!(a.answer.len() <= LONGEST);
    }
}
