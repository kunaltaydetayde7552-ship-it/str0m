use std::net::Ipv4Addr;
use std::time::{Duration, Instant};

use str0m::media::{Direction, MediaKind};
use str0m::{Candidate, Input, Output, Rtc, RtcConfig};

mod common;

const FAR: Duration = Duration::from_secs(1);

fn host(a: [u8; 4], port: u16) -> Candidate {
    Candidate::host((Ipv4Addr::from(a), port).into(), "udp").unwrap()
}

fn rtc(ice_lite: bool, now: Instant) -> Rtc {
    RtcConfig::new().set_ice_lite(ice_lite).build(now)
}

/// Poll until `Output::Timeout`, returning the number of transmits and the timeout.
fn drain(rtc: &mut Rtc) -> (usize, Instant) {
    let mut sent = 0;
    loop {
        match rtc.poll_output().unwrap() {
            Output::Timeout(t) => return (sent, t),
            Output::Transmit(_) => sent += 1,
            Output::Event(_) => {}
        }
    }
}

/// Offerer with `offerer_lite`, answered by an Rtc with `answerer_lite`. Returns the
/// answerer after `accept_offer`, with nothing yet fed to it other than the offer.
fn answer_data_channel_offer(offerer_lite: bool, answerer_lite: bool, now: Instant) -> Rtc {
    let mut l = rtc(offerer_lite, now);
    l.add_local_candidate(host([1, 1, 1, 1], 1000));
    let mut change = l.sdp_api();
    change.add_channel("ch".into());
    let (offer, _pending) = change.apply().unwrap();

    let mut r = rtc(answerer_lite, now);
    r.add_local_candidate(host([2, 2, 2, 2], 2000));
    r.sdp_api().accept_offer(offer).unwrap();
    r
}

#[test]
fn ice_lite_offerer_gets_checks() {
    common::init_crypto_default();
    let now = Instant::now();
    let mut l = RtcConfig::new().set_ice_lite(true).build(now);
    l.add_local_candidate(host([1, 1, 1, 1], 1000));
    let mut ch = l.sdp_api();
    ch.add_media(MediaKind::Video, Direction::RecvOnly, None, None, None);
    let (offer, _pending) = ch.apply().unwrap();

    let mut r = Rtc::new(now);
    r.add_local_candidate(host([2, 2, 2, 2], 2000));
    r.sdp_api().accept_offer(offer).unwrap();
    let (sent, timeout) = drain(&mut r);
    assert!(
        sent > 0 || timeout < now + FAR,
        "no check sent and next timeout is {:?} away",
        timeout - now
    );
}

#[test]
fn full_ice_answerer_first_timeout_is_now_and_sends_check() {
    common::init_crypto_default();
    let now = Instant::now();

    for offerer_lite in [true, false] {
        let mut r = answer_data_channel_offer(offerer_lite, false, now);
        let (_, timeout) = drain(&mut r);
        assert!(
            timeout <= now,
            "offerer_lite={offerer_lite}: first timeout is {:?} away",
            timeout - now
        );

        // The deadline fed back as Input::Timeout lets ICE send its first binding request.
        r.handle_input(Input::Timeout(timeout)).unwrap();
        let (sent, _) = drain(&mut r);
        assert_eq!(sent, 1, "offerer_lite={offerer_lite}: expected one check");
    }
}

#[test]
fn ice_lite_answerer_has_no_immediate_timeout() {
    common::init_crypto_default();
    let now = Instant::now();

    // Two ICE-lite peers are rejected by SDP, so only a full ICE offerer is possible.
    let mut r = answer_data_channel_offer(false, true, now);
    let (sent, timeout) = drain(&mut r);
    assert_eq!(sent, 0);
    assert!(
        timeout > now + FAR,
        "ICE-lite never checks, got timeout {:?} away",
        timeout - now
    );
}

#[test]
fn first_timeout_is_not_repeated_after_it_is_handled() {
    common::init_crypto_default();
    let now = Instant::now();

    for offerer_lite in [true, false] {
        let mut r = answer_data_channel_offer(offerer_lite, false, now);
        let (_, timeout) = drain(&mut r);
        r.handle_input(Input::Timeout(timeout)).unwrap();
        let (_, next) = drain(&mut r);
        assert!(
            next > timeout,
            "offerer_lite={offerer_lite}: timeout is stuck at now after it was handled"
        );
    }
}

#[test]
fn candidate_pair_invalidates_cached_timeout() {
    common::init_crypto_default();
    let now = Instant::now();

    for ice_lite in [false, true] {
        // Both orders in which the pair can appear.
        for local_first in [true, false] {
            let mut r = rtc(ice_lite, now);

            // Begin with drained readiness and a cached timeout that is far away.
            let (sent, timeout) = drain(&mut r);
            assert_eq!(sent, 0);
            assert!(timeout > now + FAR);

            let (first, second) = if local_first { (0, 1) } else { (1, 0) };
            let add = |r: &mut Rtc, which: usize| {
                if which == 0 {
                    r.add_local_candidate(host([2, 2, 2, 2], 2000));
                } else {
                    r.add_remote_candidate(host([1, 1, 1, 1], 1000));
                }
            };

            // A single candidate is not a pair; the cached timeout stays valid.
            add(&mut r, first);
            let (_, timeout) = drain(&mut r);
            assert!(
                timeout > now + FAR,
                "ice_lite={ice_lite} local_first={local_first}: no pair yet"
            );

            // Completing the pair must invalidate the cache for full ICE only.
            add(&mut r, second);
            let (_, timeout) = drain(&mut r);
            if ice_lite {
                assert!(timeout > now + FAR, "ice_lite: ICE-lite never checks");
            } else {
                assert!(
                    timeout <= now,
                    "local_first={local_first}: pair added but timeout is {:?} away",
                    timeout - now
                );
            }
        }
    }
}
