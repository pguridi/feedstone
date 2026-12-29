//! Which feeds an AI outside gets only when the user allows it.

use feedstone_core::catalogue;
use feedstone_core::sources::{looks_private, may_be_private};

use crate::common::{Dice, url};

/// Usual addresses of public feeds, one on each line.
const PUBLIC: &str = include_str!("../public_addresses.txt");

#[test]
fn a_secret_in_an_address_is_noticed() {
    for link in [
        "https://a.example/feed?token=x",
        "https://a.example/feed/private/x",
        "https://a.example/3e2f1c8a-7f0b-4f3e-9d53-0b8f6d1f2a11",
        "https://a.example/feeds/3E2F1C8A-7F0B-4F3E-9D53-0B8F6D1F2A11.rss",
        "https://a.example/feed?id=3e2f1c8a-7f0b-4f3e-9d53-0b8f6d1f2a11",
        "https://a.example/feed?pass=x",
        "https://a.example/feed?a=1&Code=x",
        "https://a.example/feed?session=1",
        "https://a.example/feed?user-hash=x",
        "https://a.example/feed?k=a1b2c3d4",
        "https://a.example/feed?p=a1b2c3d4",
        "https://a.example/feeds/kqzvwxjhgfpdmtbn",
        "https://a.example/feeds/KqZvwXjhGfpDmtBn.rss",
        "https://a.example/feed?anything=kqzvwxjhgfpdmtbn",
        "https://a.example/feeds/a1b2c3d4e5f6",
        "https://a.example/feeds/Ab3-xY_9kLm-Qw7_zR2tVb-Hq",
        "https://a.example/feeds/%6bqzvwxjhgfpdmtbn",
        "https://a.example/feed?pw=x",
        "https://a.example/feed?email=somebody",
        "https://a.example/feed?ticket=1",
        "https://a.example/feed?access=x",
        "https://a.example/feed?uuid=1",
        "https://a.example/secret/feed",
        "https://a.example/Members/feed",
        "https://a.example/feeds/ade0a3bed126",
        "https://a.example/feeds/ADE0A3BED126",
        "https://a.example/feeds/aB3dEfGhinKL",
        "https://intranet.company.example/feed",
        "https://news.corp.company.example/feed",
        "https://www.youtube.com/feeds/videos.xml?channel_id=UCabcdefghij1234567890ab&pass=x",
    ] {
        assert!(may_be_private(&url(link)), "{link}");
    }
    for link in [
        "https://a.example/?p=12345678",
        "https://a.example/feed?code=",
        "https://a.example/corporate/internal-combustion-engines/feed",
        "https://a.example/feed?s=artificialintelligencenews",
        "https://a.example/20261227202612272026",
        "https://a.example/TheHackersNews",
        "https://a.example/TheRedAndBigCat",
        "https://a.example/our-members-secrets/feed",
    ] {
        assert!(!may_be_private(&url(link)), "{link}");
    }
}

/// Nobody should have to allow a feed that the app offers.
#[test]
fn no_feed_of_the_catalogue_may_be_private() {
    for feed in catalogue::feeds() {
        for link in [&feed.url].into_iter().chain(&feed.also) {
            assert!(!may_be_private(link), "{link}");
        }
    }
}

/// These public ones are wrong: the user has to allow them. The first group looks private everywhere in the app.
#[test]
fn few_usual_addresses_are_taken_for_private() {
    let known = [
        "https://www.reddit.com/r/explainlikeimfive/comments/",
        "https://pubmed.ncbi.nlm.nih.gov/rss/search/",
        "https://news.google.com/rss/topics/",
        "https://feeds.soundcloud.com/users/",
        "https://feeds.acast.com/public/shows/5e7b777ba085cbe7192b0607",
        "https://www.ivoox.com/feed_fg_f1100471_filtro_1.xml",
        "https://bsky.app/profile/did:plc:",
        "https://kill-the-newsletter.com/feeds/",
        "https://ru.wikipedia.org/wiki/",
    ];
    let only_for_ai = [
        "https://feeds.acast.com/public/shows/f5b64019-",
        "https://feeds.redcircle.com/",
        "https://www.omnycontent.com/d/playlist/",
    ];
    let mut wrong = vec![];
    for link in PUBLIC.lines() {
        let is_known = known.iter().any(|start| link.starts_with(start));
        assert_eq!(looks_private(&url(link)), is_known, "{link}");
        if may_be_private(&url(link)) && !is_known {
            wrong.push(link);
        }
    }
    assert_eq!(PUBLIC.lines().count(), 230);
    assert_eq!(wrong.len(), only_for_ai.len(), "{wrong:#?}");
    for (link, start) in wrong.iter().zip(only_for_ai) {
        assert!(link.starts_with(start), "{link}");
    }
}

/// Of made-up tokens. The short ones and those of letters only are the hardest to tell from words.
#[test]
fn most_tokens_are_noticed() {
    const HEX: &str = "0123456789abcdef";
    const SMALL: &str = "abcdefghijklmnopqrstuvwxyz";
    const ALL: &str = "abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789";
    const WITH_SIGNS: &str = "abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789-_";
    let mut dice = Dice(0x9e37_79b9_7f4a_7c15);
    for (letters, length, least) in [
        (HEX, 12, 98),
        (HEX, 16, 98),
        (HEX, 32, 100),
        (ALL, 12, 95),
        (ALL, 16, 97),
        (ALL, 22, 99),
        (SMALL, 16, 92),
        (SMALL, 24, 96),
        (WITH_SIGNS, 22, 95),
        (WITH_SIGNS, 32, 99),
    ] {
        let mut token = || -> String {
            let mut one = || {
                let position = dice.below(letters.len() as u64) as usize;
                char::from(letters.as_bytes()[position])
            };
            (0..length).map(|_| one()).collect()
        };
        let links = (0..2000).map(|_| url(&format!("https://a.example/feed/{}", token())));
        let noticed = links.filter(may_be_private).count() / 20;
        println!("{length} of {}: {noticed} %", letters.len());
        assert!(
            noticed >= least,
            "{length} of {}: {noticed} %",
            letters.len()
        );
    }
}
