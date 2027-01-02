import { inTauri } from '../../shared/ipc';
import type { CaptureTarget, GameMode, SessionPhase, Site } from '../../shared/types';
import { BOARD_THEMES } from '../preview';
import {
  analysisStore, boardStore, calibrate, calibrateFromPosition, resetPieces, currentPhase, startingStore, targetsLoadingStore, openPermissionSettings, overlayStore, redetect, refreshTargets, requestPermission,
  resumeFromFen, setOverlayEditable, setOverlayVisible, startSession, statusStore, stopSession, targetsStore,
  setPeek, captureSnapshot,
} from '../backend';
import { markBoard } from '../ui/boardmark';
import { h, icon, isMac, spinner } from '../dom';
import { checkFen } from '../sanitize';
import { edit, getSettings, settingsSaved } from '../store';
import { at, button, hotkeyInput, keycaps, reg, segmented, select, slider, toggle, type Bind } from '../ui/controls';
import { callout, card, foldCard, field, sectionShell } from '../ui/layout';
import { openFairPlay, openModeConsent } from '../ui/modal';
import { navigate } from '../nav';

const START_FEN = 'rnbqkbnr/pppppppp/8/8/8/8/PPPPPPPP/RNBQKBNR w KQkq - 0 1';

function targetLabel(t: CaptureTarget): string {
  return `${t.app}: ${t.title} (${t.width}×${t.height})`;
}

function targetSelect(): HTMLElement {
  const sel = h('select', {
    class: 'select', 'data-ctl': '', 'aria-label': 'Capture target',
    onchange: () => edit((d) => { d.capture.targetId = sel.value || null; }),
  });
  const wrap = h('div', { class: 'select-wrap grow' }, sel, icon('next', 14, 'select-caret'));
  const render = () => {
    const ts = targetsStore.get();
    const cur = getSettings().capture.targetId ?? '';
    const monitors = ts.filter((t) => t.kind === 'monitor'), windows = ts.filter((t) => t.kind === 'window');
    const opt = (t: CaptureTarget) => h('option', { value: t.id }, targetLabel(t));
    const missing = cur && !ts.some((t) => t.id === cur);
    sel.replaceChildren(
      h('option', { value: '' }, 'Automatic: whole primary screen'),
      ...(missing ? [h('option', { value: cur }, 'Saved target (not currently available)')] : []),
      ...(monitors.length > 0 ? [h('optgroup', { label: 'Screens' }, monitors.map(opt))] : []),
      ...(windows.length > 0 ? [h('optgroup', { label: 'Windows' }, windows.map(opt))] : []),
    );
    sel.value = cur;
  };
  reg(render);
  targetsStore.subscribe(render);
  // Skeleton while the list of screens and windows loads.
  const skel = h('div', { class: 'select-skel grow', 'aria-hidden': 'true' }, h('span', { class: 'skel w60' }), h('span', { class: 'skel w30' }));
  const refresh = h('button', { type: 'button', class: 'icon-only bordered', title: 'Refresh the list of screens and windows', 'aria-label': 'Refresh capture targets', onclick: () => { void refreshTargets(); } }, icon('refresh', 16));
  const row = h('div', { class: 'row-ctl' }, wrap, skel, refresh);
  const loading = () => {
    const on = targetsLoadingStore.get();
    wrap.hidden = on;
    skel.hidden = !on;
    sel.disabled = on;
    refresh.disabled = on;
    refresh.classList.toggle('busy', on);
    row.setAttribute('aria-busy', String(on));
  };
  targetsLoadingStore.subscribe(loading);
  loading();
  return row;
}

/** Plain-language board/tracking state from EVT.board + EVT.status. */
function trackingInfo(running: boolean): { tone: 'ok' | 'warn' | 'idle'; label: string; guide: string } {
  const b = boardStore.get();
  if (!running) return { tone: 'idle', label: 'Not running', guide: 'Press Start session. Fishy then looks for the board on the screen or window you picked.' };
  if (!b.geometry) return { tone: 'idle', label: 'Looking for a board', guide: 'Make sure the whole board is visible on the selected screen or window, with nothing covering it.' };
  if (b.state === 'tracking') return { tone: 'ok', label: `Tracking (${Math.round(b.confidence * 100)}%)`, guide: 'Fishy is following the game. Arrows appear on the board after each move.' };
  if (b.state === 'lost') return { tone: 'warn', label: 'Lost track of the game', guide: 'Hold still for a moment. If it does not recover, press Re-detect board.' };
  return b.calibrated
    ? { tone: 'idle', label: 'Board found, reading pieces', guide: 'Fishy is recognising the pieces. This takes a moment.' }
    : { tone: 'warn', label: 'Board found, pieces not recognised yet', guide: 'On chess.com and Lichess with the default pieces this should work by itself. For another piece set, press Calibrate: from the starting position, or from the FEN of the game you are in.' };
}

const PHASE_ORDER: SessionPhase[] = ['startingEngine', 'findingBoard', 'recognising', 'analysing', 'ready'];

const fmtNps = (n: number): string => (n >= 1e6 ? `${(n / 1e6).toFixed(2)} Mn/s` : n >= 1e3 ? `${Math.round(n / 1e3)} kn/s` : '');
const fmtHash = (mb: number): string => (mb >= 1024 ? `${(mb / 1024).toFixed(mb % 1024 ? 1 : 0)} GB` : `${mb} MB`);

/** Plain-language one-liner for the hero card, from the phase. */
function phaseMessage(phase: SessionPhase): string {
  switch (phase) {
    case 'startingEngine': return 'Starting the engine...';
    case 'findingBoard': return 'Looking for your board...';
    case 'recognising': return 'Reading the pieces...';
    case 'analysing': return 'Analysing the position...';
    case 'ready': return 'Watching your game. Arrows appear after each move.';
    default: return 'Pick a screen or window, then press Start.';
  }
}

interface StepDef { title: string; pending: string; active: () => string; done: () => string }

function stepper(): HTMLElement {
  const steps: StepDef[] = [
    {
      title: 'Engine', pending: 'Waits for you to press Start.',
      active: () => 'Starting Stockfish...',
      done: () => {
        const e = statusStore.get().engine;
        return e?.name ? `${e.name} ready` : 'Stockfish ready';
      },
    },
    {
      title: 'Board', pending: 'Looks for the board on the chosen screen.',
      active: () => 'Looking for the board on your screen...',
      done: () => 'Board found',
    },
    {
      title: 'Pieces', pending: 'Reads which piece stands where.',
      active: () => 'Reading the pieces...',
      done: () => 'Position recognised',
    },
    {
      title: 'Analysis', pending: 'Searches for the best moves.',
      active: () => {
        const a = analysisStore.get();
        const t = a?.targetDepth ?? getSettings().engine.minDisplayDepth ?? 12;
        return a && a.depth > 0 ? (t > 0 ? `Searching: depth ${a.depth} of ${t}` : `Searching: depth ${a.depth}`) : 'Starting the search...';
      },
      done: () => {
        const a = analysisStore.get();
        return a ? `Depth ${a.depth}${a.nps ? ` at ${fmtNps(a.nps)}` : ''}` : 'Analysing';
      },
    },
  ];
  const nodes = steps.map((st, i) => {
    const mark = h('span', { class: 'st-mark' });
    const text = h('span', { class: 'st-text' });
    const root = h('li', { class: 'st pending' },
      h('span', { class: 'st-rail' }, mark, i < steps.length - 1 && h('span', { class: 'st-line' })),
      h('span', { class: 'st-body' }, h('strong', null, st.title), text));
    return { root, mark, text, st, i };
  });
  const list = h('ol', { class: 'flow', 'aria-label': 'Start-up progress' }, nodes.map((n) => n.root));

  // Engine facts: shown as soon as they are known.
  const facts = h('div', { class: 'facts' });
  const bar = h('div', { class: 'st-progress', hidden: true }, h('i'));

  const render = () => {
    const s = statusStore.get();
    const phase = currentPhase();
    const idx = phase === 'idle' ? -1 : PHASE_ORDER.indexOf(phase);
    for (const n of nodes) {
      // 'ready' finishes every step; 'analysing' keeps the last one active.
      const done = phase === 'ready' ? true : n.i < idx;
      const active = !done && n.i === idx;
      n.root.className = `st ${done ? 'done' : active ? 'active' : 'pending'}`;
      n.mark.replaceChildren(done ? icon('check', 14) : active ? spinner(14) : String(n.i + 1));
      n.text.textContent = done ? n.st.done() : active ? n.st.active() : n.st.pending;
      if (active) n.root.setAttribute('aria-current', 'step'); else n.root.removeAttribute('aria-current');
    }
    // Slim depth bar under the Analysis step while it searches.
    const a = analysisStore.get();
    const t = a?.targetDepth ?? 0;
    const showBar = phase === 'analysing' && !!a && t > 0;
    bar.hidden = !showBar;
    if (showBar && a) (bar.firstElementChild as HTMLElement).style.transform = `scaleX(${Math.max(0.03, Math.min(1, a.depth / t))})`;
    if (showBar) nodes[3].root.querySelector('.st-body')?.appendChild(bar);

    const e = s.engine;
    const auto = getSettings().engine.auto !== false;
    const fact = (label: string, value: string) => h('div', { class: 'fact' }, h('span', null, label), h('strong', null, value));
    if (s.running && e && (e.name || e.threads)) {
      const nps = (a?.nps ?? e.nps) || 0;
      facts.replaceChildren(
        fact('Engine', e.name ?? 'Stockfish'),
        fact('Threads', String(e.threads)),
        fact('Hash', fmtHash(e.hashMb)),
        fact('Speed', nps > 0 ? fmtNps(nps) : 'warming up'),
        h('span', { class: `chip ${auto ? 'ok' : ''}` }, auto ? 'Auto-tuned for this computer' : 'Manual settings'));
      facts.hidden = false;
    } else {
      facts.replaceChildren();
      facts.hidden = true;
    }
  };
  statusStore.subscribe(render);
  boardStore.subscribe(render);
  analysisStore.subscribe(render);
  reg(render);
  return h('div', { class: 'flow-wrap' }, list, facts);
}

function statusCard(): HTMLElement {
  const pill = h('span', { class: 'pill' });
  const orb = h('span', { class: 'orb', 'aria-hidden': 'true' }, h('i'), h('i'), h('b'));
  const title = h('h3', { class: 'status-title' });
  const msg = h('p', { class: 'status-msg' });
  const chips = h('div', { class: 'chips' });
  const startBtn = h('button', { type: 'button', class: 'btn primary lg', onclick: () => { if (statusStore.get().running) void stopSession(); else startOrAsk(); } });
  const hint = h('p', { class: 'help gate' });
  const state = h('div', { class: 'state-row' });
  const steps = stepper();
  const render = () => {
    const s = statusStore.get(), b = boardStore.get(), ok = getSettings().acceptedFairPlay;
    const phase = currentPhase();
    // Spinner and "Starting..." from the click until the engine is up; after that Stop is always available.
    const starting = startingStore.get() || (s.running && phase === 'startingEngine');
    const loading = s.running && phase !== 'ready' && phase !== 'idle';
    pill.className = `pill ${s.running ? (loading ? 'busy' : 'live') : starting ? 'busy' : 'idle'}`;
    pill.hidden = loading || starting; // the headline says the same
    pill.replaceChildren(loading || starting ? spinner(12) : h('span', { class: 'dot' }), starting ? 'Starting' : loading ? 'Getting ready' : s.running ? 'Running' : 'Stopped');
    const mode = starting || loading ? 'busy' : s.running ? 'live' : 'idle';
    orb.dataset.state = mode;
    hero.dataset.state = mode;
    title.textContent = starting ? 'Starting up' : loading ? 'Getting ready' : s.running ? 'Watching your game' : 'Ready when you are';
    msg.textContent = s.message ?? (starting ? phaseMessage('startingEngine') : s.running ? phaseMessage(phase) : phaseMessage('idle'));
    const { site, gameMode, customBoard } = getSettings();
    const funMode = activeMode();
    chips.replaceChildren(
      h('span', { class: 'chip' }, SITE_TILES.find((x) => x.value === site)?.label ?? 'Any board'),
      ...(funMode ? [h('span', { class: 'chip ok' }, funMode.label)] : []),
      ...(customBoard.enabled && gameMode !== 'fourPlayer' ? [h('span', { class: 'chip ok' }, 'Marked board')] : []),
      ...(s.running ? [
        h('span', { class: 'chip' }, `${s.captureFps || getSettings().capture.fps} fps`),
        h('span', { class: `chip ${!b.geometry ? '' : b.state === 'tracking' ? 'ok' : b.state === 'lost' ? 'warn' : ''}` },
          !b.geometry ? 'No board yet' : b.state === 'tracking' ? 'Board tracked' : b.state === 'lost' ? 'Board lost' : 'Board found'),
      ] : []));
    steps.hidden = !s.running && !startingStore.get(); // the start-up steps mean nothing until a session starts
    const t = trackingInfo(s.running);
    state.className = `state-row ${t.tone}`;
    state.hidden = !s.running; // idle: the headline already says what to do
    state.replaceChildren(h('span', { class: 'dot' }), h('div', null, h('strong', null, t.label), h('p', { class: 'help' }, t.guide)));
    startBtn.replaceChildren(starting ? spinner(16) : icon(s.running ? 'stop' : 'play', 16), h('span', null, starting ? 'Starting...' : s.running ? 'Stop session' : 'Start session'));
    startBtn.classList.toggle('stop', s.running && !starting);
    startBtn.classList.toggle('busy', starting);
    startBtn.disabled = starting || (!s.running && !ok);
    startBtn.setAttribute('aria-busy', String(starting));
    hint.replaceChildren(...(ok || s.running ? [] : ['Acknowledge the fair-play notice to enable Start. ', h('button', { type: 'button', class: 'link', onclick: () => openFairPlay(true) }, 'Open notice')]));
    hint.hidden = ok || s.running;
  };
  const hero = card({ cls: 'hero' },
    h('div', { class: 'hero-row' },
      orb,
      h('div', { class: 'hero-text' }, h('div', { class: 'hero-top' }, title, pill), msg)),
    h('div', { class: 'hero-cta' }, startBtn, chips),
    steps, state, hint);
  reg(render);
  statusStore.subscribe(render);
  boardStore.subscribe(render);
  startingStore.subscribe(render);
  return hero;
}

function calibrateCard(): HTMLElement {
  const input = h('input', {
    type: 'text', class: 'input mono', id: 'fen-input', 'data-ctl': '', placeholder: START_FEN, spellcheck: false, autocomplete: 'off', 'aria-label': 'FEN position',
    'aria-describedby': 'fen-msg',
    oninput: () => { msg.textContent = ''; input.removeAttribute('aria-invalid'); },
    onkeydown: (e: KeyboardEvent) => { if (e.key === 'Enter') learn(); },
  });
  const msg = h('p', { class: 'field-error', id: 'fen-msg', role: 'alert' });
  const read = (placementOk: boolean): string | null => {
    // A bare piece-placement field is accepted when learning; Resume wants the full FEN.
    let v = input.value.trim();
    if (placementOk && v.split(/\s+/).length === 1) v = `${v} w - - 0 1`;
    const r = checkFen(v);
    if (!r.ok) { msg.textContent = r.error; input.setAttribute('aria-invalid', 'true'); return null; }
    input.value = r.fen;
    return r.fen;
  };
  const go = () => { const f = read(false); if (f) void resumeFromFen(f); };
  const learn = () => { const f = read(true); if (f) void calibrateFromPosition(f); };
  const prefill = h('button', {
    type: 'button', class: 'btn sm ghost', title: "Fill in what Fishy currently reads. Fix any wrong pieces before pressing Calibrate from this position.",
    onclick: () => { const fen = boardStore.get().fen; if (fen) { input.value = fen; msg.textContent = ''; input.focus(); } },
  }, "Use Fishy's reading");
  const step = (n: number, title: string, body: string) => h('li', { class: 'step' }, h('span', { class: 'step-n' }, String(n)), h('div', null, h('strong', null, title), h('p', { class: 'help' }, body)));

  const boardLine = h('p', { class: 'board-line' });
  const render = () => {
    const b = boardStore.get();
    boardLine.className = `board-line ${b.state}`;
    boardLine.replaceChildren(h('span', { class: 'dot' }),
      b.state === 'tracking' ? `Tracking. ${b.fen ? 'Position: ' + b.fen.split(' ')[0] : ''}` : b.state === 'lost' ? 'Board lost. Try Re-detect board.' : b.geometry ? 'Board found. Pieces not recognised yet.' : 'No board found yet.');
    prefill.hidden = !b.fen;
  };
  boardStore.subscribe(render); render();

  return foldCard({ title: 'Pieces not recognised?', desc: 'Teach Fishy another piece set, or start from a position you paste in.', autoOpen: () => statusStore.get().running && !!boardStore.get().geometry && !boardStore.get().calibrated },
    h('ol', { class: 'steps' },
      step(1, 'Show the whole board', 'Start a session and keep the board fully visible. The usual chess.com and Lichess pieces then work by themselves, even mid-game.'),
      step(2, 'New game: press Calibrate', 'With all 32 pieces at home and no arrows over them, Fishy learns your piece set from the screen.'),
      step(3, 'Game in progress: use its FEN', 'Paste the position below and press Calibrate from this position.')),
    h('div', { class: 'btn-row' },
      button('Calibrate', () => { void calibrate(); }, { cls: 'primary', icon: 'target', title: 'Learn the pieces from the starting position on screen' }),
      button('Re-detect board', () => { void redetect(); }, { icon: 'refresh', title: 'Find the board again, for example after moving or resizing the window' })),
    boardLine,
    h('div', { class: 'divider' }),
    field('Current position (FEN)', 'Calibrate from this position learns the pieces on screen and starts tracking. Resume only starts tracking, for pieces Fishy already knows.',
      h('div', { class: 'fen-row' }, input, h('div', { class: 'btn-row' },
        button('Calibrate from this position', learn, { cls: 'sm primary', title: 'Learn the pieces from the board on screen, using this FEN as the answer' }),
        button('Resume', go, { cls: 'sm', title: 'Start tracking from this FEN with the pieces Fishy already knows' }),
        button('Use start', () => { input.value = START_FEN; msg.textContent = ''; }, { cls: 'sm ghost', title: 'Fill in the standard starting position' }),
        prefill)),
      { stack: true }),
    msg,
    h('div', { class: 'btn-row fold-foot' },
      button('Reset to built-in pieces', () => { void resetPieces(); }, { cls: 'sm ghost', title: 'Forget your saved calibration for this site, for example after a mistyped FEN' })));
}

/** Start, asking first when the fun mode in use has not been confirmed (set by an older version or an import). */
export function startOrAsk(): void {
  const mode = activeMode();
  if (!mode || getSettings().modeConsent) { void settingsSaved().then(startSession); return; }
  openModeConsent(mode.label, () => {
    edit((d) => { d.modeConsent = true; });
    void settingsSaved().then(startSession);
  });
}

/** Fun modes: what each is called, what Fishy does in it, and where it exists. */
const MODES: { value: GameMode; label: string; note: string; sites: Site[] }[] = [
  { value: 'normal', label: 'Normal chess', note: 'Also fine for boards with unusual armies, such as seven queens.', sites: [] },
  { value: 'crazyhouse', label: 'Crazyhouse', note: 'Reads the pockets beside the board, follows drops and suggests them.', sites: ['chessCom'] },
  { value: 'bughouse', label: 'Bughouse', note: 'Watches your own board and its pockets. Your partner’s board is not analysed, so Fishy cannot tell what you should trade for.', sites: ['chessCom'] },
  { value: 'atomic', label: 'Atomic', note: 'Captures explode. Fishy clears the blast from its board and looks for king explosions.', sites: ['chessCom', 'lichess'] },
  { value: 'giveaway', label: 'Giveaway', note: 'Losing everything wins, and captures are compulsory. Good moves here look terrible in normal chess. Called Antichess on Lichess.', sites: ['chessCom', 'lichess'] },
  { value: 'horde', label: 'Horde', note: 'White’s 36 pawns against a normal army.', sites: ['chessCom', 'lichess'] },
  { value: 'kingOfTheHill', label: 'King of the Hill', note: 'Bringing the king to the centre also wins.', sites: ['chessCom', 'lichess'] },
  { value: 'threeCheck', label: 'Three-check', note: 'Checks are counted from the moves, so start the session before the first check.', sites: ['chessCom', 'lichess'] },
  { value: 'trapDoor', label: 'Trap Door', note: 'The outer squares drop after Black’s 12th move. Fishy reads the “moves left” counter beside the board, so you can join at any move.', sites: ['chessCom'] },
  { value: 'fourPlayer', label: '4 Player Chess', note: 'Free-for-all on the 14×14 board. A quick search of its own, so weaker than Stockfish.', sites: ['chessCom'] },
];

/** The fun mode in use, or null for normal chess (also when the site or a marked board rules it out). */
function activeMode(): (typeof MODES)[number] | null {
  const { site, gameMode, customBoard } = getSettings();
  const m = MODES.find((x) => x.value === gameMode && x.sites.includes(site));
  return m && (!customBoard.enabled || m.value === 'fourPlayer') ? m : null;
}

/** One button per mode, so every mode can be seen and picked with a single click. */
function gameModeField(): HTMLElement {
  const modesHere = () => MODES.filter((m) => m.sites.length === 0 || m.sites.includes(getSettings().site));
  const current = () => modesHere().find((m) => m.value === getSettings().gameMode) ?? MODES[0];
  const choose = (mode: (typeof MODES)[number]) => {
    if (mode.value === current().value) return;
    const pick = (modeConsent: boolean) => edit((d) => { d.gameMode = mode.value; d.modeConsent = modeConsent; });
    if (mode.value === 'normal') pick(false);
    else openModeConsent(mode.label, () => pick(true));
  };
  const btns = MODES.map((m) => h('button', { type: 'button', class: 'mode-btn', role: 'radio', title: m.note, onclick: () => choose(m) }, m.label));
  const group = h('div', {
    class: 'mode-grid', role: 'radiogroup', 'data-ctl': '', 'aria-label': 'Game mode',
    onkeydown: (e: KeyboardEvent) => {
      // Arrows only move the focus: picking a mode can open a question.
      const dir = e.key === 'ArrowRight' || e.key === 'ArrowDown' ? 1 : e.key === 'ArrowLeft' || e.key === 'ArrowUp' ? -1 : 0;
      if (!dir) return;
      e.preventDefault();
      const shown = btns.filter((x) => !x.hidden);
      shown[(shown.indexOf(document.activeElement as HTMLButtonElement) + dir + shown.length) % shown.length]?.focus();
    },
  }, btns);
  const note = h('p', { class: 'help mode-note' });
  reg(() => {
    const here = modesHere(), cur = current();
    btns.forEach((el, i) => {
      const on = MODES[i] === cur;
      el.hidden = !here.includes(MODES[i]);
      el.classList.toggle('on', on);
      el.setAttribute('aria-checked', String(on));
      el.tabIndex = on ? 0 : -1;
    });
    note.textContent = getSettings().customBoard.enabled && cur.value !== 'normal' && cur.value !== 'fourPlayer'
      ? 'A marked board follows normal chess only. Turn it off to use this mode.' : cur.note;
  });
  return field('Game mode', null, h('div', { class: 'ctl-stack' }, group, note),
    { stack: true, hidden: () => !MODES.some((m) => m.sites.includes(getSettings().site)) });
}

function customBoardCard(): HTMLElement {
  const status = h('p', { class: 'help' });
  const render = () => {
    const c = getSettings().customBoard;
    status.textContent = c.enabled
      ? `Board marked at ${Math.round(c.x * 100)}% across, ${Math.round(c.y * 100)}% down, ${Math.round(c.size * 100)}% wide. Start a session with the pieces in the starting position; Fishy then remembers where every piece goes.`
      : 'Nothing marked: Fishy finds the board by itself.';
  };
  reg(render);
  const mark = async () => {
    const snap = await captureSnapshot();
    if (!snap) return;
    const c = getSettings().customBoard;
    const a = await markBoard(snap, c.enabled ? { x: c.x, y: c.y, size: c.size } : null);
    if (a) edit((d) => { d.customBoard = { enabled: true, x: a.x, y: a.y, size: a.size }; });
  };
  const off = button('Turn off', () => edit((d) => { d.customBoard.enabled = false; }), { cls: 'ghost' });
  reg(() => { off.hidden = !getSettings().customBoard.enabled; });
  return foldCard({ title: 'Board not found?', desc: 'Draw a square over any board yourself. Starts from the normal starting position.', autoOpen: () => getSettings().customBoard.enabled },
    h('p', { class: 'help' }, 'Fishy then watches which squares change and remembers where the pieces are, so any board and piece style works. If it cannot tell which side is at the bottom, choose White or Black under Capture.'),
    h('div', { class: 'btn-row' },
      button('Mark the board on screen', () => { void mark(); }, { cls: 'primary', icon: 'target', title: 'Takes a picture of the capture target and lets you drag a square over the board' }),
      off),
    status);
}

function permissionCard(): HTMLElement {
  const body = h('div', { class: 'perm' });
  const render = () => {
    const ok = statusStore.get().permission;
    root.hidden = ok; // nothing to do once it is granted
    body.replaceChildren(
      callout(ok ? 'ok' : 'warn',
        h('strong', null, ok ? 'Screen recording is allowed.' : 'Fishy cannot see your screen yet.'),
        ' ', ok ? 'Fishy can read the board. Frames never leave memory.' : (isMac() ? 'macOS needs your permission before any app can read the screen. Request it, enable Fishy in System Settings, then restart the app.' : 'Allow screen capture for Fishy, then try again.')),
      h('div', { class: 'btn-row' },
        button('Allow screen access', () => { void requestPermission(); }, { cls: 'sm primary', icon: 'lock', disabled: ok }),
        button('Open system settings', () => { void openPermissionSettings(); }, { cls: 'sm ghost', icon: 'external' })));
  };
  const root = card({ cls: 'perm-card' }, body);
  statusStore.subscribe(render); render();
  return root;
}

function overlayCard(): HTMLElement {
  const vis: Bind<boolean> = { get: () => overlayStore.get().visible, set: (v) => { void setOverlayVisible(v); } };
  const ed: Bind<boolean> = { get: () => overlayStore.get().editable, set: (v) => { void setOverlayEditable(v); } };
  const t1 = toggle(vis, { label: 'Show overlay' }), t2 = toggle(ed, { label: 'Move HUD' });
  overlayStore.subscribe(() => { t1.setAttribute('aria-checked', String(vis.get())); t1.classList.toggle('on', vis.get()); t2.setAttribute('aria-checked', String(ed.get())); t2.classList.toggle('on', ed.get()); });
  return card({ title: 'Overlay' },
    field('Show overlay', 'Hide or show everything Fishy draws. Analysis keeps running.', t1),
    field('Move the HUD', 'Unlock the overlay so you can drag the HUD. Click-through is restored when you turn this off.', t2),
    field('Hide from screen sharing', 'For coaching only. The overlay stays on your screen but is left out of screen shares and recordings, so students see only the board. Never use this to hide engine help from an opponent, arbiter or tournament: that is cheating.', toggle(at<boolean>('screenShare.hideOverlay'), { label: 'Hide from screen sharing' })));
}

function peekCard(): HTMLElement {
  const mode: Bind<'off' | 'hold' | 'toggle'> = at('peek.mode');
  const on = () => mode.get() !== 'off';
  const tryBtn = button('Hold to try', () => {}, { cls: 'sm', title: 'Press and hold to reveal the overlay, like the hotkey does.' });
  const press = (v: boolean) => { void setPeek(v); };
  tryBtn.addEventListener('pointerdown', () => press(true));
  tryBtn.addEventListener('pointerup', () => { if (mode.get() === 'hold') press(false); });
  tryBtn.addEventListener('pointerleave', () => { if (mode.get() === 'hold') press(false); });
  return card({ title: 'Peek mode', desc: 'Fishy keeps analysing, but nothing is drawn until you ask. Train first, then peek to check your idea.' },
    field('Show overlay', null, segmented(mode, [
      { value: 'off', label: 'Always', title: 'Normal behaviour: the overlay is always visible' },
      { value: 'hold', label: 'Hold key', title: 'Visible only while the peek key is held down' },
      { value: 'toggle', label: 'Toggle key', title: 'Press once to show, again to hide' },
    ])),
    field('Peek key', 'A global shortcut. In hold mode the overlay hides again the moment you let go.', hotkeyInput('peek', { label: 'Peek hotkey' }), { hidden: () => !on() }),
    field('Fade time', 'How quickly the overlay fades in and out.', slider(at<number>('peek.fadeMs'), { min: 0, max: 600, step: 20, fmt: (v) => (v === 0 ? 'Instant' : `${v} ms`) }), { hidden: () => !on() }),
    field('Auto-hide', 'Toggle mode: hide again after a few seconds so it never lingers.', slider(at<number>('peek.autoHideSec'), { min: 0, max: 60, step: 1, fmt: (v) => (v === 0 ? 'Never' : `${v} s`) }), { hidden: () => mode.get() !== 'toggle' }),
    field('Status dot', 'A tiny dot beside the board while hidden, so you know Fishy is still working.', toggle(at<boolean>('peek.indicator'), { label: 'Status dot' }), { hidden: () => !on() }),
    field('Try it', 'Test the reveal without leaving this window (needs a running session).', tryBtn, { hidden: () => !on() }));
}

function hotkeyCard(): HTMLElement {
  const list = h('dl', { class: 'hk-list' });
  const rows: [string, keyof ReturnType<typeof getSettings>['hotkeys']][] = [
    ['Show or hide overlay', 'toggleOverlay'], ['Show or hide HUD', 'toggleHud'], ['Cycle arrow count', 'cycleArrows'], ['Re-detect board', 'recalibrate'], ['Peek (when enabled)', 'peek'],
  ];
  reg(() => list.replaceChildren(...rows.flatMap(([label, k]) => [h('dt', null, label), h('dd', null, keycaps(getSettings().hotkeys[k]))])));
  return card({ title: 'Hotkey cheat sheet', actions: button('Edit', () => navigate('capture'), { cls: 'sm ghost' }) }, list);
}

const SITE_TILES: { value: Site; label: string; sub: string; title: string }[] = [
  { value: 'chessCom', label: 'chess.com', sub: 'Default pieces', title: 'Tuned for chess.com board and piece themes' },
  { value: 'lichess', label: 'lichess', sub: 'Default pieces', title: 'Tuned for the default Lichess board and pieces' },
  { value: 'roChess', label: 'RoChess', sub: 'Roblox', title: 'The RoChess game on Roblox' },
  { value: 'duolingo', label: 'Duolingo', sub: 'Chess', title: 'Duolingo chess' },
  { value: 'generic', label: 'Other', sub: 'More boards', title: 'Special boards, or any other board' },
];

/** The boards behind the Other tile. */
const OTHER_BOARDS: { value: Site; label: string }[] = [
  { value: 'generic', label: 'Any board (calibrate once)' },
  { value: 'levy', label: 'Levy board' },
  { value: 'topHat', label: 'Top hat board' },
];
const isOther = (s: Site) => OTHER_BOARDS.some((o) => o.value === s);

/** Site preset as a row of small boards in each site's own colours. */
function siteTiles(): HTMLElement {
  const b: Bind<Site> = at('site');
  // Other stands for every board in its dropdown.
  const tile = (): Site => (isOther(b.get()) ? 'generic' : b.get());
  const choose = (s: Site) => { if (s !== tile()) b.set(s); };
  const btns = SITE_TILES.map((t) => {
    const th = BOARD_THEMES[t.value];
    return h('button', {
      type: 'button', class: 'site-tile', role: 'radio', title: t.title, onclick: () => choose(t.value),
      style: `--l:${th.light};--d:${th.dark}`,
    }, h('span', { class: 'site-board', 'aria-hidden': 'true' }), h('span', { class: 'site-name' }, t.label), h('span', { class: 'site-sub' }, t.sub),
    h('span', { class: 'site-check', 'aria-hidden': 'true' }, icon('check', 12)));
  });
  const root = h('div', {
    class: 'site-tiles', role: 'radiogroup', 'data-ctl': '', 'aria-label': 'Site preset',
    onkeydown: (e: KeyboardEvent) => {
      const dir = e.key === 'ArrowRight' || e.key === 'ArrowDown' ? 1 : e.key === 'ArrowLeft' || e.key === 'ArrowUp' ? -1 : 0;
      if (!dir) return;
      e.preventDefault();
      const i = (SITE_TILES.findIndex((x) => x.value === tile()) + dir + SITE_TILES.length) % SITE_TILES.length;
      choose(SITE_TILES[i].value);
      btns[i].focus();
    },
  }, btns);
  reg(() => {
    const cur = tile();
    btns.forEach((el, i) => {
      const on = SITE_TILES[i].value === cur;
      el.setAttribute('aria-checked', String(on));
      el.tabIndex = on ? 0 : -1;
      el.classList.toggle('on', on);
    });
  });
  return root;
}

export function overviewSection(): HTMLElement {
  return sectionShell(
    { id: 'overview', title: 'Overview', desc: 'Pick your board, then start a session.', icon: 'overview' },
    permissionCard(),
    statusCard(),
    card({ title: 'What to watch' },
      field('Screen or window', inTauri() ? null : 'Preview mode lists sample targets.', targetSelect(), { stack: true }),
      field('Site', null, siteTiles(), { stack: true }),
      field('Board', 'Pick yours if it is listed: Fishy already knows its pieces.', select(at<Site>('site'), OTHER_BOARDS, { label: 'Other board' }), { hidden: () => !isOther(getSettings().site) }),
      gameModeField()),
    calibrateCard(),
    customBoardCard(),
    overlayCard(),
    peekCard(),
    hotkeyCard());
}
