// Node >= 22.13. Exercise the actual ArkTS source, with only the N-API binary replaced.
import test from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { stripTypeScriptTypes } from 'node:module';
const root = new URL('../entry/src/main/', import.meta.url);
const source = name => readFileSync(new URL(name, root), 'utf8');
const moduleUrl = body => 'data:text/javascript;base64,' +
  Buffer.from(stripTypeScriptTypes(body)).toString('base64');
const policy = moduleUrl(source('ets/bridge/PlaybackPolicy.ets'));
const bridge = moduleUrl(source('ets/bridge/OmniBoxBridge.ets')
  .replace("import omniboxNative from 'libomnibox_napi.so';", 'const omniboxNative = globalThis.native;'));
globalThis.native = {};
const { TapSequence, doubleTapSeconds, validMarkers, EpisodePolicy, PlaybackIntent, PlaybackJournal,
  validSubtitleUrl } = await import(policy);
const { OmniBoxBridge, formatDurationMs, humanizeHarmonyError, matchEpisodeIndexForSource,
  isSameEpisodeName } = await import(bridge);

test('JSON manifest is also valid JSON5 and permits an audio task', () => {
  const { module } = JSON.parse(source('module.json5'));
  assert.ok(module.requestPermissions.some(p => p.name === 'ohos.permission.KEEP_BACKGROUND_RUNNING'));
  assert.ok(module.abilities.find(a => a.name === 'EntryAbility').backgroundModes.includes('audioPlayback'));
});
test('30% and 70% are inside the middle playback zone', () => {
  assert.deepEqual([0, 29, 30, 70, 71, 100].map(x => doubleTapSeconds(x, 100)), [-10,-10,0,0,10,10]);
  assert.equal(doubleTapSeconds(99, 0), 0);
});
test('single tap settles only once', () => {
  const t = new TapSequence();
  t.down(0);
  assert.equal(t.up(30), 1);
  const v = t.version;
  assert.equal(t.consumeSingle(v), true);
  assert.equal(t.consumeSingle(v), false);
});
test('double tap consumes the first delayed HUD callback', () => {
  const t = new TapSequence();
  t.down(0);
  t.up(20);
  const first = t.version;
  t.down(150);
  assert.equal(t.consumeSingle(first), false);
  assert.equal(t.up(280), 2);
  assert.equal(t.consumeSingle(first), false);
});
test('second press turned drag, cancellation or long hold cannot flip HUD', () => {
  for (const cancel of [true, false]) {
    const t = new TapSequence();
    t.down(0);
    t.up(10);
    const first = t.version;
    t.down(100);
    if (cancel) t.cancel();
    assert.equal(t.consumeSingle(first), false);
    assert.equal(t.up(600), 0);
  }
});
test('unknown, overlapping and short durations never auto skip', () => {
  const ep = new EpisodePolicy();
  assert.equal(ep.start(0,0,30000,20000), 0);
  assert.equal(ep.introSkipApplied, false);
  assert.equal(ep.start(0,45000,30000,20000), 0);
  assert.equal(ep.finish(false,44000,45000,30000,20000), false);
  assert.equal(validMarkers(50000,30000,20000), false);
  assert.equal(validMarkers(50000,-1,20000), false);
});
test('intro once per playback, never pulls a manual rewind forward', () => {
  const ep = new EpisodePolicy();
  assert.equal(ep.start(0,120000,30000,10000), 30000);
  assert.equal(ep.start(2000,120000,30000,10000), 2000);
  assert.equal(new EpisodePolicy().start(47000,120000,30000,10000), 47000);
});
test('outro, natural EOF and failed next resolution consume exactly one end', () => {
  const ep = new EpisodePolicy();
  assert.equal(ep.finish(false,109999,120000,30000,10000), false);
  assert.equal(ep.finish(false,110000,120000,30000,10000), true);
  assert.equal(ep.finish(true,120000,120000,30000,10000), false);
  assert.equal(ep.completed, true);
  assert.equal(ep.finish(false,119000,120000,30000,10000), false);
});
test('terminal replay re-arms intro, manual rewind stays at chosen position', () => {
  const ep = new EpisodePolicy();
  ep.finish(true,100,100,0,0);
  ep.rewind();
  assert.equal(ep.start(12,100,30,5),12);
  assert.equal(ep.completed, false);
  for (let i = 0; i < 2; ++i) {
    const replay = new EpisodePolicy();
    assert.equal(replay.start(0,100,30,5),30);
    assert.equal(replay.finish(true,100,100,30,5),true);
  }
});
test('lifecycle and manual pause are independent', () => {
  const intent = new PlaybackIntent();
  intent.setVisible(false,false);
  assert.equal(intent.mayPlay(true,false,false),false);
  assert.equal(intent.setVisible(true,false),true);
  assert.equal(intent.mayPlay(true,false,false),true);
  intent.pause();
  intent.setVisible(false,false);
  assert.equal(intent.setVisible(true,false),false);
  assert.equal(intent.mayPlay(true,false,false),false);
});
test('background audio or PiP keep output, terminal and preparing always block it', () => {
  const intent = new PlaybackIntent();
  intent.setVisible(false,true);
  assert.equal(intent.mayPlay(true,false,true),true);
  assert.equal(intent.mayPlay(false,false,true),false);
  assert.equal(intent.mayPlay(true,true,true),false);
});
test('duck survives stream replacement, unplug beats focus regain', () => {
  const intent = new PlaybackIntent();
  intent.audioDucked = true;
  assert.deepEqual([intent.volume(),intent.volume()],[0.25,0.25]);
  intent.interruptedByAudio = true;
  assert.equal(intent.mayPlay(true,false,true),false);
  assert.equal(intent.resumeAudio(),true);
  assert.equal(intent.volume(),1);
  intent.interruptedByAudio = true;
  intent.pause();
  assert.equal(intent.resumeAudio(),false);
  assert.equal(intent.mayPlay(true,false,true),false);
});
test('subtitle URL accepts HTTP(S) with signed query only, rejects malformed hosts', () => {
  for (const url of ['https://a.b/字幕.srt?token=34%23','http://localhost:8888/test.vtt','HTTPS://[::1]/a.srt'])
    assert.ok(validSubtitleUrl(url));
  for (const url of ['javascript:alert(1)','file:///a','ftp://a','http://','http:///a','https://a b','https://x:70000','http://user@x','http://a\nb','http://a\\evil'])
    assert.equal(validSubtitleUrl(url),false,url);
});
test('an unprepared candidate or late callback cannot replace the committed snapshot', () => {
  const j = new PlaybackJournal();
  const a = {streamUrl:'a', episodeIndex:1, playFlag:'src', positionMs:47000};
  const b = {streamUrl:'b', episodeIndex:2, playFlag:'new', positionMs:0};
  j.generation++;
  assert.ok(j.record(1,true,a));
  j.generation++;
  assert.equal(j.record(2,false,b),false);
  assert.equal(j.record(1,true,b),false);
  assert.deepEqual(j.committed,a);
  assert.ok(j.record(2,true,b));
  assert.deepEqual(j.committed,b);
});
test('history queue serializes writes before reads', async () => {
  const events = [];
  globalThis.native.saveHistory = async raw => {
    const id = JSON.parse(raw).id;
    if (id === 1) await new Promise(resolve => setTimeout(resolve, 15));
    events.push(id);
    return '{"ok":true,"data":true}';
  };
  globalThis.native.listHistory = async () => {
    events.push('read');
    return '{"ok":true,"data":[]}';
  };
  await Promise.all([OmniBoxBridge.saveHistory({id:1}), OmniBoxBridge.saveHistory({id:2}), OmniBoxBridge.listHistory()]);
  assert.deepEqual(events,[1,2,'read']);
});
test('bridge avoids season mismatch or ambiguous title on source switch', () => {
  const src = {episodes:[{name:'S02E01'},{name:'S01E01'}]};
  assert.equal(matchEpisodeIndexForSource(src,'S01E01',0),1);
  assert.equal(matchEpisodeIndexForSource(src,'S03E01',0),-1);
  assert.equal(isSameEpisodeName('第 2 集','第2集'),true);
  assert.equal(matchEpisodeIndexForSource({episodes:[{name:'A'},{name:'A'}]},'A',0),-1);
});
test('duration and error messages retain the bridge behavior', () => {
  assert.equal(formatDurationMs(0,true),'00:00');
  assert.equal(formatDurationMs(3785000),'1:03:05');
  assert.match(humanizeHarmonyError(new Error('timeout'),'失败'), /超时/);
});

// Run Index's actual import and lifecycle methods with controllable N-API replies.
const indexLogic = source('ets/pages/Index.ets').split('  build()')[0]
  .replace(/^[\s\S]*?type MobileTab/, 'type MobileTab')
  .replace('@Entry\n@Component\nstruct Index', 'export class Index')
  .replaceAll('@State ', '');
const { Index } = await import(moduleUrl(
  'import { OmniBoxBridge, humanizeHarmonyError } from "' + bridge + '";\n' +
  'class Scroller {}\nconst AppStorage = {get:()=>undefined};\n' + indexLogic + '\n}\n'));
function importFixture(t) {
  const page = new Index();
  page.loadBundleVersion = page.restoreCoreState = page.refreshHistory =
    page.loadUpdatePreferencesAndAutoCheck = page.showToast = () => {};
  const requests = [];
  const homes = [];
  const home = Promise.withResolvers();
  globalThis.native.syncRepo = url => {
    const reply = Promise.withResolvers();
    requests.push({ url, ...reply });
    return reply.promise;
  };
  globalThis.native.getHome = async key => {
    homes.push(key);
    return homes.length === 1 ? home.promise : '{"ok":true,"data":{"items":[]}}';
  };
  globalThis.native.setHomeSite = async () => '{"ok":true,"data":true}';
  t.after(() => {
    page.aboutToDisappear();
    delete globalThis.native.syncRepo;
    delete globalThis.native.getHome;
    delete globalThis.native.setHomeSite;
  });
  return { page, requests, homes, home };
}
const repoReply = id => JSON.stringify({ok:true,data:{kind:'single_repo',repo:{id,name:id,sites:[{key:id}]}}});
test('repo import: repeated main, retry and sub-repo clicks share one in-flight request', async t => {
  const {page,requests,home,homes} = importFixture(t);
  page.repoUrlInput = 'https://repo/A';
  const first = page.importRepo();
  const retry = page.importRepo(page.lastFailedRepoUrl);
  const other = page.importRepo('https://repo/B','B');
  assert.deepEqual(requests.map(r => r.url),['https://repo/A']);
  await Promise.all([retry,other]);
  requests[0].resolve(repoReply('A'));
  await new Promise(resolve => setImmediate(resolve));
  assert.deepEqual(homes,['A']);
  assert.equal(page.repoImportLoading,true);
  await page.importRepo('https://repo/C');
  assert.equal(requests.length,1);
  home.resolve('{"ok":true,"data":{"items":[]}}');
  await first;
  assert.equal(page.repoImportLoading,false);
  assert.equal(page.activeSiteKey,'A');
});
for (const outcome of ['success','failure']) {
  test('repo import: stale ' + outcome + ' and finally cannot overwrite a newer generation', async t => {
    const {page,requests,home,homes} = importFixture(t);
    const stale = page.importRepo('https://repo/A');
    page.aboutToDisappear();
    await page.aboutToAppear();
    const latest = page.importRepo('https://repo/B');
    assert.equal(requests.length,2);
    requests[1].resolve(repoReply('B'));
    await new Promise(resolve => setImmediate(resolve));
    assert.deepEqual(homes,['B']);
    if (outcome === 'success') requests[0].resolve(repoReply('A'));
    else requests[0].reject(new Error('timeout'));
    await stale;
    assert.equal(page.activeRepo.id,'B');
    assert.deepEqual(page.sites,[{key:'B'}]);
    assert.deepEqual(homes,['B']);
    assert.equal(page.repoImportError,'');
    assert.equal(page.repoImportLoading,true);
    home.resolve('{"ok":true,"data":{"items":[]}}');
    await latest;
    assert.equal(page.repoImportLoading,false);
    assert.equal(page.activeSiteKey,'B');
  });
}

test('same text fallback handles SRT and WebVTT, overlap and multiline', async () => {
  const { parseSubtitle, subtitleAt } = await import(policy);
  const cues = parseSubtitle('WEBVTT\n\n00:01.25 --> 00:05.00 align:start\n<b>甲</b>\n乙\n\n1\n00:00:02,123 --> 00:00:03,000\n短句');
  assert.equal(subtitleAt(cues, 1249), '');
  assert.equal(subtitleAt(cues, 1250), '甲\n乙');
  assert.equal(subtitleAt(cues, 2123), '短句');
  assert.equal(subtitleAt(cues, 3000), '甲\n乙');
  assert.equal(subtitleAt(cues, 5000), '');
});
test('manifest points at a real route for each page', () => {
  const { module } = JSON.parse(source('module.json5'));
  const strings = JSON.parse(source('resources/base/element/string.json')).string;
  const ability = module.abilities[0];
  for (const ref of [module.description, ability.description, ability.label]) {
    assert.ok(strings.some(s => '$string:' + s.name === ref && s.value));
  }
  const colors = JSON.parse(source('resources/base/element/color.json')).color;
  assert.ok(colors.some(c => '$color:' + c.name === ability.startWindowBackground));
  const routes = JSON.parse(source('resources/base/profile/main_pages.json')).src;
  assert.deepEqual(routes,['pages/Index','pages/PlayerPage']);
  for (const path of routes) assert.match(source('ets/' + path + '.ets'), /@Entry/);
});

// Reuse the page's non-visual methods. Simulate only device callbacks, no ArkUI rendering.
const logic = source('ets/pages/PlayerPage.ets').split('  @Builder')[0]
  .replace(/^[\s\S]*?interface TrackRow/, 'interface TrackRow')
  .replace('@Entry\n@Component\nstruct PlayerPage', 'export class PlayerPage')
  .replace(/@StorageLink\('[^']+'\) (?:@Watch\('[^']+'\) )?|@State /g,'');
const hints = { INTERRUPT_HINT_DUCK: 1, INTERRUPT_HINT_UNDUCK: 2,
  INTERRUPT_HINT_PAUSE: 3, INTERRUPT_HINT_STOP: 4, INTERRUPT_HINT_RESUME: 5 };
const { PlayerPage } = await import(moduleUrl(
  'import { PlaybackIntent, PlaybackJournal, EpisodePolicy, TapSequence, validMarkers, validSubtitleUrl, parseSubtitle, subtitleAt } from "' + policy + '";\n' +
  'import { OmniBoxBridge, formatDurationMs, humanizeHarmonyError, matchEpisodeIndexForSource } from "' + bridge + '";\n' +
  'class XComponentController {}\nconst media = {SeekMode: {SEEK_CLOSEST: 2}, PlaybackSpeed: {SPEED_FORWARD_1_00_X: 1, SPEED_FORWARD_2_00_X: 2}};\n' +
  'const audio = {InterruptHint:' + JSON.stringify(hints) + ',AudioStreamDeviceChangeReason:{REASON_OLD_DEVICE_UNAVAILABLE:2}};\n' +
  logic + '\n}\n'));
function fixture(t) {
  const page = new PlayerPage();
  const events = [];
  const saved = [];
  globalThis.native.saveHistory = async raw => {
    saved.push(JSON.parse(raw));
    return '{"ok":true,"data":true}';
  };
  const player = {
    state:'playing', duration:120000,
    async play() { events.push('play'); this.state = 'playing'; },
    async pause() { events.push('pause'); this.state = 'paused'; },
    async release() { events.push('release'); },
    setSpeed(rate) { events.push(rate); },
    setVolume(value) { events.push(value); },
    seek(ms) { events.push(ms); },
    on() {}, off() {},
    async getTrackDescription() { return []; }
  };
  Object.assign(page,{avPlayer:player,streamUrl:'A',playFlag:'A',siteKey:'site',vodId:'movie',
    positionMs:47000,durationMs:120000,isPrepared:true,isPlaying:true,
    playSources:[{flag:'A',episodes:[{name:'1',url:'1'},{name:'2',url:'2'}]}]});
  page.record();
  t.after(() => {
    page.disposed = true;
    clearTimeout(page.hudHideTimer);
    clearTimeout(page.noticeHideTimer);
    clearTimeout(page.prepareTimer);
    clearTimeout(page.seekTimer);
    clearTimeout(page.tapTimer);
  });
  return { page, player, events, saved };
}
test('page: hidden while preparing never plays, only lifecycle resumes', async t => {
  const {page,player,events} = fixture(t);
  Object.assign(page, {isPlaying:false,isPrepared:false});
  player.state = 'prepared';
  page.onPageHide();
  await page.stateChanged(player,0,'prepared');
  assert.ok(!events.includes('play'));
  page.onPageShow();
  assert.equal(events.filter(x => x === 'play').length,1);
  page.pauseExplicit();
  page.onPageHide();
  page.onPageShow();
  assert.equal(events.filter(x => x === 'play').length,1);
});
test('page: PiP and background keep playback, hiding ends a temporary boost', t => {
  const { page,events } = fixture(t);
  page.nativePip = true;
  page.onPageHide();
  page.onPageShow();
  page.nativePip = false;
  page.backgroundPlayback = true;
  page.beginBoost();
  page.onPageHide();
  assert.deepEqual(events,[2,1]);
});
test('page: replacement inherits duck and unplug cancels a pending audio resume', async t => {
  const { page, player, events } = fixture(t);
  const old = {};
  player.on = (kind, handler) => { old[kind] = handler; };
  page.listenAudio(player,0);
  old.audioInterrupt({hintType:hints.INTERRUPT_HINT_DUCK});
  assert.equal(events.at(-1),0.25);
  const current = {};
  const second = {...player,state:'prepared',on:(kind, handler) => {current[kind]=handler;}};
  page.avPlayer = second;
  page.journal.generation++;
  page.listenAudio(second,1);
  await page.stateChanged(second,1,'prepared');
  assert.equal(events.filter(x=>x===0.25).length,2);
  old.audioInterrupt({hintType:hints.INTERRUPT_HINT_UNDUCK});
  assert.equal(page.intent.audioDucked,true);
  current.audioInterrupt({hintType:hints.INTERRUPT_HINT_PAUSE});
  current.audioOutputDeviceChangeWithInfo({changeReason:2});
  current.audioInterrupt({hintType:hints.INTERRUPT_HINT_RESUME});
  await new Promise(resolve=>setImmediate(resolve));
  assert.equal(second.state,'paused');
  assert.equal(page.intent.userPaused,true);
  assert.equal(page.intent.volume(),1);
  assert.equal(events.filter(x=>x==='play').length,1);
});
test('page: outlet error restores the last committed stream without candidate history', async t => {
  const { page,saved } = fixture(t);
  globalThis.native.resolvePlay = async () => '{"ok":true,"data":{"url":"B","headers":{}}}';
  const attempts = [];
  page.initAvPlayer = async () => {
    attempts.push(page.streamUrl);
    await page.persistProgress(true);
    return page.streamUrl === 'A';
  };
  await page.commitSourceSwitch({flag:'B',episodes:[{name:'2',url:'x'}]},0,false);
  assert.deepEqual(attempts,['B','A']);
  assert.equal(page.streamUrl,'A');
  assert.equal(page.positionMs,47000);
  assert.equal(page.isSwitching,false);
  assert.ok(saved.length > 0 && saved.every(h => h.position_ms === 47000 && h.play_flag === 'A'));
});
test('page: automatic next failure stays completed and never loops', async t => {
  const { page,saved } = fixture(t);
  let calls = 0;
  globalThis.native.resolvePlay = async () => {
    ++calls;
    return '{"ok":false,"error":"network"}';
  };
  page.outroMs = 10000;
  page.progress(110000);
  await new Promise(resolve => setImmediate(resolve));
  page.complete(true);
  page.progress(120000);
  assert.equal(calls,1);
  assert.equal(page.completed,true);
  assert.equal(page.failedNext,true);
  assert.equal(page.isSwitching,false);
  assert.equal(saved.at(-1).position_ms,120000);
  assert.equal(saved.at(-1).outro_skip_ms,10000);
});
test('page: stale native tracks and subtitle events cannot cross generations', async t => {
  const {page,player} = fixture(t);
  let event;
  player.on = (_,cb) => {event = cb;};
  player.selectTrack = async () => {};
  player.deselectTrack = async () => {};
  page.chooseSubtitle(1);
  await page.trackQueue;
  event({text:'good'});
  assert.equal(page.subtitleText,'good');
  const old = event;
  page.chooseSubtitle(-1);
  await page.trackQueue;
  old({text:'stale'});
  assert.equal(page.subtitleText,'');
  page.chooseSubtitle(2);
  await page.trackQueue;
  ++page.journal.generation;
  event({text:'wrong stream'});
  assert.equal(page.subtitleText,'');
});

test('page: a same-episode source switch keeps the latest clock and consumed intro', async t => {
  const { page } = fixture(t);
  page.episode.introSkipApplied = true;
  let finish;
  globalThis.native.resolvePlay = () => new Promise(resolve => { finish = resolve; });
  page.initAvPlayer = async () => true;
  const changing = page.commitSourceSwitch({flag:'B', episodes:[{url:'b',name:'1'}]},0,true);
  page.progress(49400);
  finish('{"ok":true,"data":{"url":"B"}}');
  await changing;
  assert.equal(page.pendingResumeMs,49400);
  assert.equal(page.episode.introSkipApplied,true);
});
test('page: leaving during resolution discards the next stream', async t => {
  const { page, saved } = fixture(t);
  let finish;
  globalThis.native.resolvePlay = () => new Promise(resolve => { finish = resolve; });
  const changing = page.commitSourceSwitch(page.playSources[0],1,false);
  page.aboutToDisappear();
  finish('{"ok":true,"data":{"url":"B"}}');
  await changing;
  await new Promise(resolve => setImmediate(resolve));
  assert.equal(page.streamUrl,'A');
  assert.ok(saved.length && saved.every(row => row.episode_index === 0));
});
test('page: an explicit rewind at EOF prepares paused at the chosen point', async t => {
  const { page,player,events } = fixture(t);
  page.playSources = [];
  page.complete(true);
  page.initAvPlayer = async () => {
    page.avPlayer = player;
    player.state = 'prepared';
    page.completed = false;
    await page.stateChanged(player,page.journal.generation,'prepared');
    return true;
  };
  page.seekToMs(47000);
  await new Promise(resolve => setImmediate(resolve));
  assert.ok(events.includes(47000));
  assert.ok(!events.includes('play'));
  page.playExplicit();
  assert.equal(events.at(-1),'play');
  assert.equal(page.positionMs,47000);
});

// Instantiate PlaybackSystem itself. Kit stubs expose the ordering of teardown and OS callbacks.
const kit = globalThis.kit = {
  avSession: { PlaybackState:{PLAYBACK_STATE_PLAY:'play',PLAYBACK_STATE_PAUSE:'pause'} },
  backgroundTaskManager: {BackgroundMode:{AUDIO_PLAYBACK:2}},
  wantAgent: {OperationType:{START_ABILITY:1},WantAgentFlags:{UPDATE_PRESENT_FLAG:2},getWantAgent:async()=>({})},
  pipWindow: { isPiPEnabled:()=>true, PiPState:{STARTED:2,STOPPED:4,ABOUT_TO_RESTORE:5},
    VideoPlayControlGroup:{}, PiPTemplateType:{}, PiPControlType:{}, PiPControlStatus:{} },
  window: {Orientation:{LANDSCAPE:1,PORTRAIT:2,UNSPECIFIED:0}}
};
const systemSource = source('ets/bridge/PlaybackSystem.ets')
  .replace(/^import (\w+) from .*;$/gm,'const $1 = globalThis.kit.$1;');
const { PlaybackSystem } = await import(moduleUrl(systemSource));
function setupSystem() {
  const log = [];
  const controls = {};
  for (const op of ['play','pause','skip','step','notice','seek','pip'])
    controls[op] = (...args) => log.push([op,...args]);
  return { system:new PlaybackSystem({abilityInfo:{bundleName:'test',name:'EntryAbility'}},controls),log };
}
test('AVSession: commands, metadata, latest status and shutdown are ordered',async () => {
  const { system,log } = setupSystem();
  const callbacks = {};
  const published = [];
  let finish;
  kit.avSession.createAVSession = async () => ({
    on:(name,cb)=>{callbacks[name]=cb;}, activate:async()=>{},
    setAVMetadata:async m=>{ if (m.assetId === 'A') await new Promise(resolve => {finish=resolve;}); published.push(m.assetId); },
    setAVPlaybackState:async s=>published.push(s.state),
    deactivate:async()=>published.push('deactivate'),destroy:async()=>published.push('destroy')
  });
  await system.connect();
  system.update('A','title','1',90,40,1,true,false,false,false);
  system.update('B','title','2',90,20,1,false,false,false,false);
  finish();
  await new Promise(resolve=>setImmediate(resolve));
  callbacks.play(); callbacks.pause(); callbacks.rewind(); callbacks.fastForward(); callbacks.playNext(); callbacks.playPrevious();
  await system.close();
  callbacks.play();
  assert.deepEqual(log,[['play'],['pause'],['skip',-10000],['skip',10000],['step',1],['step',-1]]);
  assert.deepEqual(published,['A','B','pause','deactivate','destroy']);
});
test('background: pending task start is stopped once after leaving the page',async () => {
  const { system,log } = setupSystem();
  let finish;
  kit.backgroundTaskManager.startBackgroundRunning = async () => {
    log.push('start');
    await new Promise(resolve => { finish=resolve; });
  };
  kit.backgroundTaskManager.stopBackgroundRunning = async () => log.push('stop');
  system.background(true);
  await new Promise(resolve=>setImmediate(resolve));
  await system.close();
  finish();
  await PlaybackSystem.tasks;
  assert.deepEqual(log,['start','stop']);
});
test('PiP: restore is distinct from dismissal, retired controls cannot start playback',async () => {
  const { system,log } = setupSystem();
  const callbacks = {};
  kit.pipWindow.create = async () => ({
    on:(name,cb)=>{ callbacks[name]=cb; }, off:()=>{}, updatePiPControlStatus:()=>{},startPiP:async()=>{}
  });
  await system.startPip({});
  callbacks.controlPanelActionEvent('playbackStateChanged',0);
  callbacks.controlPanelActionEvent('nextVideo');
  callbacks.stateChange(5);
  callbacks.stateChange(4);
  callbacks.controlPanelActionEvent('playbackStateChanged',1);
  assert.deepEqual(log,[['pip',true,false],['pause'],['step',1],['pip',false,true]]);
  await system.startPip({});
  callbacks.stateChange(4);
  assert.deepEqual(log.at(-1),['pip',false,false]);
  await system.close();
});
test('orientation: rapid rotation then closing ends in system default',async () => {
  const { system,log } = setupSystem();
  kit.window.getLastWindow = async () => ({
    setPreferredOrientation:async n=>log.push(n),setWindowSystemBarEnable:async()=>{}
  });
  system.orientation(true);
  system.orientation(false);
  await system.close();
  await PlaybackSystem.rotations;
  assert.deepEqual(log,[1,2,0]);
});
