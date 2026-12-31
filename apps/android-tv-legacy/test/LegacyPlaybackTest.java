package dev.dragonfly.tv.legacy;

import static dev.dragonfly.tv.legacy.LegacyPlaybackPolicy.Action.*;
import static dev.dragonfly.tv.legacy.LegacyPlaybackPolicy.PlayerLifecycleState.*;
import dev.dragonfly.tv.legacy.LegacyPlaybackPolicy.Key;

public final class LegacyPlaybackTest {
    private static int count;
    private static void check(boolean ok, String scenario) {
        if (!ok) throw new AssertionError(scenario);
        ++count;
    }

    private static void pauseDuringReconnect() {
        LegacyPlaybackPolicy p = new LegacyPlaybackPolicy();
        check(p.key(Key.PAUSE, false, true) == PAUSE_PENDING_RECONNECT, "media pause cancels live reconnect");
        check(p.userPaused && !p.interruptedByAudio && !p.mayReconnect(true, true), "timer cannot resume playback");
        check(p.key(Key.PAUSE, false, false) == NONE, "repeated pause after cancellation");
        check(p.key(Key.PLAY, false, false) == START, "explicit play after cancellation");

        p = new LegacyPlaybackPolicy();
        p.interrupt(true);
        check(p.key(Key.PAUSE, false, true) == PAUSE_PENDING_RECONNECT, "unplug while waiting for focus");
        check(p.userPaused && !p.interruptedByAudio && !p.gain(), "focus gain after unplug cannot restart");
        p = new LegacyPlaybackPolicy();
        check(p.key(Key.PAUSE, false, false) == NONE && p.userPaused, "idle without pending reconnect");
        for (LegacyPlaybackPolicy.PlayerLifecycleState state : LegacyPlaybackPolicy.PlayerLifecycleState.values()) {
            p = new LegacyPlaybackPolicy();
            p.state = state;
            check(p.key(Key.PAUSE, false, false) != START && p.key(Key.PAUSE, true, true) != START,
                    "pause never starts in " + state);
        }
    }

    private static void toggleDuringReconnect() {
        LegacyPlaybackPolicy p = new LegacyPlaybackPolicy();
        check(p.key(Key.PLAY, false, true) == START, "dedicated play reconnects immediately");
        p = new LegacyPlaybackPolicy();
        check(p.key(Key.TOGGLE, false, true) == PAUSE_PENDING_RECONNECT, "toggle cancels active reconnect");
        check(p.userPaused && !p.interruptedByAudio, "toggle records explicit pause");
        check(!p.mayReconnect(true, true) && !p.gain(), "timer and focus cannot undo toggle");
        check(p.key(Key.TOGGLE, false, false) == START, "second toggle explicitly resumes");

        for (boolean unplug : new boolean[]{false, true}) {
            for (Key resume : new Key[]{Key.TOGGLE, Key.PLAY}) {
                p = new LegacyPlaybackPolicy();
                // The noisy receiver also sends PAUSE, including during a transient focus loss.
                if (unplug) p.interrupt(true);
                String source = unplug ? "noisy" : "pause";
                check(p.key(Key.PAUSE, false, true) == PAUSE_PENDING_RECONNECT, source + " cancels timer");
                check(!p.gain() && !p.mayReconnect(true, true), source + " blocks automatic restore");
                check(p.key(Key.PAUSE, false, false) == NONE && p.userPaused, source + " stays paused");
                check(p.key(resume, false, false) == START, source + " resumes via " + resume);
            }
        }
        p = new LegacyPlaybackPolicy();
        p.interrupt(false);
        check(!p.gain() && !p.mayReconnect(true, true), "permanent focus loss blocks reconnect");
    }

    public static void main(String[] args) {
        pauseDuringReconnect();
        toggleDuringReconnect();
        LegacyPlaybackPolicy p = new LegacyPlaybackPolicy();
        check(!p.mayStart(true, true), "idle");
        p.interrupt(true);
        check(!p.mayReconnect(true, true), "live reconnect waits for transient loss");
        check(p.gain() && p.mayReconnect(true, true), "live can reconnect on focus gain");
        check(!p.mayReconnect(false, true), "reconnect cannot cross lifecycle pause");
        p.userPaused = true;
        check(!p.mayReconnect(true, true), "user paused while reconnect was pending");
        p.userPaused = false;
        p.state = PREPARING;
        check(p.key(Key.PLAY, false) == NONE, "play during prepare");
        check(p.key(Key.TOGGLE, false) == PAUSE, "pause during prepare");
        check(!p.maySave(false, false, 0, 0), "unprepared exit");
        p.interrupt(true);
        p.state = READY;
        check(!p.mayStart(true, true), "interrupted during prepare");
        check(p.gain() && p.mayStart(true, true), "focus regained");
        check(!p.mayStart(false, true) && !p.mayStart(true, false), "background and surface");
        check(p.key(Key.PLAY, true) == NONE && p.key(Key.TOGGLE, true) == PAUSE, "ready keys");
        check(!p.maySave(false, true, 0, 0), "unknown zero");
        check(!p.maySave(true, true, 20, 30), "live never writes");
        check(p.maySave(false, true, 0, 120000), "valid zero seek");
        p.audioDucked = true;
        p.state = PREPARING;
        check(p.effectiveVolume() == 0.25f, "new player inherits duck");
        p.state = READY;
        check(!p.gain() && p.effectiveVolume() == 1f, "unduck without restart");
        p.interrupt(true);
        p.userPaused = true;
        check(!p.gain() && !p.mayStart(true, true), "manual pause wins");
        p.interrupt(false);
        check(!p.gain() && p.key(Key.PLAY, false) == START, "noisy requires explicit play");
        p.userPaused = false;
        p.introMs = 30000;
        p.outroMs = 10000;
        check(!p.validMarkers(40000) && !p.validMarkers(0) && !p.validMarkers(5000), "overlap and short");
        check(!LegacyPlaybackPolicy.validMarkers(Long.MAX_VALUE, Long.MAX_VALUE, 5), "overflow");
        check(p.startPosition(0, 0) == 0 && !p.introSkipApplied, "defer unknown");
        for (int i = 0; i < 3; i++) {
            p.resetEpisode();
            p.state = READY;
            check(p.startPosition(0, 120000) == 30000, "intro on replay");
            check(p.startPosition(0, 120000) == 0, "rewind allowed");
            check(!p.consumeEnd(109999, 120000, false), "early");
            check(p.consumeEnd(110000, 120000, false), "advance");
            check(!p.consumeEnd(120000, 120000, true), "ignore duplicate end");
            check(!p.mayStart(true, true) && p.key(Key.PLAY, false) == REPLAY && p.key(Key.TOGGLE, false) == REPLAY,
                    "failed next stays completed");
        }
        p.state = ERROR;
        check(p.startPosition(118000, 120000) == 118000, "near-end surface rebind preserves position");
        p.resetEpisode();
        check(p.startPosition(118000, 120000) == 30000, "fresh near-end history restarts with intro");
        check(!p.mayStart(true, true) && p.key(Key.PLAY, false) == RETRY, "error retry only");
        check(!LegacyPlaybackPolicy.current(1, 2, true) && !LegacyPlaybackPolicy.current(2, 2, false), "late callbacks");

        LegacySubtitleParser srt = new LegacySubtitleParser("\ufeff1\r\n00:00:01,025 --> 00:00:06,000\r\n<b>甲</b>\r\n乙\r\n\r\n"
                + "2\n00:00:03,000 --> 00:00:04,000\nshort\n");
        check(srt.textAt(1024, 0).isEmpty(), "before");
        check(srt.textAt(1025, 0).equals("甲\n乙"), "SRT multiline HTML");
        check(srt.textAt(3000, 0).equals("short"), "binary search");
        check(srt.textAt(4000, 0).equals("甲\n乙"), "overlap");
        check(srt.textAt(6000, 0).isEmpty(), "end exclusive");
        check(srt.textAt(3499, 500).equals("甲\n乙"), "positive delay");
        check(srt.textAt(2500, -500).equals("short"), "negative delay");
        LegacySubtitleParser vtt = new LegacySubtitleParser("WEBVTT\n\nid\n00:01.50 --> 00:03.900 align:start\n<c>ok &amp; 好</c>\n");
        check(vtt.textAt(1500, 0).equals("ok & 好"), "VTT settings and entities");
        check(new LegacySubtitleParser("bad\n00:04.000 --> 00:03.000\ninvalid").isEmpty(), "bad cues");
        System.out.println(count + " assertions passed");
    }
}
